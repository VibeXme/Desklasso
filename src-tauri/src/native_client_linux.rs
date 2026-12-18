//! Linux viewer: GStreamer decodes H.264 (VA-API on Intel/AMD, software otherwise) and draws
//! into a GTK sink widget stacked under the transparent WebView, so the page stays on top.
//!   appsrc -> h264parse -> decodebin -> [glupload -> glcolorconvert ->] gtk(gl)sink
//! The window's WebView is moved into a GtkOverlay once: [empty box | fixed with video, WebView].

use crate::{
    native_d3d11::SurfaceLayout,
    presenter::Pace,
    protocol::{ReassembledFrame, VideoCodec},
};
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use gtk::prelude::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use webkit2gtk::WebViewExt;

const OVERLAY_NAME: &str = "vmax-video";

#[derive(Clone, Copy, Debug, Default)]
pub struct Playback {
    pub size: Option<(u32, u32)>,
    pub decoded: u64,
    pub presented: u64,
    pub dropped: u64,
    pub decode_us: u64,
    pub render_submit_us: u64,
    pub render_attempts: u64,
    pub failed: bool,
    pub needs_keyframe: bool,
}

#[derive(Default)]
struct Shared {
    playback: Playback,
    /// After a lost backlog nothing decodes until the next keyframe.
    awaiting_keyframe: bool,
    /// When a keyframe was last asked for.
    asked_keyframe: Option<Instant>,
    previous_id: Option<u32>,
    /// Arrival and host time of each buffer in `appsrc`, in the same order.
    waiting: VecDeque<(Instant, u64)>,
}

impl Shared {
    /// Asks at once, and again every 2 s in case the request or the keyframe was lost.
    fn request_keyframe(&mut self) {
        if self.asked_keyframe.is_none_or(|asked| asked.elapsed() >= Duration::from_secs(2)) {
            self.asked_keyframe = Some(Instant::now());
            self.playback.needs_keyframe = true;
        }
    }
}

pub struct Viewer {
    pipeline: gst::Pipeline,
    source: AppSrc,
    /// The gtk(gl)sink; its "widget" property is the picture, read on the UI thread.
    sink: gst::Element,
    shared: Arc<Mutex<Shared>>,
}

impl Viewer {
    // Must be called on the window's UI thread, with the window's default vbox.
    pub fn new(window_box: gtk::Box) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        prefer_hardware_decoder();
        let area = video_area(&window_box)?;
        let mut last_error = String::from("No GTK video sink: install the GStreamer GTK plugin (Arch: gst-plugin-gtk; Ubuntu/Debian: gstreamer1.0-gtk3)");
        // GL first; the cairo sink still beats WebView decoding when GL is unavailable.
        for sink in ["glupload ! glcolorconvert ! gtkglsink", "videoconvert ! gtksink"] {
            let factory = sink.rsplit(' ').next().unwrap();
            if gst::ElementFactory::find(factory).is_none() {
                continue;
            }
            match Self::start(&area, sink) {
                Ok(viewer) => {
                    tracing::info!(sink = factory, "Linux native viewer started");
                    return Ok(viewer);
                }
                Err(error) => {
                    tracing::warn!(%error, sink = factory, "Linux native viewer sink failed");
                    last_error = error;
                }
            }
        }
        Err(last_error)
    }

    fn start(area: &gtk::Fixed, sink: &str) -> Result<Self, String> {
        let pipeline = gst::parse_launch(&format!(
            "appsrc name=in is-live=true do-timestamp=true format=time max-bytes=0 \
             caps=\"video/x-h264,stream-format=byte-stream,alignment=au\" \
             ! h264parse ! decodebin name=decode ! {sink} name=view sync=false force-aspect-ratio=false"
        ))
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "Unexpected GStreamer pipeline".to_string())?;
        let source = pipeline.by_name("in").unwrap().downcast::<AppSrc>().unwrap();
        let sink = pipeline.by_name("view").unwrap();
        // A decoder fed pictures before its first keyframe can raise an error and end playback.
        let shared = Arc::new(Mutex::new(Shared { awaiting_keyframe: true, ..Default::default() }));

        if let Some(decode) = pipeline.by_name("decode") {
            decode.connect("element-added", false, |values| {
                if let Some(factory) = values[1].get::<gst::Element>().ok().and_then(|e| e.factory()) {
                    tracing::info!(element = %factory.name(), "Linux native viewer decode chain");
                }
                None
            });
        }
        // Wi-Fi delivers in bursts. Holding each frame to the host's rhythm here, on appsrc's
        // own thread, keeps them apart on screen, as the Windows viewer does.
        let queue = shared.clone();
        let pace = Mutex::new(Pace::new());
        source.static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let (frame, next) = {
                let mut shared = queue.lock().unwrap();
                (shared.waiting.pop_front(), shared.waiting.front().map(|&(_, sent_us)| sent_us))
            };
            if let Some((arrival, sent_us)) = frame {
                let hold = pace.lock().unwrap().hold(Instant::now(), arrival, sent_us, next);
                std::thread::sleep(hold);
            }
            gst::PadProbeReturn::Ok
        });
        let counter = shared.clone();
        sink.static_pad("sink").unwrap().add_probe(
            gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM,
            move |_, info| {
                let mut shared = counter.lock().unwrap();
                match &info.data {
                    Some(gst::PadProbeData::Buffer(_)) => {
                        shared.playback.decoded += 1;
                        shared.playback.presented += 1;
                        shared.playback.render_attempts += 1;
                    }
                    Some(gst::PadProbeData::Event(event)) => {
                        if let gst::EventView::Caps(caps) = event.view()
                            && let Ok(info) = gstreamer_video::VideoInfo::from_caps(caps.caps())
                        {
                            shared.playback.size = Some((info.width(), info.height()));
                        }
                    }
                    _ => {}
                }
                gst::PadProbeReturn::Ok
            },
        );
        let errors = shared.clone();
        pipeline.bus().unwrap().set_sync_handler(move |_, message| {
            if let gst::MessageView::Error(error) = message.view() {
                tracing::warn!(error = %error.error(), debug = ?error.debug(), "Linux native playback switched to WebCodecs");
                errors.lock().unwrap().playback.failed = true;
            }
            gst::BusSyncReply::Drop
        });

        let widget = sink.property::<gtk::Widget>("widget");
        widget.set_no_show_all(true);
        area.put(&widget, 0, 0);
        // From here Drop undoes the widget and pipeline, also on the error returns below.
        let viewer = Self { pipeline, source, sink, shared };
        // Sinks open GL when they start, so a sink without GL fails here, not later.
        viewer.pipeline.set_state(gst::State::Playing).map_err(|error| error.to_string())?;
        if viewer.playback().failed {
            return Err("The GTK video sink could not start".into());
        }
        Ok(viewer)
    }

    pub fn layout(&self, layout: SurfaceLayout) -> Result<(), String> {
        let widget = self.sink.property::<gtk::Widget>("widget");
        let picture = layout.picture;
        let playback = self.playback();
        if !layout.visible || picture.width <= 0 || picture.height <= 0 || playback.failed || playback.size.is_none() {
            widget.hide();
            return Ok(());
        }
        // The page reports device pixels; GTK places widgets in logical ones.
        let scale = widget.scale_factor().max(1);
        if let Some(area) = widget.parent().and_then(|p| p.downcast::<gtk::Fixed>().ok()) {
            area.move_(&widget, picture.x / scale, picture.y / scale);
        }
        // GtkFixed sizes children to their minimum, which this sets (the sink's own is 1 px).
        widget.set_size_request(picture.width / scale, picture.height / scale);
        widget.show();
        Ok(())
    }

    pub fn offer(&self, frame: &ReassembledFrame) -> bool {
        // Same backlog rule as the Windows viewer: past this the decoder has stopped keeping up.
        const MAX_BACKLOG: u64 = 40;
        if VideoCodec::from_u8(frame.codec) != Some(VideoCodec::H264) {
            return false;
        }
        let mut shared = self.shared.lock().unwrap();
        if shared.playback.failed {
            return false;
        }
        // A missing frame takes the references with it: decoding on would show a broken picture.
        let gap = shared.previous_id.replace(frame.frame_id).is_some_and(|id| id.wrapping_add(1) != frame.frame_id);
        if frame.is_keyframe {
            shared.awaiting_keyframe = false;
            shared.asked_keyframe = None;
        } else if shared.awaiting_keyframe
            || gap
            || self.source.property::<u64>("current-level-buffers") >= MAX_BACKLOG
        {
            shared.playback.dropped += 1;
            shared.awaiting_keyframe = true;
            shared.request_keyframe();
            return true;
        }
        shared.waiting.push_back((Instant::now(), frame.timestamp_us));
        drop(shared);
        self.source.push_buffer(gst::Buffer::from_slice(frame.payload.clone())).is_ok()
    }

    pub fn playback(&self) -> Playback {
        self.shared.lock().unwrap().playback
    }

    pub fn take_keyframe_request(&self) -> bool {
        std::mem::take(&mut self.shared.lock().unwrap().playback.needs_keyframe)
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.shared.lock().unwrap().playback.failed = true;
        let (pipeline, sink) = (self.pipeline.clone(), self.sink.clone());
        // GTK sinks stop on the UI thread; queue it so a caller holding the viewer lock can't
        // deadlock against a UI thread waiting for that lock.
        glib::MainContext::default().invoke(move || {
            let _ = pipeline.set_state(gst::State::Null);
            let widget = sink.property::<gtk::Widget>("widget");
            if let Some(parent) = widget.parent().and_then(|p| p.downcast::<gtk::Container>().ok()) {
                parent.remove(&widget);
            }
        });
    }
}

/// decodebin takes the highest rank; older GStreamer ranks VA below software (avdec_h264).
fn prefer_hardware_decoder() {
    use glib::translate::{IntoGlib, ToGlibPtr};
    if let Some(factory) = gst::ElementFactory::find("vah264dec")
        && factory.rank().into_glib() <= gst::Rank::Primary.into_glib()
    {
        let feature = factory.upcast_ref::<gst::PluginFeature>();
        unsafe {
            gst::ffi::gst_plugin_feature_set_rank(feature.to_glib_none().0, gst::ffi::GST_RANK_PRIMARY as u32 + 1)
        };
    }
}

/// Moves the WebView into an overlay above a GtkFixed holding the video, once per window.
fn video_area(window_box: &gtk::Box) -> Result<gtk::Fixed, String> {
    let children = window_box.children();
    if let Some(area) = children
        .iter()
        .filter(|child| child.widget_name().as_str() == OVERLAY_NAME)
        .filter_map(|child| child.clone().downcast::<gtk::Overlay>().ok())
        .flat_map(|overlay| overlay.children())
        .find_map(|child| child.downcast::<gtk::Fixed>().ok())
    {
        return Ok(area);
    }
    let webview = children
        .into_iter()
        .find_map(|child| child.downcast::<webkit2gtk::WebView>().ok())
        .ok_or("The window has no WebView to put the video under")?;
    webview.set_background_color(&gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.0));
    let overlay = gtk::Overlay::new();
    overlay.set_widget_name(OVERLAY_NAME);
    // Only the main child sizes an overlay; an empty one lets the window shrink under the video.
    let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
    // The bars around a letterboxed picture show this box: keep them black whatever the desktop theme.
    let css = gtk::CssProvider::new();
    if css.load_from_data(b"box { background-color: #000000; }").is_ok() {
        base.style_context().add_provider(&css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    overlay.add(&base);
    let area = gtk::Fixed::new();
    overlay.add_overlay(&area);
    let focused = webview.has_focus();
    window_box.remove(&webview);
    overlay.add_overlay(&webview);
    window_box.pack_start(&overlay, true, true, 0);
    overlay.show_all();
    if focused {
        webview.grab_focus();
    }
    Ok(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_d3d11::SurfaceRect;
    use gstreamer_app::AppSink;

    /// Decodes an encoded stream through the viewer's own pipeline and widget.
    /// Needs an X server (Xvfb), GStreamer's GTK plugin and x264enc (`--ignored`).
    #[test]
    #[ignore]
    fn viewer_decodes_and_shows_h264() {
        gtk::init().unwrap();
        gst::init().unwrap();
        let encoder = gst::parse_launch(
            "videotestsrc num-buffers=90 ! video/x-raw,width=320,height=240,framerate=30/1 \
             ! x264enc tune=zerolatency key-int-max=30 \
             ! video/x-h264,stream-format=byte-stream,alignment=au,profile=high ! appsink name=out sync=false",
        )
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let out = encoder.by_name("out").unwrap().downcast::<AppSink>().unwrap();
        encoder.set_state(gst::State::Playing).unwrap();

        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        let window_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let webview = webkit2gtk::WebView::new();
        window_box.pack_start(&webview, true, true, 0);
        window.add(&window_box);
        window.set_default_size(640, 480);
        window.show_all();

        let viewer = Viewer::new(window_box.clone()).unwrap();
        let area = video_area(&window_box).unwrap();
        assert_eq!(window_box.children().len(), 1, "the WebView moved into the overlay");
        assert_eq!(webview.parent(), area.parent(), "the WebView is stacked over the video");
        assert_eq!(area.children().len(), 1);

        let mut sent = 0u32;
        while let Ok(sample) = out.pull_sample() {
            let buffer = sample.buffer().unwrap();
            let frame = ReassembledFrame {
                frame_id: sent,
                codec: VideoCodec::H264 as u8,
                timestamp_us: sent as u64 * 16_667,
                is_keyframe: !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
                fec_recovered_shards: 0,
                payload: buffer.map_readable().unwrap().to_vec().into(),
                meta: Default::default(),
            };
            // A live stream arrives paced while GTK draws; a burst would trip the backlog rule.
            while viewer.source.property::<u64>("current-level-buffers") >= 8 {
                while gtk::events_pending() {
                    gtk::main_iteration();
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(viewer.offer(&frame));
            sent += 1;
            // Paced like a live 60 fps stream; a burst of 40+ is treated as a stalled decoder.
            let next = Instant::now() + Duration::from_millis(16);
            while Instant::now() < next {
                while gtk::events_pending() {
                    gtk::main_iteration();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(sent, 90);

        let deadline = Instant::now() + Duration::from_secs(20);
        while viewer.playback().presented < 90 && !viewer.playback().failed && Instant::now() < deadline {
            while gtk::events_pending() {
                gtk::main_iteration();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let playback = viewer.playback();
        println!("{playback:?}");
        assert!(!playback.failed);
        assert_eq!(playback.size, Some((320, 240)));
        assert_eq!(playback.presented, 90, "every frame is decoded and drawn");

        // A frame after a gap is not decoded, and a keyframe is asked for once.
        let after_gap = ReassembledFrame {
            frame_id: sent + 5,
            codec: VideoCodec::H264 as u8,
            timestamp_us: 2_000_000,
            is_keyframe: false,
            fec_recovered_shards: 0,
            payload: vec![0; 8].into(),
            meta: Default::default(),
        };
        assert!(viewer.offer(&after_gap));
        assert!(viewer.take_keyframe_request());
        assert!(viewer.offer(&ReassembledFrame { frame_id: sent + 6, ..after_gap }));
        assert!(!viewer.take_keyframe_request());

        viewer
            .layout(SurfaceLayout {
                picture: SurfaceRect { x: 20, y: 10, width: 300, height: 200, rx: 0, ry: 0 },
                visible: true,
            })
            .unwrap();
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        let widget = viewer.sink.property::<gtk::Widget>("widget");
        assert!(widget.is_visible());
        let position = widget.translate_coordinates(&area, 0, 0);
        assert_eq!(position, Some((20, 10)));
        assert_eq!((widget.allocated_width(), widget.allocated_height()), (300, 200));

        drop(viewer);
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        assert!(area.children().is_empty(), "the video widget is removed with the viewer");
        encoder.set_state(gst::State::Null).unwrap();
    }
}
