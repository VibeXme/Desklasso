//! Linux viewer: GStreamer decodes H.264 (VA-API on Intel/AMD, software otherwise), and H.265
//! where the graphics card does it, and draws into a GTK sink widget stacked under the
//! transparent WebView, so the page stays on top.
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
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}},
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
    /// Not measured: GStreamer keeps the queue.
    pub wait_us: u64,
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
    /// When the decoder was first given something it has not answered with a picture, and how
    /// many frames it got since.
    unanswered: Option<Instant>,
    given: u32,
}

impl Shared {
    /// Some drivers accept a stream and then show nothing, without an error. A pause of the
    /// stream looks alike to a decoder that holds a few frames back, so those count too.
    fn silent(&self) -> bool {
        self.given >= 45 && self.unanswered.is_some_and(|since| since.elapsed() > Duration::from_secs(3))
    }

    /// Asks at once, and again every 2 s in case the request or the keyframe was lost.
    fn request_keyframe(&mut self) {
        if self.asked_keyframe.is_none_or(|asked| asked.elapsed() >= Duration::from_secs(2)) {
            self.asked_keyframe = Some(Instant::now());
            self.playback.needs_keyframe = true;
        }
    }
}

/// One pipeline per codec, because a host may change codec in the middle of a stream.
pub struct Viewer {
    /// H.264, then H.265 where a graphics card decodes it, then H.264 without the graphics card
    /// for when the first one fails.
    screens: Vec<Screen>,
    /// The codec arriving, and the one on screen. They differ until its first picture is there.
    current: AtomicUsize,
    shown: AtomicUsize,
    layout: Mutex<Option<SurfaceLayout>>,
}

struct Screen {
    codec: VideoCodec,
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
        let hevc = prefer_hardware_decoder();
        Self::open(&window_box, hevc)
    }

    fn open(window_box: &gtk::Box, hevc: bool) -> Result<Self, String> {
        let area = video_area(window_box)?;
        let mut screens = vec![Screen::open(&area, VideoCodec::H264)?];
        if hevc {
            match Screen::open(&area, VideoCodec::Hevc) {
                Ok(screen) => screens.push(screen),
                Err(error) => tracing::warn!(%error, "H.265 viewing is unavailable"),
            }
        }
        if let Some(decoder) = ["avdec_h264", "openh264dec"].into_iter().find(|name| gst::ElementFactory::find(name).is_some()) {
            match Screen::start(&area, decoder, "videoconvert ! gtksink", VideoCodec::H264) {
                Ok(screen) => screens.push(screen),
                Err(error) => tracing::warn!(%error, "H.264 has no software spare"),
            }
        }
        Ok(Self { screens, current: AtomicUsize::new(0), shown: AtomicUsize::new(0), layout: Mutex::new(None) })
    }

    /// Whether the host may send H.265. Not any more once it has failed here.
    pub fn takes_hevc(&self) -> bool {
        self.screens.iter().any(|screen| screen.codec == VideoCodec::Hevc && !screen.playback().failed)
    }

    fn current(&self) -> &Screen {
        &self.screens[self.current.load(Ordering::Acquire)]
    }

    pub fn layout(&self, layout: SurfaceLayout) -> Result<(), String> {
        *self.layout.lock().unwrap_or_else(|e| e.into_inner()) = Some(layout.clone());
        let shown = self.shown.load(Ordering::Acquire);
        for (index, screen) in self.screens.iter().enumerate() {
            place(&screen.sink, &screen.shared, &layout, index == shown);
        }
        Ok(())
    }

    pub fn offer(&self, frame: &ReassembledFrame) -> bool {
        let codec = VideoCodec::from_u8(frame.codec);
        // Each one that fails here hands this frame to the next.
        let accepted = (0..self.screens.len()).any(|index| {
            let screen = &self.screens[index];
            Some(screen.codec) == codec && !screen.playback().failed && self.offer_to(index, frame)
        });
        // The WebView decodes H.264 at best: H.265 that failed here waits for the host to switch.
        accepted || codec == Some(VideoCodec::Hevc) && self.screens.iter().any(|screen| Some(screen.codec) == codec)
    }

    fn offer_to(&self, index: usize, frame: &ReassembledFrame) -> bool {
        let screen = &self.screens[index];
        if self.current.swap(index, Ordering::AcqRel) != index {
            screen.shared.lock().unwrap_or_else(|e| e.into_inner()).playback.size = None;
        }
        let accepted = screen.offer(frame);
        if self.shown.load(Ordering::Acquire) != index && screen.playback().size.is_some() {
            self.shown.store(index, Ordering::Release);
            if let Some(layout) = self.layout.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                let screens: Vec<_> = self.screens.iter().map(|s| (s.sink.clone(), s.shared.clone())).collect();
                glib::idle_add_once(move || {
                    for (at, (sink, shared)) in screens.iter().enumerate() {
                        place(sink, shared, &layout, at == index);
                    }
                });
            }
        }
        accepted
    }

    pub fn playback(&self) -> Playback {
        let mut playback = self.current().playback();
        // The picture before a codec change stays up until the next one is there.
        if playback.size.is_none() && !playback.failed {
            playback.size = self.screens[self.shown.load(Ordering::Acquire)].playback().size;
        }
        playback
    }

    pub fn take_keyframe_request(&self) -> bool {
        std::mem::take(&mut self.current().shared.lock().unwrap_or_else(|e| e.into_inner()).playback.needs_keyframe)
    }
}

/// Puts a screen's picture where the page wants it. Only on the UI thread.
fn place(sink: &gst::Element, shared: &Mutex<Shared>, layout: &SurfaceLayout, front: bool) {
    let widget = sink.property::<gtk::Widget>("widget");
    let picture = &layout.picture;
    let playback = shared.lock().unwrap_or_else(|e| e.into_inner()).playback;
    if !front || !layout.visible || picture.width <= 0 || picture.height <= 0 || playback.failed || playback.size.is_none() {
        widget.hide();
        return;
    }
    // The page reports device pixels; GTK places widgets in logical ones.
    let scale = widget.scale_factor().max(1);
    if let Some(area) = widget.parent().and_then(|p| p.downcast::<gtk::Fixed>().ok()) {
        area.move_(&widget, picture.x / scale, picture.y / scale);
    }
    // GtkFixed sizes children to their minimum, which this sets (the sink's own is 1 px).
    widget.set_size_request(picture.width / scale, picture.height / scale);
    widget.show();
}

const BROKEN: &str = "Unexpected GStreamer pipeline";

impl Screen {
    fn open(area: &gtk::Fixed, codec: VideoCodec) -> Result<Self, String> {
        let mut last_error = String::from("No GTK video sink: install the GStreamer GTK plugin (Arch: gst-plugin-gtk; Ubuntu/Debian: gstreamer1.0-gtk3)");
        // GL first; the cairo sink still beats WebView decoding when GL is unavailable.
        for sink in ["glupload ! glcolorconvert ! gtkglsink", "videoconvert ! gtksink"] {
            let factory = sink.rsplit(' ').next().unwrap_or(sink);
            if gst::ElementFactory::find(factory).is_none() {
                continue;
            }
            match Self::start(area, "decodebin", sink, codec) {
                Ok(screen) => {
                    tracing::info!(sink = factory, ?codec, "Linux native viewer started");
                    return Ok(screen);
                }
                Err(error) => {
                    tracing::warn!(%error, sink = factory, "Linux native viewer sink failed");
                    last_error = error;
                }
            }
        }
        Err(last_error)
    }

    fn start(area: &gtk::Fixed, decoder: &str, sink: &str, codec: VideoCodec) -> Result<Self, String> {
        let name = if codec == VideoCodec::Hevc { "h265" } else { "h264" };
        let pipeline = gst::parse_launch(&format!(
            "appsrc name=in is-live=true do-timestamp=true format=time max-bytes=0 \
             caps=\"video/x-{name},stream-format=byte-stream,alignment=au\" \
             ! {name}parse ! {decoder} name=decode ! {sink} name=view sync=false force-aspect-ratio=false"
        ))
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| BROKEN)?;
        let source = pipeline.by_name("in").and_then(|e| e.downcast::<AppSrc>().ok()).ok_or(BROKEN)?;
        let sink = pipeline.by_name("view").ok_or(BROKEN)?;
        // A decoder fed pictures before its first keyframe can raise an error and end playback.
        let shared = Arc::new(Mutex::new(Shared { awaiting_keyframe: true, ..Default::default() }));

        if let Some(decode) = pipeline.by_name("decode").filter(|_| decoder == "decodebin") {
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
        source.static_pad("src").ok_or(BROKEN)?.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let (frame, next) = {
                let mut shared = queue.lock().unwrap_or_else(|e| e.into_inner());
                (shared.waiting.pop_front(), shared.waiting.front().map(|&(_, sent_us)| sent_us))
            };
            if let Some((arrival, sent_us)) = frame {
                let hold = pace.lock().unwrap_or_else(|e| e.into_inner()).hold(Instant::now(), arrival, sent_us, next);
                std::thread::sleep(hold);
            }
            gst::PadProbeReturn::Ok
        });
        let counter = shared.clone();
        let size = Mutex::new(None);
        sink.static_pad("sink").ok_or(BROKEN)?.add_probe(
            gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM,
            move |_, info| {
                let mut shared = counter.lock().unwrap_or_else(|e| e.into_inner());
                match &info.data {
                    Some(gst::PadProbeData::Buffer(_)) => {
                        shared.unanswered = None;
                        shared.given = 0;
                        shared.playback.size = *size.lock().unwrap_or_else(|e| e.into_inner());
                        shared.playback.decoded += 1;
                        shared.playback.presented += 1;
                        shared.playback.render_attempts += 1;
                    }
                    Some(gst::PadProbeData::Event(event)) => {
                        if let gst::EventView::Caps(caps) = event.view()
                            && let Ok(info) = gstreamer_video::VideoInfo::from_caps(caps.caps())
                        {
                            *size.lock().unwrap_or_else(|e| e.into_inner()) = Some((info.width(), info.height()));
                        }
                    }
                    _ => {}
                }
                gst::PadProbeReturn::Ok
            },
        );
        let errors = shared.clone();
        pipeline.bus().ok_or(BROKEN)?.set_sync_handler(move |_, message| {
            if let gst::MessageView::Error(error) = message.view() {
                tracing::warn!(error = %error.error(), debug = ?error.debug(), "Linux native decoder failed");
                errors.lock().unwrap_or_else(|e| e.into_inner()).playback.failed = true;
            }
            gst::BusSyncReply::Drop
        });

        let widget = sink.property::<gtk::Widget>("widget");
        widget.set_no_show_all(true);
        area.put(&widget, 0, 0);
        // From here Drop undoes the widget and pipeline, also on the error returns below.
        let screen = Self { codec, pipeline, source, sink, shared };
        // Sinks open GL when they start, so a sink without GL fails here, not later.
        screen.pipeline.set_state(gst::State::Playing).map_err(|error| error.to_string())?;
        if screen.playback().failed {
            return Err("The GTK video sink could not start".into());
        }
        Ok(screen)
    }

    fn offer(&self, frame: &ReassembledFrame) -> bool {
        // Same backlog rule as the Windows viewer: past this the decoder has stopped keeping up.
        const MAX_BACKLOG: u64 = 40;
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if shared.playback.failed {
            return false;
        }
        if shared.silent() {
            tracing::warn!(codec = ?self.codec, "The decoder shows nothing; trying another one");
            shared.playback.failed = true;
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
        shared.unanswered.get_or_insert_with(Instant::now);
        shared.given += 1;
        drop(shared);
        self.source.push_buffer(gst::Buffer::from_slice(frame.payload.clone())).is_ok()
    }

    fn playback(&self) -> Playback {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).playback
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).playback.failed = true;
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
/// True when a graphics card decodes H.265 too: GStreamer lists only what the driver offers.
fn prefer_hardware_decoder() -> bool {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let prefer = |name: &str| {
        let Some(factory) = gst::ElementFactory::find(name) else { return false };
        if factory.rank().into_glib() <= gst::Rank::Primary.into_glib() {
            let feature = factory.upcast_ref::<gst::PluginFeature>();
            unsafe {
                gst::ffi::gst_plugin_feature_set_rank(feature.to_glib_none().0, gst::ffi::GST_RANK_PRIMARY as u32 + 1)
            };
        }
        true
    };
    prefer("vah264dec");
    ["vah265dec", "nvh265dec", "vaapih265dec"].into_iter().any(prefer)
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
    fn viewer_decodes_and_shows_h264_and_h265() {
        gtk::init().unwrap();
        gst::init().unwrap();

        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        let window_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let webview = webkit2gtk::WebView::new();
        window_box.pack_start(&webview, true, true, 0);
        window.add(&window_box);
        window.set_default_size(640, 480);
        window.show_all();

        let h265 = gst::ElementFactory::find("x265enc").is_some();
        let viewer = Viewer::open(&window_box, h265).unwrap();
        let area = video_area(&window_box).unwrap();
        assert_eq!(window_box.children().len(), 1, "the WebView moved into the overlay");
        assert_eq!(webview.parent(), area.parent(), "the WebView is stacked over the video");
        assert_eq!(area.children().len(), 2 + usize::from(h265), "with the software spare");
        viewer.layout(wanted()).unwrap();

        let mut sent = 0;
        shows(&viewer, VideoCodec::H264, (320, 240), &mut sent);
        if h265 {
            // The host changes codec in the middle of a stream, and back again.
            shows(&viewer, VideoCodec::Hevc, (640, 360), &mut sent);
            shows(&viewer, VideoCodec::H264, (320, 240), &mut sent);
            // H.265 that stopped working is not asked for any more, and never reaches the WebView.
            viewer.current.store(1, Ordering::Release);
            viewer.screens[1].shared.lock().unwrap().playback.failed = true;
            assert!(!viewer.takes_hevc());
            assert!(viewer.offer(&picture(sent, VideoCodec::Hevc, true, vec![0; 8])));
            assert!(viewer.playback().failed);
        } else {
            println!("x265enc is missing: H.265 not tried");
        }

        // A graphics decoder that shows nothing hands over to the software one.
        {
            let mut shared = viewer.screens[0].shared.lock().unwrap();
            shared.unanswered = Instant::now().checked_sub(Duration::from_secs(4));
            assert!(!shared.silent(), "a pause is not a failure");
            shared.given = 45;
        }
        shows(&viewer, VideoCodec::H264, (320, 240), &mut sent);
        assert!(viewer.screens[0].playback().failed);

        // A frame after a gap is not decoded, and a keyframe is asked for once.
        assert!(viewer.offer(&picture(sent + 5, VideoCodec::H264, false, vec![0; 8])));
        assert!(viewer.take_keyframe_request());
        assert!(viewer.offer(&picture(sent + 6, VideoCodec::H264, false, vec![0; 8])));
        assert!(!viewer.take_keyframe_request());

        drop(viewer);
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        assert!(area.children().is_empty(), "the video widget is removed with the viewer");
    }

    fn wanted() -> SurfaceLayout {
        SurfaceLayout { picture: SurfaceRect { x: 20, y: 10, width: 300, height: 200, rx: 0, ry: 0 }, visible: true }
    }

    fn picture(frame_id: u32, codec: VideoCodec, is_keyframe: bool, payload: Vec<u8>) -> ReassembledFrame {
        ReassembledFrame {
            frame_id,
            codec: codec as u8,
            timestamp_us: frame_id as u64 * 16_667,
            is_keyframe,
            fec_recovered_shards: 0,
            payload: payload.into(),
            meta: Default::default(),
        }
    }

    /// Sends 90 pictures in `codec` and checks that each is decoded and the right widget shows them.
    fn shows(viewer: &Viewer, codec: VideoCodec, (width, height): (u32, u32), sent: &mut u32) {
        let (encoder, media) = match codec {
            VideoCodec::Hevc => ("x265enc tune=zerolatency speed-preset=ultrafast key-int-max=30", "video/x-h265"),
            _ => ("x264enc tune=zerolatency key-int-max=30", "video/x-h264"),
        };
        let encoder = gst::parse_launch(&format!(
            "videotestsrc num-buffers=90 ! video/x-raw,format=I420,width={width},height={height},framerate=30/1 \
             ! {encoder} ! {media},stream-format=byte-stream,alignment=au ! appsink name=out sync=false"
        ))
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let out = encoder.by_name("out").unwrap().downcast::<AppSink>().unwrap();
        encoder.set_state(gst::State::Playing).unwrap();
        let index = viewer.screens.iter().position(|screen| {
            let shared = screen.shared.lock().unwrap();
            screen.codec == codec && !shared.playback.failed && !shared.silent()
        }).unwrap();
        let screen = &viewer.screens[index];
        let before = screen.playback().presented;
        let first = *sent;
        while let Ok(sample) = out.pull_sample() {
            let buffer = sample.buffer().unwrap();
            let keyframe = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
            let frame = picture(*sent, codec, keyframe, buffer.map_readable().unwrap().to_vec());
            // A live stream arrives paced while GTK draws; a burst would trip the backlog rule.
            while screen.source.property::<u64>("current-level-buffers") >= 8 {
                while gtk::events_pending() {
                    gtk::main_iteration();
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(viewer.offer(&frame));
            *sent += 1;
            // Paced like a live 60 fps stream; a burst of 40+ is treated as a stalled decoder.
            let next = Instant::now() + Duration::from_millis(16);
            while Instant::now() < next {
                while gtk::events_pending() {
                    gtk::main_iteration();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        encoder.set_state(gst::State::Null).unwrap();
        assert_eq!(*sent - first, 90);

        let deadline = Instant::now() + Duration::from_secs(20);
        while screen.playback().presented < before + 90 && !viewer.playback().failed && Instant::now() < deadline {
            while gtk::events_pending() {
                gtk::main_iteration();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let playback = viewer.playback();
        println!("{codec:?} {playback:?}");
        assert!(!playback.failed);
        assert_eq!(playback.size, Some((width, height)));
        assert_eq!(playback.presented, before + 90, "every frame is decoded and drawn");

        viewer.layout(wanted()).unwrap();
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        for (at, other) in viewer.screens.iter().enumerate() {
            assert_eq!(other.sink.property::<gtk::Widget>("widget").is_visible(), at == index, "{codec:?}: only its own picture shows");
        }
        let widget = screen.sink.property::<gtk::Widget>("widget");
        let area = widget.parent().unwrap();
        assert_eq!(widget.translate_coordinates(&area, 0, 0), Some((20, 10)));
        assert_eq!((widget.allocated_width(), widget.allocated_height()), (300, 200));
    }
}
