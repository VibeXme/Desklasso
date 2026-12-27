//! Screen hosting on Linux.
//!
//! Capture and encode are two GStreamer pipelines with this loop between them, so it decides
//! which picture is encoded and when, like the Windows host does:
//!   screen -> appsink -> [loop] -> appsrc -> scale/convert -> encoder -> appsink
//! Wayland shares the screen through the desktop portal (the system asks the person at the PC),
//! X11 reads it directly.
use super::*;
use crate::bitrate::{CaptureCadence, CaptureResolution};
use crate::encoder::is_keyframe;
use crate::input::DesktopArea;
use crate::net::hybrid::benchmark::{Encoded, FPS, Film, RATE, SIZE, Shot};
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use gstreamer_video::UpstreamForceKeyUnitEvent;
use std::os::fd::{AsRawFd, OwnedFd};


/// The AppImage brings its own GStreamer plugins, so only drivers can be missing there.
fn in_appimage() -> bool {
    std::env::var_os("APPIMAGE").is_some()
}

fn hardware_help() -> &'static str {
    if in_appimage() {
        "Encoding in software, which costs CPU and adds delay. For your graphics chip, install its VA-API \
         driver (Arch: intel-media-driver or libva-mesa-driver; Ubuntu/Debian: intel-media-va-driver or \
         mesa-va-drivers; Fedora: intel-media-driver or mesa-va-drivers)."
    } else {
        "Encoding in software, which costs CPU and adds delay. For your graphics chip, install \
         GStreamer's VA plugin and its driver (Arch: gst-plugin-va plus intel-media-driver or libva-mesa-driver; \
         Ubuntu/Debian: gstreamer1.0-plugins-bad plus intel-media-va-driver or mesa-va-drivers)."
    }
}

/// Names the missing VA-API driver for this PC's graphics chips, such as intel-media-driver on 11th gen Intel.
fn va_help() -> Option<&'static str> {
    let vendors: Vec<u32> = list_gpus().iter().map(|gpu| gpu.vendor_id).collect();
    super::linux_setup::va_driver_help(&vendors)
}

fn install_help() -> &'static str {
    if in_appimage() {
        "If this keeps happening, try the .deb, .rpm or Arch package, which use your system's GStreamer."
    } else {
        "Install your distribution's GStreamer \"good\", \"bad\" and \"ugly\" plugin packages."
    }
}

use crate::input::type_linux::is_wayland;

/// The desktop's yes to sharing the screen, so it does not ask again.
struct Permission(StdMutex<Option<String>>, &'static str);
static REMOTE_PERMISSION: Permission = Permission(StdMutex::new(None), "screen-permission-remote");
static CAST_PERMISSION: Permission = Permission(StdMutex::new(None), "screen-permission-cast");

impl Permission {
    /// Someone who starts hosting by hand is asked once per app start, so they can pick another
    /// screen. Hosting that starts by itself uses the last yes, because nobody may be there.
    fn get(&self, app: &AppHandle, unattended: bool) -> Option<String> {
        let here = self.0.lock().ok().and_then(|token| token.clone());
        here.or_else(|| std::fs::read_to_string(self.file(app)?).ok().filter(|token| unattended && !token.is_empty()))
    }

    /// Each one works once; the desktop gives the next along.
    fn keep(&self, app: &AppHandle, token: Option<&str>) {
        if let Ok(mut here) = self.0.lock() {
            *here = token.map(str::to_owned);
        }
        let Some(file) = self.file(app) else { return };
        let kept = match token {
            Some(token) => std::fs::write(file, token),
            None => std::fs::write(file, ""),
        };
        if let Err(error) = kept {
            tracing::warn!(%error, "the screen permission could not be saved");
        }
    }

    fn file(&self, app: &AppHandle) -> Option<std::path::PathBuf> {
        Some(app.path().app_local_data_dir().ok()?.join(self.1))
    }
}

/// Keeps the screen on and the computer awake until dropped. Playing with a controller does not
/// count as use, so the desktop would lock in the middle of a game.
struct Awake(#[allow(dead_code)] tokio::sync::oneshot::Sender<()>);

impl Awake {
    fn start() -> Self {
        let (hold, done) = tokio::sync::oneshot::channel();
        tauri::async_runtime::spawn(async move {
            const WHY: &str = "Someone is using this computer through Desklasso";
            // Both end with their connection. Desktops know one, the other or both.
            let screen = async {
                let bus = zbus::Connection::session().await?;
                let name = "org.freedesktop.ScreenSaver";
                bus.call_method(Some(name), "/org/freedesktop/ScreenSaver", Some(name), "Inhibit", &("Desklasso", WHY)).await?;
                zbus::Result::Ok(bus)
            };
            let sleep = async {
                let bus = zbus::Connection::system().await?;
                let ask = ("sleep:idle", "Desklasso", WHY, "block");
                let reply = bus
                    .call_method(Some("org.freedesktop.login1"), "/org/freedesktop/login1", Some("org.freedesktop.login1.Manager"), "Inhibit", &ask)
                    .await?;
                let lock: zbus::OwnedFd = reply.body().deserialize()?;
                zbus::Result::Ok(lock)
            };
            let (screen, sleep) = tokio::join!(screen, sleep);
            if let (Err(screen), Err(sleep)) = (&screen, &sleep) {
                tracing::warn!(%screen, %sleep, "this desktop may lock the screen while someone watches");
            }
            let _ = done.await;
        });
        Self(hold)
    }
}

/// A monitor the host can pick. Wayland has none: the system's own dialog asks there.
#[derive(Serialize)]
pub(super) struct Display {
    id: String,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
}

pub(super) fn list_displays(app: &AppHandle) -> Result<Vec<Display>, String> {
    if is_wayland() {
        return Ok(Vec::new());
    }
    Ok(app
        .available_monitors()
        .map_err(|e| e.to_string())?
        .iter()
        .filter_map(|monitor| {
            Some(Display {
                id: monitor.name()?.clone(),
                width: monitor.size().width,
                height: monitor.size().height,
                x: monitor.position().x,
                y: monitor.position().y,
            })
        })
        .collect())
}

/// The screens a viewer can move the picture between. On Wayland the system's own dialog
/// chose one screen and there is nothing to switch to.
fn host_displays(app: &AppHandle) -> Option<Vec<crate::protocol::HostDisplay>> {
    let main = app.primary_monitor().ok().flatten().and_then(|m| m.name().cloned());
    let displays = list_displays(app).ok()?;
    Some(
        displays
            .into_iter()
            .map(|d| crate::protocol::HostDisplay {
                main: main.as_deref() == Some(d.id.as_str()),
                id: d.id,
                width: d.width,
                height: d.height,
                x: 0,
                y: 0,
            })
            .collect(),
    )
}

type Rect = (f64, f64, f64, f64);

/// Where `part` sits in the box around all `monitors`, as fractions.
fn desktop_area(part: Rect, monitors: &[Rect]) -> DesktopArea {
    let left = monitors.iter().map(|m| m.0).fold(f64::INFINITY, f64::min);
    let top = monitors.iter().map(|m| m.1).fold(f64::INFINITY, f64::min);
    let width = monitors.iter().map(|m| m.0 + m.2).fold(f64::NEG_INFINITY, f64::max) - left;
    let height = monitors.iter().map(|m| m.1 + m.3).fold(f64::NEG_INFINITY, f64::max) - top;
    if monitors.is_empty() || width <= 0.0 || height <= 0.0 {
        return DesktopArea::default();
    }
    DesktopArea {
        x: ((part.0 - left) / width) as f32,
        y: ((part.1 - top) / height) as f32,
        width: (part.2 / width) as f32,
        height: (part.3 / height) as f32,
    }
}

type CastSession = ashpd::desktop::Session<ashpd::desktop::screencast::Screencast>;
type RemoteSession = ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>;

/// The portal's screen share, with keyboard control when the desktop gave it.
enum PortalSession {
    Cast(CastSession),
    Remote(Arc<RemoteSession>),
}

/// What to capture. Dropping it ends the portal's screen share.
struct Screen {
    source: Source,
    area: DesktopArea,
}

enum Source {
    Portal { session: PortalSession, fd: OwnedFd, node: u32 },
    X11 { x: i32, y: i32, width: u32, height: u32 },
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Source::Portal { session, .. } = &self.source {
            let _ = tauri::async_runtime::block_on(async {
                match session {
                    PortalSession::Cast(session) => session.close().await,
                    PortalSession::Remote(session) => session.close().await,
                }
            });
        }
    }
}

impl Screen {
    /// True when the X11 screen captured here is no longer where, or as big as, it was.
    fn moved(&self, app: &AppHandle) -> bool {
        let Source::X11 { x, y, width, height } = self.source else { return false };
        app.available_monitors().is_ok_and(|monitors| {
            !monitors.is_empty()
                && !monitors.iter().any(|m| {
                    (m.position().x, m.position().y, m.size().width, m.size().height) == (x, y, width, height)
                })
        })
    }

    async fn open(app: &AppHandle, display: Option<&str>, pointer: bool, unattended: bool) -> Result<Self, String> {
        let monitors = app.available_monitors().map_err(|e| e.to_string())?;
        // The portal reports logical coordinates, X11 needs pixels.
        let wayland = is_wayland();
        let rect = |m: &tauri::Monitor| -> Rect {
            let scale = if wayland { m.scale_factor() } else { 1.0 };
            (
                f64::from(m.position().x) / scale,
                f64::from(m.position().y) / scale,
                f64::from(m.size().width) / scale,
                f64::from(m.size().height) / scale,
            )
        };
        let layout: Vec<Rect> = monitors.iter().map(rect).collect();
        if wayland {
            return Self::open_portal(app, &layout, pointer, unattended).await.map_err(|error| match error {
                ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
                    "Screen sharing was not allowed. Start hosting again and choose a screen in the system's dialog.".to_string()
                }
                error => format!(
                    "Your desktop could not share the screen ({error}). {}",
                    super::linux_setup::screen_share_help()
                ),
            });
        }
        let monitor = monitors
            .iter()
            .find(|m| display.is_some() && m.name().map(String::as_str) == display)
            .cloned()
            .or(app.primary_monitor().map_err(|e| e.to_string())?)
            .or_else(|| monitors.first().cloned())
            .ok_or("No screen found to share.")?;
        Ok(Self {
            area: desktop_area(rect(&monitor), &layout),
            source: Source::X11 {
                x: monitor.position().x,
                y: monitor.position().y,
                width: monitor.size().width,
                height: monitor.size().height,
            },
        })
    }

    /// Shares the screen through the desktop's portal. Asks for keyboard control in the same
    /// dialog where the desktop offers it, so text typed on a phone works in any layout.
    async fn open_portal(app: &AppHandle, monitors: &[Rect], pointer: bool, unattended: bool) -> ashpd::Result<Self> {
        match Self::open_remote(app, monitors, pointer, unattended).await {
            Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
                Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled))
            }
            Err(error) => {
                tracing::info!(%error, "remote control portal unavailable, sharing the screen only");
                Self::open_cast(app, monitors, pointer, unattended).await
            }
            opened => opened,
        }
    }

    async fn open_remote(app: &AppHandle, monitors: &[Rect], pointer: bool, unattended: bool) -> ashpd::Result<Self> {
        use ashpd::desktop::PersistMode;
        use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
        use ashpd::desktop::screencast::{Screencast, SelectSourcesOptions, SourceType};

        let remote = Arc::new(RemoteDesktop::new().await?);
        if !remote.available_device_types().await?.contains(DeviceType::KEYBOARD) {
            return Err(ashpd::Error::NoResponse);
        }
        let cast = Screencast::new().await?;
        let cursor = cursor_mode(&cast, pointer).await;
        let session = Arc::new(remote.create_session(Default::default()).await?);
        let token = REMOTE_PERMISSION.get(app, unattended);
        let opened: ashpd::Result<(OwnedFd, u32, DesktopArea)> = async {
            remote
                .select_devices(
                    &session,
                    SelectDevicesOptions::default()
                        .set_devices(DeviceType::KEYBOARD)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token.as_deref()),
                )
                .await?
                .response()?;
            cast.select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(cursor)
                    .set_sources(SourceType::MONITOR)
                    .set_multiple(false),
            )
            .await?
            .response()?;
            let started = remote.start(&session, None, Default::default()).await?.response()?;
            REMOTE_PERMISSION.keep(app, started.restore_token());
            let stream = started.streams().first().ok_or(ashpd::Error::NoResponse)?;
            let area = stream_area(stream, monitors);
            let fd = cast.open_pipe_wire_remote(&*session, Default::default()).await?;
            Ok((fd, stream.pipe_wire_node_id(), area))
        }
        .await;
        match opened {
            Ok((fd, node, area)) => {
                crate::input::type_linux::attach_portal(remote, &session);
                Ok(Self { source: Source::Portal { session: PortalSession::Remote(session), fd, node }, area })
            }
            Err(error) => {
                let _ = session.close().await;
                Err(error)
            }
        }
    }

    async fn open_cast(app: &AppHandle, monitors: &[Rect], pointer: bool, unattended: bool) -> ashpd::Result<Self> {
        use ashpd::desktop::PersistMode;
        use ashpd::desktop::screencast::{Screencast, SelectSourcesOptions, SourceType};

        let proxy = Screencast::new().await?;
        let cursor = cursor_mode(&proxy, pointer).await;
        let session = proxy.create_session(Default::default()).await?;
        let token = CAST_PERMISSION.get(app, unattended);
        let opened: ashpd::Result<(OwnedFd, u32, DesktopArea)> = async {
            proxy
                .select_sources(
                    &session,
                    SelectSourcesOptions::default()
                        .set_cursor_mode(cursor)
                        .set_sources(SourceType::MONITOR)
                        .set_multiple(false)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token.as_deref()),
                )
                .await?
                .response()?;
            let streams = proxy.start(&session, None, Default::default()).await?.response()?;
            CAST_PERMISSION.keep(app, streams.restore_token());
            let stream = streams.streams().first().ok_or(ashpd::Error::NoResponse)?;
            let area = stream_area(stream, monitors);
            let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await?;
            Ok((fd, stream.pipe_wire_node_id(), area))
        }
        .await;
        match opened {
            Ok((fd, node, area)) => Ok(Self { source: Source::Portal { session: PortalSession::Cast(session), fd, node }, area }),
            Err(error) => {
                let _ = session.close().await;
                Err(error)
            }
        }
    }
}

async fn cursor_mode(
    proxy: &ashpd::desktop::screencast::Screencast,
    pointer: bool,
) -> Option<ashpd::desktop::screencast::CursorMode> {
    use ashpd::desktop::screencast::CursorMode;
    let wanted = if pointer { CursorMode::EMBEDDED } else { CursorMode::HIDDEN };
    proxy
        .available_cursor_modes()
        .await
        .is_ok_and(|modes| modes.contains(wanted))
        .then_some(wanted)
}

fn stream_area(stream: &ashpd::desktop::screencast::Stream, monitors: &[Rect]) -> DesktopArea {
    match (stream.position(), stream.size()) {
        (Some((x, y)), Some((w, h))) if monitors.len() > 1 => {
            desktop_area((x.into(), y.into(), w.into(), h.into()), monitors)
        }
        _ => DesktopArea::default(),
    }
}

/// Sets a property from text when this GStreamer version has it and accepts the value.
fn set(element: &gst::Element, name: &str, value: &str) {
    if let Some(spec) = element.find_property(name)
        && let Ok(value) = glib::Value::deserialize(value, spec.value_type())
    {
        element.set_property_from_value(name, &value);
    }
}

fn bus_error(pipeline: &gst::Pipeline) -> Option<String> {
    let message = pipeline
        .bus()?
        .pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])?;
    Some(match message.view() {
        gst::MessageView::Error(error) => error.error().to_string(),
        _ => "the stream ended".into(),
    })
}

fn play(pipeline: &gst::Pipeline) -> Result<(), String> {
    pipeline.set_state(gst::State::Playing).map(|_| ()).map_err(|error| {
        let reason = bus_error(pipeline).unwrap_or_else(|| error.to_string());
        let _ = pipeline.set_state(gst::State::Null);
        reason
    })
}

fn launch(description: &str) -> Result<gst::Pipeline, String> {
    gst::parse_launch(description)
        .map_err(|e| format!("{e}. {}", install_help()))?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "Unexpected GStreamer pipeline".to_string())
}

use super::pw_capture::{Mailbox, PwCapture};

/// Who reads the screen: GStreamer, or Desklasso's own PipeWire reader where GStreamer can't.
enum Feed {
    Gst(gst::Pipeline),
    Native(PwCapture),
}

/// How long one way of reading the screen gets before the next is tried.
const FIRST_PICTURE: Duration = Duration::from_secs(4);

/// The newest screen picture, delivered by the capture's own thread.
struct Capture {
    feed: Feed,
    mailbox: Mailbox,
}

impl Capture {
    fn start(source: &Source, fps: u16, pointer: bool) -> Result<Self, String> {
        crate::report::set_capture(if matches!(source, Source::Portal { .. }) { "PipeWire" } else { "X11" });
        let gst = Self::start_gst(source, fps, pointer);
        let Source::Portal { fd, node, .. } = source else { return gst };
        // pipewiresrc can start without complaint and then fail, or never send a picture, so
        // only a picture counts.
        let error = match gst.and_then(|capture| capture.with_picture()) {
            Ok(capture) => return Ok(capture),
            Err(error) => error,
        };
        // pipewiresrc knows only 8-bit formats in plain memory: a 10-bit screen, or a desktop
        // that shares only graphics memory, gets "no more input formats". Desklasso reads those itself,
        // from shared memory first, then from graphics memory the CPU can read.
        let mut reasons = vec![error.clone()];
        for linear in [false, true] {
            let native = PwCapture::start(Some(fd), *node, u32::from(fps), linear).and_then(|native| {
                let (format, mailbox) = (native.format(), native.mailbox.clone());
                Ok((Self { feed: Feed::Native(native), mailbox }.with_picture()?, format))
            });
            match native {
                Ok((capture, format)) => {
                    eprintln!("[host] pipewiresrc failed ({error}); Desklasso reads the screen itself ({format})");
                    return Ok(capture);
                }
                Err(reason) => reasons.push(reason),
            }
        }
        reasons.dedup();
        Err(format!(
            "Screen capture could not start: {}. {}",
            reasons.join("; "),
            super::linux_setup::screen_share_help()
        ))
    }

    fn start_gst(source: &Source, fps: u16, pointer: bool) -> Result<Self, String> {
        let head = match source {
            // Copies give PipeWire its few buffers back at once; a still screen keeps one here.
            Source::Portal { fd, node, .. } => format!(
                "pipewiresrc name=src fd={} path={node} always-copy=true do-timestamp=true",
                fd.as_raw_fd()
            ),
            Source::X11 { x, y, width, height } => format!(
                "ximagesrc name=src use-damage=false show-pointer={pointer} startx={x} starty={y} endx={} endy={} ! video/x-raw,framerate={fps}/1",
                x + *width as i32 - 1,
                y + *height as i32 - 1,
            ),
        };
        Self::from_element(&head)
    }

    /// Keeps the newest picture of a GStreamer source.
    fn from_element(head: &str) -> Result<Self, String> {
        let pipeline = launch(&format!(
            "{head} ! appsink name=out sync=false max-buffers=1 drop=true caps=video/x-raw"
        ))?;
        let sink = pipeline
            .by_name("out")
            .and_then(|e| e.downcast::<AppSink>().ok())
            .ok_or("Screen capture has no output")?;
        let mailbox: Mailbox = Arc::default();
        let publish = mailbox.clone();
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let mut slot = publish.0.lock().unwrap_or_else(|e| e.into_inner());
                    slot.sample = Some(sample);
                    slot.count += 1;
                    publish.1.notify_one();
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        play(&pipeline).map_err(|e| format!("Screen capture could not start: {e}"))?;
        Ok(Self { feed: Feed::Gst(pipeline), mailbox })
    }

    /// This capture once its first picture is there, which stays in the mailbox.
    fn with_picture(self) -> Result<Self, String> {
        let deadline = Instant::now() + FIRST_PICTURE;
        loop {
            // In short waits, since GStreamer's errors arrive on its bus, not in the mailbox.
            if let Some(sample) = self.wait(Instant::now() + Duration::from_millis(100)) {
                self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner()).sample.get_or_insert(sample);
                return Ok(self);
            }
            if let Some(error) = self.error() {
                return Err(error);
            }
            if Instant::now() >= deadline {
                return Err("the screen sent no picture".into());
            }
        }
    }

    /// Why the capture stopped, once it has.
    fn error(&self) -> Option<String> {
        match &self.feed {
            Feed::Gst(pipeline) => bus_error(pipeline),
            Feed::Native(native) => native.error(),
        }
    }

    /// Takes the newest picture, waiting for one until `deadline`.
    fn wait(&self, deadline: Instant) -> Option<gst::Sample> {
        let slot = self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner());
        let timeout = deadline.saturating_duration_since(Instant::now());
        self.mailbox
            .1
            .wait_timeout_while(slot, timeout, |slot| slot.sample.is_none() && slot.error.is_none())
            .unwrap_or_else(|e| e.into_inner())
            .0
            .sample
            .take()
    }

    fn take_count(&self) -> u32 {
        std::mem::take(&mut self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner()).count)
    }

    /// Only X11 can change this while running.
    fn set_pointer(&self, visible: bool) {
        if let Feed::Gst(pipeline) = &self.feed
            && let Some(source) = pipeline.by_name("src")
        {
            set(&source, "show-pointer", if visible { "true" } else { "false" });
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Feed::Gst(pipeline) = &self.feed {
            let _ = pipeline.set_state(gst::State::Null);
        }
    }
}

type Options = &'static [(&'static str, &'static str)];

struct EncoderKind {
    element: &'static str,
    label: &'static str,
    codec: VideoCodec,
    hardware: bool,
    /// Applied where the installed version knows them.
    options: Options,
}

const fn kind(
    element: &'static str,
    label: &'static str,
    codec: VideoCodec,
    hardware: bool,
    options: Options,
) -> EncoderKind {
    EncoderKind { element, label, codec, hardware, options }
}

const NVIDIA: Options = &[
    ("preset", "low-latency-hq"),
    ("preset", "p4"),
    ("tune", "ultra-low-latency"),
    ("zerolatency", "true"),
    ("rc-mode", "cbr"),
    ("bframes", "0"),
    ("b-adapt", "false"),
    ("rc-lookahead", "0"),
    ("gop-size", "-1"),
];
const VA: Options =
    &[("rate-control", "cbr"), ("b-frames", "0"), ("ref-frames", "1"), ("key-int-max", "1024")];
const VAAPI: Options =
    &[("rate-control", "cbr"), ("max-bframes", "0"), ("refs", "1"), ("keyframe-period", "1024")];
const VAAPI_LOW_POWER: Options = &[
    ("tune", "low-power"),
    ("rate-control", "cbr"),
    ("max-bframes", "0"),
    ("refs", "1"),
    ("keyframe-period", "1024"),
];
// Intel Quick Sync through oneVPL (GStreamer 1.22 and newer).
const QSV: Options = &[("rate-control", "cbr"), ("b-frames", "0"), ("ref-frames", "1"), ("gop-size", "1024")];
// Intel Quick Sync through the older Media SDK plugin, for distributions that ship it.
const MSDK: Options = &[
    ("rate-control", "cbr"),
    ("b-frames", "0"),
    ("ref-frames", "1"),
    ("gop-size", "1024"),
    ("target-usage", "7"),
    ("async-depth", "1"),
];
// V4L2 memory-to-memory encoders (Raspberry Pi, Rockchip and other ARM boards) take their
// settings as driver controls; the bitrate goes in through `set_bitrate`.
const V4L2: Options = &[];
const X264: Options = &[
    ("tune", "zerolatency"),
    ("speed-preset", "superfast"),
    ("key-int-max", "100000"),
    ("vbv-buf-capacity", "100"),
];
const OPENH264: Options = &[
    ("rate-control", "bitrate"),
    ("complexity", "low"),
    ("gop-size", "100000"),
    ("multi-thread", "0"),
];

/// Best first. Most elements only exist when the hardware does; the rest are tried.
const ENCODERS: &[EncoderKind] = &[
    kind("nvh265enc", "NVIDIA HEVC", VideoCodec::Hevc, true, NVIDIA),
    kind("vah265enc", "VA-API HEVC", VideoCodec::Hevc, true, VA),
    // Newer Intel GPUs (Gen 11+, Arc) only expose the low-power encoder.
    kind("vah265lpenc", "VA-API HEVC (low power)", VideoCodec::Hevc, true, VA),
    kind("vaapih265enc", "VA-API HEVC", VideoCodec::Hevc, true, VAAPI),
    // GStreamer before 1.22 has only vaapi, which needs telling when a chip (Intel 11th gen and
    // newer) has just the low-power encoder. Tried only after the line above fails.
    kind("vaapih265enc", "VA-API HEVC (low power)", VideoCodec::Hevc, true, VAAPI_LOW_POWER),
    kind("qsvh265enc", "Intel Quick Sync HEVC", VideoCodec::Hevc, true, QSV),
    kind("msdkh265enc", "Intel Quick Sync HEVC", VideoCodec::Hevc, true, MSDK),
    kind("v4l2h265enc", "V4L2 HEVC", VideoCodec::Hevc, true, V4L2),
    kind("nvh264enc", "NVIDIA H.264", VideoCodec::H264, true, NVIDIA),
    kind("vah264enc", "VA-API H.264", VideoCodec::H264, true, VA),
    kind("vah264lpenc", "VA-API H.264 (low power)", VideoCodec::H264, true, VA),
    kind("vaapih264enc", "VA-API H.264", VideoCodec::H264, true, VAAPI),
    kind("vaapih264enc", "VA-API H.264 (low power)", VideoCodec::H264, true, VAAPI_LOW_POWER),
    kind("qsvh264enc", "Intel Quick Sync H.264", VideoCodec::H264, true, QSV),
    kind("msdkh264enc", "Intel Quick Sync H.264", VideoCodec::H264, true, MSDK),
    kind("v4l2h264enc", "V4L2 H.264", VideoCodec::H264, true, V4L2),
    kind("x264enc", "Software H.264", VideoCodec::H264, false, X264),
    kind("openh264enc", "Software H.264", VideoCodec::H264, false, OPENH264),
];

/// A graphics card that can be picked to encode, as Windows lists them.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(super) struct Gpu {
    name: String,
    vendor_id: u32,
    /// Its render node, as in /dev/dri/renderD129.
    #[serde(skip)]
    node: String,
    /// NVIDIA's own count of its cards, in slot order.
    #[serde(skip)]
    nvidia_index: Option<usize>,
}

const NVIDIA_VENDOR: u32 = 0x10de;

pub(super) fn list_gpus() -> Vec<Gpu> {
    let ids = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let mut cards: Vec<(u32, String, u32, u32, String)> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let node = entry.file_name().to_str()?.to_owned();
            let number = node.strip_prefix("renderD")?.parse().ok()?;
            let device = entry.path().join("device");
            let hex = |name: &str| {
                let text = std::fs::read_to_string(device.join(name)).ok()?;
                u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
            };
            let slot = std::fs::read_to_string(device.join("uevent"))
                .ok()?
                .lines()
                .find_map(|line| line.strip_prefix("PCI_SLOT_NAME=").map(str::to_owned))
                .unwrap_or_default();
            Some((number, node, hex("vendor")?, hex("device")?, slot))
        })
        .collect();
    cards.sort();
    gpus_from(&cards, &ids)
}

fn gpus_from(cards: &[(u32, String, u32, u32, String)], ids: &str) -> Vec<Gpu> {
    let mut nvidia_slots: Vec<&str> =
        cards.iter().filter(|card| card.2 == NVIDIA_VENDOR).map(|card| card.4.as_str()).collect();
    nvidia_slots.sort_unstable();
    let mut gpus: Vec<Gpu> = cards
        .iter()
        .map(|(_, node, vendor, device, slot)| Gpu {
            name: gpu_name(ids, *vendor, *device),
            vendor_id: *vendor,
            node: node.clone(),
            nvidia_index: (*vendor == NVIDIA_VENDOR)
                .then(|| nvidia_slots.iter().position(|s| s == slot))
                .flatten(),
        })
        .collect();
    // Two of the same card are told apart, since the setting keeps the name.
    let repeated: Vec<bool> =
        gpus.iter().map(|gpu| gpus.iter().filter(|other| other.name == gpu.name).count() > 1).collect();
    for ((gpu, card), repeated) in gpus.iter_mut().zip(cards).zip(repeated) {
        if repeated {
            gpu.name = format!("{} ({})", gpu.name, card.4);
        }
    }
    gpus
}

/// "NVIDIA GeForce RTX 4090", from the system's PCI name list.
fn gpu_name(ids: &str, vendor: u32, device: u32) -> String {
    let maker = match vendor {
        NVIDIA_VENDOR => "NVIDIA",
        0x1002 => "AMD",
        0x8086 => "Intel",
        _ => "",
    };
    let vendor_line = format!("{vendor:04x}  ");
    let device_line = format!("\t{device:04x}  ");
    let mut lines = ids.lines().skip_while(|line| !line.starts_with(&vendor_line));
    let listed_maker = lines.next().map(|line| line[vendor_line.len()..].trim().to_owned());
    let model = lines
        .take_while(|line| line.starts_with('\t') || line.starts_with('#') || line.is_empty())
        .find_map(|line| line.strip_prefix(&device_line))
        .map(|model| match (model.find('['), model.rfind(']')) {
            (Some(open), Some(close)) if open < close => model[open + 1..close].to_owned(),
            _ => model.trim().to_owned(),
        });
    let maker = if maker.is_empty() { listed_maker.unwrap_or_else(|| format!("{vendor:04x}")) } else { maker.into() };
    match model {
        Some(model) => format!("{maker} {model}"),
        None => format!("{maker} graphics {device:04x}"),
    }
}

/// The GStreamer element of `kind` on `gpu`, if it can run there.
fn element_on(kind: &EncoderKind, gpu: Option<&Gpu>) -> Option<String> {
    let Some(gpu) = gpu else {
        return Some(kind.element.to_owned());
    };
    let nvidia = kind.element.starts_with("nv");
    if !kind.hardware {
        return Some(kind.element.to_owned());
    }
    if nvidia != (gpu.vendor_id == NVIDIA_VENDOR) {
        return None;
    }
    if nvidia {
        // nvcodec names its elements nvh265enc for the first card, nvh265device1enc for the next.
        return match gpu.nvidia_index? {
            0 => Some(kind.element.to_owned()),
            index => Some(kind.element.replacen("enc", &format!("device{index}enc"), 1)),
        };
    }
    // The va plugin adds the render node to the names of every card but the first.
    if let Some(rest) = kind.element.strip_prefix("va").filter(|_| !kind.element.starts_with("vaapi")) {
        let named = format!("va{}{rest}", gpu.node.to_lowercase());
        if gst::ElementFactory::find(&named).is_some() {
            return Some(named);
        }
    }
    let first = list_gpus().into_iter().find(|card| card.vendor_id != NVIDIA_VENDOR);
    first.is_some_and(|first| first.node == gpu.node).then(|| kind.element.to_owned())
}

/// What to ask of an encoder set up for `fps` when it only gets `pace` pictures a second.
fn bitrate_at(bps: u32, fps: u16, pace: u16) -> u32 {
    (u64::from(bps) * u64::from(fps.max(1)) / u64::from(pace.clamp(1, fps.max(1)))).min(u64::from(u32::MAX)) as u32
}

#[cfg(test)]
#[test]
fn fewer_pictures_get_more_bits_each() {
    assert_eq!(bitrate_at(3_000_000, 60, 30), 6_000_000);
    assert_eq!(bitrate_at(3_000_000, 60, 60), 3_000_000);
    assert_eq!(bitrate_at(3_000_000, 30, 60), 3_000_000);
}

/// The property and value that set an encoder's bitrate.
fn bitrate_setting(element: &str, bps: u32) -> (&'static str, String) {
    if element.starts_with("v4l2") {
        // V4L2 encoders have no bitrate property, only driver controls: a constant bitrate
        // (mode 1), with key frames only when asked for.
        let gop = if element.contains("h264") { ",h264_i_frame_period=1024" } else { "" };
        return ("extra-controls", format!("controls,video_bitrate={},video_bitrate_mode=1{gop}", bps.max(1)));
    }
    // openh264enc counts bits per second, all others kilobits.
    let value = if element == "openh264enc" { bps } else { bps / 1000 };
    ("bitrate", value.max(1).to_string())
}

struct AccessUnit {
    timestamp_us: u64,
    keyframe: bool,
    payload: Vec<u8>,
}

struct Encoder {
    pipeline: gst::Pipeline,
    source: AppSrc,
    sink: AppSink,
    element: gst::Element,
    kind: &'static EncoderKind,
    /// The element really used: the GPU picker can pick another card's.
    element_name: String,
    gpu: String,
    input: gst::Caps,
    size: (u32, u32),
    ceiling: (u32, u32),
    fps: u16,
    mode: EncoderModePreference,
}

impl Encoder {
    /// First encoder that really produces a key frame from `sample`, in the viewer's codec order.
    #[allow(clippy::too_many_arguments)]
    fn start(
        sample: &gst::Sample,
        ceiling: (u32, u32),
        codecs: &[VideoCodec],
        mode: EncoderModePreference,
        gpu: &str,
        fps: u16,
        bitrate: u32,
        software: bool,
    ) -> Result<Self, String> {
        let mut reasons = Vec::new();
        let picked = (!gpu.is_empty()).then(|| list_gpus().into_iter().find(|card| card.name == gpu)).flatten();
        if !gpu.is_empty() && picked.is_none() {
            tracing::info!(gpu, "picked graphics card not found, using the best available");
        }
        // Software stays the last resort when hardware is preferred.
        let hardware = codecs
            .iter()
            .flat_map(|&codec| ENCODERS.iter().filter(move |k| k.codec == codec && k.hardware))
            .filter(|_| mode == EncoderModePreference::Hardware);
        let software = ENCODERS.iter().filter(|k| software && !k.hardware && codecs.contains(&k.codec));
        for kind in hardware.chain(software) {
            let Some(element) = element_on(kind, picked.as_ref()) else {
                continue;
            };
            if gst::ElementFactory::find(&element).is_none() {
                continue;
            }
            match Self::try_kind(kind, &element, gpu, sample, ceiling, mode, fps, bitrate) {
                Ok(encoder) => return Ok(encoder),
                Err(error) => {
                    tracing::info!(encoder = kind.element, %error, "encoder not usable");
                    reasons.push(format!("{}: {error}", kind.element));
                }
            }
        }
        let reason = if reasons.is_empty() {
            "no H.264 or HEVC encoder is installed".to_string()
        } else {
            reasons.join("; ")
        };
        let driver = va_help().map(|help| format!(" {help}")).unwrap_or_default();
        Err(format!("This PC cannot encode video ({reason}). {}{driver}", install_help()))
    }

    #[allow(clippy::too_many_arguments)]
    fn try_kind(
        kind: &'static EncoderKind,
        element_name: &str,
        gpu: &str,
        sample: &gst::Sample,
        ceiling: (u32, u32),
        mode: EncoderModePreference,
        fps: u16,
        bitrate: u32,
    ) -> Result<Self, String> {
        let input = sample.caps_owned().ok_or("picture without a format")?;
        let info = gstreamer_video::VideoInfo::from_caps(&input).map_err(|e| e.to_string())?;
        let size = crate::capture::fit_resolution(info.width(), info.height(), ceiling.0, ceiling.1);
        let (media, parser) = match kind.codec {
            VideoCodec::Hevc => ("video/x-h265", "h265parse"),
            _ => ("video/x-h264", "h264parse"),
        };
        // Ordinary (limited) BT.709 is what decoders assume when nothing tells them otherwise.
        let pipeline = launch(&format!(
            "appsrc name=in is-live=true format=time \
             ! videoscale add-borders=false ! videoconvert n-threads=4 \
             ! video/x-raw,format={},width={},height={},pixel-aspect-ratio=1/1,colorimetry=bt709 \
             ! {} name=enc ! {parser} config-interval=-1 \
             ! {media},stream-format=byte-stream,alignment=au ! appsink name=out sync=false",
            if kind.element == "openh264enc" { "I420" } else { "NV12" },
            size.0,
            size.1,
            element_name,
        ))?;
        let source = pipeline
            .by_name("in")
            .and_then(|e| e.downcast::<AppSrc>().ok())
            .ok_or("no input")?;
        let sink = pipeline
            .by_name("out")
            .and_then(|e| e.downcast::<AppSink>().ok())
            .ok_or("no output")?;
        let element = pipeline.by_name("enc").ok_or("no encoder")?;
        for (name, value) in kind.options {
            set(&element, name, value);
        }
        // A portal stream has no frame rate of its own, and rate control needs one.
        let mut caps = input.clone();
        caps.make_mut().set("framerate", gst::Fraction::new(i32::from(fps), 1));
        source.set_caps(Some(&caps));
        let encoder = Self {
            pipeline,
            source,
            sink,
            element,
            kind,
            element_name: element_name.to_owned(),
            gpu: gpu.to_owned(),
            input,
            size,
            ceiling,
            fps,
            mode,
        };
        encoder.set_bitrate(bitrate);
        play(&encoder.pipeline)?;
        if let Ok(mut shown) = crate::stream_preview::STREAM_SIZE.lock() {
            *shown = size;
        }
        encoder.push(sample, 0)?;
        let first = encoder
            .sink
            .try_pull_sample(gst::ClockTime::from_seconds(3))
            .and_then(|sample| encoder.unit(&sample));
        match first {
            Some(unit) if unit.keyframe => Ok(encoder),
            Some(_) => Err("the first picture is not a key frame".into()),
            None => {
                Err(bus_error(&encoder.pipeline).unwrap_or_else(|| "no picture came out".into()))
            }
        }
    }

    fn set_bitrate(&self, bps: u32) {
        let (name, value) = bitrate_setting(self.kind.element, bps);
        set(&self.element, name, &value);
    }

    fn force_keyframe(&self) {
        self.sink
            .send_event(UpstreamForceKeyUnitEvent::builder().all_headers(true).build());
    }

    fn push(&self, sample: &gst::Sample, timestamp_us: u64) -> Result<(), String> {
        // A shallow copy: the pixels are shared, only the time is new.
        let mut buffer = sample.buffer_owned().ok_or("picture without pixels")?;
        {
            let buffer = buffer.make_mut();
            buffer.set_pts(gst::ClockTime::from_useconds(timestamp_us));
            buffer.set_dts(gst::ClockTime::NONE);
            buffer.set_duration(gst::ClockTime::from_nseconds(
                1_000_000_000 / u64::from(self.fps.max(1)),
            ));
        }
        self.source
            .push_buffer(buffer)
            .map(|_| ())
            .map_err(|error| bus_error(&self.pipeline).unwrap_or_else(|| error.to_string()))
    }

    fn unit(&self, sample: &gst::Sample) -> Option<AccessUnit> {
        let buffer = sample.buffer()?;
        let payload = buffer.map_readable().ok()?.as_slice().to_vec();
        Some(AccessUnit {
            timestamp_us: buffer.pts().map_or(0, |pts| pts.useconds()),
            keyframe: is_keyframe(self.kind.codec, &payload),
            payload,
        })
    }

    /// Encodes one picture and returns everything finished by then, normally just that one.
    fn encode(&self, sample: &gst::Sample, timestamp_us: u64) -> Result<Vec<AccessUnit>, String> {
        self.push(sample, timestamp_us)?;
        let mut units = Vec::new();
        let mut wait = gst::ClockTime::from_mseconds(100);
        while let Some(sample) = self.sink.try_pull_sample(wait) {
            units.extend(self.unit(&sample));
            wait = gst::ClockTime::ZERO;
        }
        match bus_error(&self.pipeline) {
            Some(error) if units.is_empty() => Err(error),
            _ => Ok(units),
        }
    }

    fn label(&self) -> String {
        format!("{} ({})", self.kind.label, self.element_name)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Notes an encoder failure; true at the third within half a minute.
fn failing_again(failures: &mut Vec<Instant>, now: Instant) -> bool {
    failures.retain(|at| now.duration_since(*at) < Duration::from_secs(30));
    failures.push(now);
    failures.len() >= 3
}

/// Codecs a Linux host can send to this viewer, the preferred one first.
fn codec_order(viewer: &[VideoCodec], preferred: &str) -> Vec<VideoCodec> {
    let mut codecs: Vec<_> = viewer
        .iter()
        .copied()
        .filter(|codec| matches!(codec, VideoCodec::Hevc | VideoCodec::H264))
        .collect();
    if codecs.is_empty() {
        codecs.push(VideoCodec::H264);
    }
    codecs.sort_by_key(|codec| (*codec == VideoCodec::H264) != (preferred == "h264"));
    codecs
}

pub(super) async fn spawn(
    app: AppHandle,
    params: StartSessionParams,
    video_tx: crate::network::VideoSender,
    controls: HostRuntimeControls,
    stop_flag: Arc<AtomicBool>,
) -> Result<std::thread::JoinHandle<()>, String> {
    gst::init().map_err(|e| format!("GStreamer could not start: {e}. {}", install_help()))?;
    if let Err(error) = crate::input::host_linux::prepare() {
        emit_packet_log(&app, "INPUT", "WARN", error);
    }
    let pointer = controls.hardware_cursor.load(Ordering::Relaxed);
    let mut screen = Screen::open(&app, params.capture_display.as_deref(), pointer, params.unattended).await.inspect_err(|error| {
        tracing::error!("hosting could not start: {error}");
    })?;
    if let Ok(mut bounds) = controls.desktop_bounds.lock() {
        *bounds = Some(screen.area);
    }
    let (ready, started) = tokio::sync::oneshot::channel();
    let log = app.clone();
    let thread = std::thread::Builder::new()
        .name("vmax-host-encoder".into())
        .spawn(move || {
            let mut ready = Some(ready);
            let result = run(&app, &params, &video_tx, &controls, &stop_flag, &mut screen, &mut ready);
            drop(screen);
            let Err(error) = result else { return };
            if let Some(ready) = ready {
                let _ = ready.send(Err(error));
            } else if !stop_flag.load(Ordering::Relaxed) {
                // For example "Stop sharing" in the system's own menu: the picture will not return.
                let message = format!("Screen sharing stopped: {error}");
                emit_packet_log(&app, "CAPTURE", "ERR", message);
                tauri::async_runtime::spawn(async move {
                    let _ = stop_session(app.clone(), app.state()).await;
                });
            }
        })
        .map_err(|e| format!("failed to spawn host capture thread: {e}"))?;
    match started.await {
        Ok(Ok(label)) => {
            emit_packet_log(&log, "CAPTURE", "INIT", format!("Initialized {label}"));
            // A graphics chip is present but its encoder is not reachable through GStreamer.
            if label.starts_with("Software") && std::path::Path::new("/dev/dri/renderD128").exists() {
                let help = va_help().map_or_else(|| hardware_help().to_string(), str::to_string);
                tracing::warn!("{help}");
                emit_packet_log(&log, "CAPTURE", "WARN", help);
            }
            Ok(thread)
        }
        other => {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
            let error = match other {
                Ok(Err(error)) => error,
                _ => "Screen hosting stopped before it started".into(),
            };
            // The terminal shows why too, so `vmax 2>&1 | tee log.txt` captures it.
            tracing::error!("hosting could not start: {error}");
            Err(error)
        }
    }
}

/// Captures an X11 screen again, or another one, and waits for its first picture.
fn reopen(app: &AppHandle, wanted: Option<&str>, fps: u16, pointer: bool) -> Result<(Capture, Screen, gst::Sample), String> {
    let screen = tauri::async_runtime::block_on(Screen::open(app, wanted, pointer, false))?;
    let capture = Capture::start(&screen.source, fps, pointer)?;
    let picture = capture
        .wait(Instant::now() + Duration::from_secs(2))
        .ok_or_else(|| capture.error().unwrap_or_else(|| "the screen sent no picture".into()))?;
    Ok((capture, screen, picture))
}

type Ready = Option<tokio::sync::oneshot::Sender<Result<String, String>>>;

fn run(
    app: &AppHandle,
    params: &StartSessionParams,
    video_tx: &crate::network::VideoSender,
    controls: &HostRuntimeControls,
    stop_flag: &AtomicBool,
    screen: &mut Screen,
    ready: &mut Ready,
) -> Result<(), String> {
    let size = || {
        (
            controls.desired_max_w.load(Ordering::Relaxed),
            controls.desired_max_h.load(Ordering::Relaxed),
        )
    };
    // A graphics card that starts and then fails again and again is left alone until hosting restarts.
    let broken_hardware = std::cell::Cell::new(false);
    let mode = || match broken_hardware.get() {
        true => EncoderModePreference::Software,
        false => encoder_mode_from_u8(controls.desired_encoder_mode.load(Ordering::Relaxed)),
    };
    let gpu = || controls.desired_encoder_gpu.lock().map(|gpu| gpu.clone()).unwrap_or_default();
    // More pictures than the viewer's screen can show are dropped there unevenly.
    let stream_fps = || {
        let (w, h) = size();
        let fps = controls.desired_fps.load(Ordering::Relaxed).clamp(30, 144);
        let display = controls.client_display.lock().ok().and_then(|display| *display);
        display.map_or(fps, |display| display.constrain(w, h, fps).2)
    };

    let mut codecs = codec_order(&[VideoCodec::Hevc, VideoCodec::H264], &params.codec);
    let mut fps = stream_fps();
    let mut capture_fps = fps;
    let mut pointer = controls.hardware_cursor.load(Ordering::Relaxed);
    let mut capture = Capture::start(&screen.source, capture_fps, pointer)?;
    let Some(mut picture) = capture.wait(Instant::now() + Duration::from_secs(5)) else {
        return Err(
            capture.error().unwrap_or_else(|| "the screen sent no picture".into())
        );
    };
    let mut bitrate = controls.target_bitrate_bps.load(Ordering::Relaxed);
    let mut encoder = Encoder::start(&picture, size(), &codecs, mode(), &gpu(), fps, bitrate, true)?;
    if let Some(ready) = ready.take() {
        let _ = ready.send(Ok(encoder.label()));
    }

    let started = Instant::now();
    let mut frame_id = 1u32;
    let mut pacing = crate::pacing::FrameCadence::new(started, fps);
    let mut cadence = CaptureCadence::default();
    let mut resolution = CaptureResolution::default();
    let mut fps_limit = EncodeFpsLimit::default();
    let mut link_fps_limit = LinkFpsLimit::default();
    let mut size_guard = EncodeSizeGuard::new(started);
    let mut encoder_lost = false;
    let mut hardware_retry = HardwareRetry::default();
    let mut hardware_try: Option<std::thread::JoinHandle<Result<Encoder, String>>> = None;
    // Pictures left out because the network was full, since the interface was last told.
    let mut skipped = 0u32;
    let mut sent_bits = crate::telemetry::BitrateCounter::new(Duration::from_secs(1));
    let mut encode_ms = 0.0f32;
    let mut next_due = started;
    let mut last_sent: Option<Instant> = None;
    let mut last_idr: Option<(Instant, Duration)> = None;
    let mut fresh = true;
    let mut encode_errors = 0;
    let mut failures: Vec<Instant> = Vec::new();
    let mut cpu = None;
    let (mut second, mut tick) = (started, started);
    let (mut encoded, mut shown) = (0u32, 0u32);
    let x11 = matches!(screen.source, Source::X11 { .. });
    controls.publish_screens(if x11 { host_displays(app) } else { Some(Vec::new()) }, Some(None));
    let mut screens_listed = started;
    let mut shown_screen = params.capture_display.clone();
    let mut awake: Option<Awake> = None;

    while !stop_flag.load(Ordering::Relaxed) {
        let lost = capture.error();
        if let Some(error) = &lost
            && !x11
        {
            // On Wayland this is the user's "Stop sharing", or the desktop itself ending.
            return Err(error.clone());
        }
        if lost.is_some() || x11 && screens_listed.elapsed() >= Duration::from_secs(5) && screen.moved(app) {
            // The resolution changed, or a monitor came or went: X11 wants a new capture.
            let until = Instant::now() + Duration::from_secs(15);
            loop {
                let opened = reopen(app, shown_screen.as_deref(), capture_fps, pointer);
                match opened {
                    Ok((next_capture, next, first)) => {
                        capture = next_capture;
                        *screen = next;
                        picture = first;
                        break;
                    }
                    Err(error) if stop_flag.load(Ordering::Relaxed) || Instant::now() > until => return Err(error),
                    Err(_) => std::thread::sleep(Duration::from_millis(250)),
                }
            }
            if let Ok(mut bounds) = controls.desktop_bounds.lock() {
                *bounds = Some(screen.area);
            }
            fresh = true;
            last_idr = None;
            controls.force_idr.store(true, Ordering::Release);
            emit_packet_log(app, "CAPTURE", "SCREEN", "The screen changed; capturing it again".into());
        }
        let live = controls.connected.load(Ordering::Relaxed);
        if live != awake.is_some() {
            awake = live.then(Awake::start);
        }
        if let Some(choice) = controls.take_display_switch()
            && x11
        {
            // Automatic is the screen hosting started with.
            let wanted = choice.clone().or_else(|| params.capture_display.clone());
            match reopen(app, wanted.as_deref(), capture_fps, pointer) {
                Ok((next_capture, next, first)) => {
                    capture = next_capture;
                    *screen = next;
                    picture = first;
                    shown_screen = wanted.clone();
                    if let Ok(mut bounds) = controls.desktop_bounds.lock() {
                        *bounds = Some(screen.area);
                    }
                    fresh = true;
                    last_idr = None;
                    controls.force_idr.store(true, Ordering::Release);
                    controls.publish_screens(None, Some(choice));
                    let name = wanted.as_deref().unwrap_or("the main screen").to_owned();
                    emit_packet_log(app, "CAPTURE", "SCREEN", format!("Showing {name}"));
                }
                Err(error) => {
                    emit_packet_log(app, "CAPTURE", "WARN", format!("That screen could not be shown: {error}"));
                }
            }
        }
        if x11 && screens_listed.elapsed() >= Duration::from_secs(5) {
            screens_listed = Instant::now();
            controls.publish_screens(host_displays(app), None);
        }
        if second.elapsed() >= Duration::from_secs(1) {
            let seconds = second.elapsed().as_secs_f64();
            let cap_fps = (f64::from(capture.take_count()) / seconds).round() as u32;
            let enc_fps = (f64::from(std::mem::take(&mut encoded)) / seconds).round() as u32;
            second = Instant::now();
            tracing::info!(
                cap_fps,
                enc_fps,
                encode_ms,
                bitrate,
                late_total = pacing.late_slots(),
                "HOST"
            );
            if live {
                let (app, micros) = (app.clone(), (encode_ms * 1000.0) as u32);
                tauri::async_runtime::spawn(async move {
                    if let Some(tx) = app.state::<AppState>().active_tx.lock().await.as_ref() {
                        let _ = tx.control_tx.try_send(ControlMessage::EncoderLatency {
                            micros,
                            capture_fps: Some(cap_fps),
                        });
                    }
                });
            }
        }
        if tick.elapsed() >= STATS_EVERY {
            let skipped_fps = (std::mem::take(&mut skipped) as f32 / tick.elapsed().as_secs_f32()).round() as u32;
            let fps_now =
                (std::mem::take(&mut shown) as f32 / tick.elapsed().as_secs_f32()).round() as u32;
            tick = Instant::now();
            let label = encoder.label();
            let decode_ms = latest_decode_latency_ms();
            let _ = app.emit(
                "vmax://hardware-telemetry",
                HardwareTelemetryPayload {
                    cpu_load_pct: sample_cpu_load_pct(&mut cpu),
                    skipped_fps,
                    encode_latency_ms: round_2dp(encode_ms),
                    decode_latency_ms: round_2dp(decode_ms),
                    fps: fps_now,
                    pipeline_label: label.clone(),
                    ..Default::default()
                },
            );
            if live {
                sent_bits.add(0, Instant::now());
                let network_ms = crate::capture::latest_network_latency_ms();
                let _ = app.emit(
                    "vmax://parsec-telemetry",
                    ParsecTelemetryPayload {
                        capture_ms: 0.0,
                        smoothing_ms: 0.0,
                        render_ms: 0.0,
                        decode_ms: round_2dp(decode_ms),
                        encode_ms: round_2dp(encode_ms),
                        network_ms: round_2dp(network_ms),
                        bitrate_mbps: round_2dp(sent_bits.mbps()),
                        pipeline_label: label,
                    },
                );
            }
        }
        if !live {
            // A new viewer never saw the last key frame, so its request must not be merged.
            last_idr = None;
            std::thread::sleep(Duration::from_millis(50));
            if let Some(sample) = capture.wait(Instant::now()) {
                picture = sample;
                fresh = true;
            }
            pacing.resync(Instant::now());
            continue;
        }

        let now = Instant::now();
        fps = stream_fps();
        let target_bps = controls.target_bitrate_bps.load(Ordering::Relaxed);
        let constant = crate::capture::is_constant_fps();
        let pace_fps =
            if constant { link_fps_limit.fps(now, target_bps, controls.bitrate_limit_bps.load(Ordering::Relaxed), size(), fps) } else { cadence.fps(now, target_bps, fps, params.frame_pacing) };
        let pace_fps = fps_limit.fps(now, encode_ms, pace_fps);
        let (max_w, max_h) = size();
        let locked = crate::capture::is_lock_resolution();
        let ceiling = if locked {
            (max_w, max_h)
        } else {
            resolution.ceiling(now, target_bps, pace_fps, max_w, max_h, params.frame_pacing)
        };
        // A CPU too slow for this size (software encoding on a low-end PC) gets fewer pixels,
        // as on Windows; the frame rate alone stops at 30.
        let budget_ms = 1000.0 / f32::from(pace_fps.max(1));
        if let Some((previous, scale)) = size_guard.update(now, encode_ms, budget_ms, locked) {
            let message = format!(
                "Encoder budget guard {:.0}% -> {:.0}% pixels ({encode_ms:.1} ms encode / {budget_ms:.1} ms frame)",
                previous * 100.0,
                scale * 100.0
            );
            emit_packet_log(app, "VIDEO", "PACING", message);
        }
        let ceiling = size_guard.ceiling(picture_size(&picture).unwrap_or(ceiling), ceiling);
        let mut codecs_changed = false;
        if let Ok(mut pending) = controls.pending_codecs.lock()
            && let Some(viewer) = pending.take()
        {
            let next = codec_order(&viewer, &params.codec);
            codecs_changed = next != codecs;
            codecs = next;
        }
        let wanted = controls.hardware_cursor.load(Ordering::Relaxed);
        if wanted != pointer {
            pointer = wanted;
            capture.set_pointer(pointer);
        }
        // X11 is polled at a fixed rate.
        if matches!(screen.source, Source::X11 { .. }) && fps != capture_fps {
            // Where this fails the screen just changed, which the next round notices.
            if let Ok(next) = Capture::start(&screen.source, fps, pointer) {
                capture = next;
            }
            capture_fps = fps;
        }
        if picture.caps().is_none_or(|caps| caps != encoder.input.as_ref())
            || ceiling != encoder.ceiling
            || fps != encoder.fps
            || mode() != encoder.mode
            || gpu() != encoder.gpu
            || codecs_changed
            || encode_errors >= 3
        {
            if encode_errors >= 3 && !encoder_lost && encoder.kind.hardware && failing_again(&mut failures, now) {
                broken_hardware.set(true);
                emit_packet_log(app, "VIDEO", "WARN", format!("{} keeps failing; encoding in software", encoder.label()));
            }
            // A try in the background was for the old settings.
            hardware_try = None;
            // Graphics cards allow few encoders at once, so the old one goes first.
            let _ = encoder.pipeline.set_state(gst::State::Null);
            match Encoder::start(&picture, ceiling, &codecs, mode(), &gpu(), fps, target_bps, true) {
                Ok(started) => encoder = started,
                Err(error) => {
                    // The graphics card can be busy or waking up; viewers stay connected meanwhile.
                    if !encoder_lost {
                        emit_packet_log(app, "VIDEO", "WARN", format!("Encoder restart failed, retrying: {error}"));
                    }
                    encoder_lost = true;
                    encode_errors = 3;
                    std::thread::sleep(Duration::from_millis(500));
                    if let Some(sample) = capture.wait(Instant::now()) {
                        picture = sample;
                        fresh = true;
                    }
                    continue;
                }
            }
            encoder_lost = false;
            encode_errors = 0;
            bitrate = 0;
            last_idr = None;
            controls.force_idr.store(true, Ordering::Release);
            let (w, h) = encoder.size;
            let message = format!("{} ({w}x{h} @ {fps} FPS)", encoder.label());
            emit_packet_log(app, "VIDEO", "RECONF", message);
        }
        // The card may only have been busy, or waking up, when it turned the encoder down. Trying
        // one can take seconds here, so it runs beside the encoder in use.
        if hardware_retry.due(mode() == EncoderModePreference::Hardware && !encoder.kind.hardware, now) && hardware_try.is_none() {
            let (picture, codecs, mode, gpu) = (picture.clone(), codecs.clone(), mode(), gpu());
            hardware_try = std::thread::Builder::new()
                .name("vmax-encoder-try".into())
                .spawn(move || Encoder::start(&picture, ceiling, &codecs, mode, &gpu, fps, target_bps, false))
                .ok();
        }
        if hardware_try.as_ref().is_some_and(|started| started.is_finished())
            && let Some(Ok(Ok(started))) = hardware_try.take().map(std::thread::JoinHandle::join)
        {
            let _ = encoder.pipeline.set_state(gst::State::Null);
            encoder = started;
            encode_ms = 0.0;
            bitrate = 0;
            last_idr = None;
            controls.force_idr.store(true, Ordering::Release);
            emit_packet_log(app, "VIDEO", "ENC", format!("Back on the graphics card: {}", encoder.label()));
        }
        if hardware_try.is_none() && hardware_retry.just_fell_back() {
            emit_packet_log(app, "VIDEO", "FALLBACK", CPU_FALLBACK.into());
        }
        // The encoder was told `fps`, and gives each picture that share of a second's bits.
        let encoder_bps = bitrate_at(target_bps, fps, pace_fps);
        if encoder_bps != bitrate {
            encoder.set_bitrate(encoder_bps);
            bitrate = encoder_bps;
        }

        pacing.set_fps(pace_fps);
        // When the network cannot take another picture, skip before encoding: that keeps the
        // encoder's reference chain intact.
        let saturated = controls.send_backlog.saturated();
        skipped += u32::from(saturated && fresh);
        // These encoders have no partial repair, so every recovery request becomes a key frame.
        let idr = (controls.force_idr.load(Ordering::Acquire)
            || controls.force_intra_refresh.load(Ordering::Acquire) > 0)
            && !last_idr.is_some_and(|(at, window)| at.elapsed() < window);
        // A still screen is repeated once a second, which also sharpens it.
        let repeat =
            constant || last_sent.is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
        if !saturated && (fresh || idr || repeat) {
            if idr {
                controls.force_idr.store(false, Ordering::Release);
                controls.force_intra_refresh.store(0, Ordering::Release);
                controls.invalidate_after_frame_id.store(u32::MAX, Ordering::Release);
                encoder.force_keyframe();
            }
            let begin = Instant::now();
            // One millisecond past the trial picture, so time always moves forward.
            let timestamp_us = started.elapsed().as_micros() as u64 + 1000;
            let result = encoder.encode(&picture, timestamp_us);
            let took = begin.elapsed();
            pacing.note_encode(took);
            let units = result.unwrap_or_else(|error| {
                emit_packet_log(app, "VIDEO", "WARN", format!("Encode drop: {error}"));
                Vec::new()
            });
            if units.is_empty() {
                encode_errors += 1;
            } else {
                encode_errors = 0;
                let took_ms = took.as_secs_f32() * 1000.0;
                encode_ms =
                    if encode_ms == 0.0 { took_ms } else { encode_ms * 0.85 + took_ms * 0.15 };
            }
            for unit in units {
                let mut meta = crate::telemetry::FrameTelemetry::full_range_hardware(
                    crate::nvenc::CodecId::for_codec(encoder.kind.codec).wire_id(),
                    encoder.size.0 as u16,
                    encoder.size.1 as u16,
                );
                meta.chroma_and_range &= !crate::telemetry::FLAG_FULL_RANGE;
                if !encoder.kind.hardware {
                    meta.chroma_and_range &= !crate::telemetry::FLAG_HARDWARE;
                }
                meta.host_encode_us = took.as_micros() as u32;
                meta.capture_to_send_us = meta.host_encode_us;
                sent_bits.add(unit.payload.len(), Instant::now());
                if unit.keyframe {
                    let rtt_ms = crate::capture::latest_network_latency_ms() * 2.0;
                    let window = idr_arrival_window(rtt_ms, unit.payload.len(), target_bps);
                    last_idr = Some((Instant::now(), window));
                }
                encoded += 1;
                shown += 1;
                let frame = OutboundVideoFrame {
                    meta,
                    frame_id,
                    timestamp_us: unit.timestamp_us,
                    captured_at: Instant::now(),
                    fps: pace_fps,
                    codec: encoder.kind.codec,
                    is_keyframe: unit.keyframe,
                    payload: Bytes::from(unit.payload),
                };
                frame_id = frame_id.wrapping_add(1);
                if video_tx.publish(frame).is_err() {
                    controls.force_intra_refresh.store(5, Ordering::Release);
                }
            }
            fresh = false;
            last_sent = Some(begin);
            next_due = next_frame_due(next_due, begin, pacing.interval());
        }

        // Encode when the desktop draws, at most at the stream's rate; see the Windows loop.
        let interval = pacing.interval();
        crate::transport::spin_sleep_until(
            next_due.checked_sub(interval / 8).unwrap_or(next_due),
        );
        let grid = (pacing.next_deadline() + interval / 8)
            .min(Instant::now() + Duration::from_millis(32));
        if let Some(sample) = capture.wait(grid) {
            picture = sample;
            fresh = true;
            pacing.resync(Instant::now());
        } else {
            pacing.wait_next_frame();
        }
    }
    Ok(())
}

/// Width and height of a screen picture.
fn picture_size(sample: &gst::Sample) -> Option<(u32, u32)> {
    let info = gstreamer_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    Some((info.width(), info.height()))
}

/// Decodes a stream the way a Linux viewer does: GStreamer picks whatever decoder is installed.
fn decoded_pictures(codec: VideoCodec, units: &[Vec<u8>]) -> Result<usize, String> {
    let (media, parser) = match codec {
        VideoCodec::Hevc => ("video/x-h265", "h265parse"),
        _ => ("video/x-h264", "h264parse"),
    };
    let pipeline = launch(&format!(
        "appsrc name=in format=time caps=\"{media},stream-format=byte-stream,alignment=au\" \
         ! {parser} ! decodebin ! appsink name=out sync=false"
    ))?;
    let source = pipeline
        .by_name("in")
        .and_then(|e| e.downcast::<AppSrc>().ok())
        .ok_or("no decoder input")?;
    let sink = pipeline
        .by_name("out")
        .and_then(|e| e.downcast::<AppSink>().ok())
        .ok_or("no decoder output")?;
    play(&pipeline)?;
    for (index, unit) in units.iter().enumerate() {
        let mut buffer = gst::Buffer::from_slice(unit.clone());
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(gst::ClockTime::from_useconds(index as u64 * 16_667));
        }
        source.push_buffer(buffer).map_err(|e| e.to_string())?;
    }
    let _ = source.end_of_stream();
    let mut pictures = 0;
    while sink.try_pull_sample(gst::ClockTime::from_seconds(5)).is_some() {
        pictures += 1;
    }
    let _ = pipeline.set_state(gst::State::Null);
    Ok(pictures)
}

/// The sending half of `net::hybrid::benchmark`.
pub(crate) fn benchmark_film(codecs: &[VideoCodec], force: &AtomicBool, end: Instant, send: &dyn Fn(Encoded)) -> Result<Film, String> {
    gst::init().map_err(|error| error.to_string())?;
    // A Wayland desktop asks before it shares the screen, and nobody may be there to answer.
    let wayland = crate::input::type_linux::is_wayland();
    let capture = Capture::from_element(&if wayland {
        format!("videotestsrc is-live=true pattern=ball ! video/x-raw,format=BGRx,width={},height={},framerate={FPS}/1", SIZE.0, SIZE.1)
    } else {
        format!("ximagesrc use-damage=false ! video/x-raw,framerate={FPS}/1")
    })?
    .with_picture()?;
    let picture = || {
        capture.wait(Instant::now() + Duration::from_secs(2))
            .ok_or_else(|| capture.error().unwrap_or_else(|| "the screen gave no picture".into()))
    };
    let encoder = Encoder::start(&picture()?, SIZE, &codec_order(codecs, "auto"), EncoderModePreference::Hardware, "", FPS, RATE, true)?;
    let size = (encoder.size.0 as u16, encoder.size.1 as u16);
    let mut shots: Vec<Shot> = Vec::new();
    for id in 1.. {
        let sample = picture()?;
        // The desktop hands its pictures over by itself, so their own cost can't be seen here.
        let start = Instant::now();
        if start >= end {
            break;
        }
        if force.swap(false, Ordering::AcqRel) {
            encoder.force_keyframe();
        }
        let units = encoder.encode(&sample, u64::from(id) * 1_000)?;
        shots.push(Shot { id, start, captured: start, encoded: None });
        for unit in units {
            // The encoder's own first try is still in there, with a time no picture here has.
            let Some(shot) = shots.iter_mut().rev().find(|shot| u64::from(shot.id) * 1_000 == unit.timestamp_us) else { continue };
            shot.encoded = Some(Instant::now());
            send(Encoded { id: shot.id, codec: encoder.kind.codec, size, keyframe: unit.keyframe, payload: unit.payload.into() });
        }
    }
    let source = if wayland { "a test picture (this desktop asks before it shares the screen)" } else { "this screen" };
    Ok(Film { encoder: encoder.label(), source, shots })
}

/// The receiving half: whatever decoder GStreamer picks, as in a Linux viewer.
pub(crate) struct BenchmarkPlayer {
    pipeline: gst::Pipeline,
    source: AppSrc,
    sink: AppSink,
}

impl BenchmarkPlayer {
    pub(crate) fn new(codec: VideoCodec, _size: (u32, u32)) -> Result<Self, String> {
        gst::init().map_err(|error| error.to_string())?;
        let (media, parser) = match codec {
            VideoCodec::H264 => ("video/x-h264", "h264parse"),
            VideoCodec::Hevc => ("video/x-h265", "h265parse"),
            _ => return Err("Linux plays H.264 and H.265 only".into()),
        };
        // GStreamer finds out about a missing decoder only at the first picture.
        let caps = gst::Caps::builder(media).build();
        if gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER, gst::Rank::Marginal).iter().all(|factory| !factory.can_sink_any_caps(&caps)) {
            return Err(format!("no decoder for {media}"));
        }
        let pipeline = launch(&format!(
            "appsrc name=in is-live=true format=time caps=\"{media},stream-format=byte-stream,alignment=au\" \
             ! {parser} ! decodebin ! appsink name=out sync=false"
        ))?;
        let source = pipeline.by_name("in").and_then(|e| e.downcast::<AppSrc>().ok()).ok_or("no decoder input")?;
        let sink = pipeline.by_name("out").and_then(|e| e.downcast::<AppSink>().ok()).ok_or("no decoder output")?;
        play(&pipeline)?;
        Ok(Self { pipeline, source, sink })
    }

    /// The pictures that came out, by number. A decoder may hold some back.
    pub(crate) fn decode(&mut self, frame: &crate::protocol::ReassembledFrame) -> Result<Vec<u32>, String> {
        let mut buffer = gst::Buffer::from_slice(frame.payload.clone());
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(gst::ClockTime::from_mseconds(frame.frame_id.into()));
        }
        self.source.push_buffer(buffer).map_err(|error| bus_error(&self.pipeline).unwrap_or_else(|| error.to_string()))?;
        let (mut ids, mut wait) = (Vec::new(), gst::ClockTime::from_mseconds(15));
        while let Some(sample) = self.sink.try_pull_sample(wait) {
            ids.extend(sample.buffer().and_then(|buffer| buffer.pts()).map(|pts| pts.mseconds() as u32));
            wait = gst::ClockTime::ZERO;
        }
        match bus_error(&self.pipeline) {
            Some(error) => Err(error),
            None => Ok(ids),
        }
    }
}

impl Drop for BenchmarkPlayer {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Graphics cards, encoders and the desktop, for the report a user can copy.
pub(crate) fn report_lines(capture: &str) -> Vec<(&'static str, String)> {
    let gpus = list_gpus();
    let encoders = match gst::init() {
        Ok(()) => {
            let mut found: Vec<&str> = ENCODERS
                .iter()
                .filter(|kind| kind.hardware && gst::ElementFactory::find(kind.element).is_some())
                .map(|kind| kind.element)
                .collect();
            found.dedup();
            found.join(", ")
        }
        Err(error) => format!("GStreamer could not start: {error}"),
    };
    let mut lines = vec![
        ("gpu", gpus.iter().map(|gpu| format!("{} (/dev/dri/{})", gpu.name, gpu.node)).collect::<Vec<_>>().join(", ")),
        ("encoders", encoders),
    ];
    lines.extend(super::linux_setup::report_lines(capture));
    lines
}

/// `vmax --self-test`: captures the X11 screen, encodes and decodes it, with no window.
/// CI runs it from the AppImage on other distros to prove the bundled GStreamer works there.
pub(crate) fn self_test() -> Result<String, String> {
    gst::init().map_err(|e| format!("GStreamer could not start: {e}"))?;
    let mut report = format!(
        "{}{}\n",
        gst::version_string(),
        if in_appimage() { " (bundled in the AppImage)" } else { "" }
    );
    let elements = ["ximagesrc", "pipewiresrc", "pulsesrc", "avdec_h264", "vah264dec", "gtkglsink", "gtksink"];
    report += &format!(
        "Desklasso's own PipeWire screen reader: {}\n",
        super::pw_capture::available().map_or_else(|e| format!("no ({e})"), |_| "yes".into())
    );
    let mut encoders: Vec<_> = ENCODERS.iter().map(|kind| kind.element).collect();
    encoders.dedup();
    for element in elements.into_iter().chain(encoders) {
        let found = gst::ElementFactory::find(element).is_some();
        report += &format!("{element}: {}\n", if found { "yes" } else { "no" });
    }
    let vendors: Vec<u32> = list_gpus().iter().map(|gpu| gpu.vendor_id).collect();
    report += &super::linux_setup::report(&vendors);
    report.push('\n');
    let source = Source::X11 { x: 0, y: 0, width: 640, height: 480 };
    if crate::input::type_linux::is_wayland() {
        report += "The screen was not captured: this desktop asks you first. Start hosting once to try it.";
        return Ok(report);
    }
    let capture = Capture::start(&source, 30, true).map_err(|e| format!("{report}{e}"))?;
    let mut picture = || {
        capture
            .wait(Instant::now() + Duration::from_secs(5))
            .ok_or_else(|| "the screen gave no picture".to_string())
    };
    let first = picture().map_err(|e| format!("{report}{e}"))?;
    let codecs = [VideoCodec::Hevc, VideoCodec::H264];
    let encoder =
        Encoder::start(&first, (640, 480), &codecs, EncoderModePreference::Hardware, "", 30, 2_000_000, true)
            .map_err(|e| format!("{report}{e}"))?;
    // The key frame from the encoder's start stayed there; the live host asks for a new one too.
    encoder.force_keyframe();
    let mut units = Vec::new();
    for frame in 1..=30u64 {
        units.extend(encoder.encode(&picture()?, frame * 33_333)?.into_iter().map(|unit| unit.payload));
    }
    let decoded = decoded_pictures(encoder.kind.codec, &units)?;
    report += &format!(
        "Captured and encoded {} pictures with {}, decoded {decoded}",
        units.len(),
        encoder.label()
    );
    if decoded == 0 || decoded < units.len() {
        return Err(format!("{report}\nSome pictures did not decode"));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_encoder_that_fails_again_and_again_is_given_up() {
        let (start, mut failures) = (Instant::now(), Vec::new());
        let mut fails = |second| failing_again(&mut failures, start + Duration::from_secs(second));
        assert!(!fails(0) && !fails(20) && !fails(45), "now and then");
        assert!(!fails(100) && !fails(101) && fails(102));
    }

    #[test]
    fn graphics_cards_are_listed_by_name_like_windows() {
        let ids = "10de  NVIDIA Corporation\n\t2684  AD102 [GeForce RTX 4090]\n\t2704  AD103 [GeForce RTX 4080]\n\
                   1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t744c  Navi 31 [Radeon RX 7900 XT/7900 XTX]\n\
                   8086  Intel Corporation\n\ta780  Raptor Lake-S GT1 [UHD Graphics 770]\n";
        let cards = [
            (128, "renderD128".into(), 0x8086, 0xa780, "0000:00:02.0".into()),
            (129, "renderD129".into(), NVIDIA_VENDOR, 0x2684, "0000:02:00.0".into()),
            (130, "renderD130".into(), NVIDIA_VENDOR, 0x2684, "0000:01:00.0".into()),
            (131, "renderD131".into(), 0x1002, 0x9999, "0000:03:00.0".into()),
        ];
        let gpus = gpus_from(&cards, ids);
        let names: Vec<&str> = gpus.iter().map(|gpu| gpu.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Intel UHD Graphics 770",
                "NVIDIA GeForce RTX 4090 (0000:02:00.0)",
                "NVIDIA GeForce RTX 4090 (0000:01:00.0)",
                "AMD graphics 9999",
            ]
        );
        // NVIDIA counts its cards in slot order.
        assert_eq!(gpus[1].nvidia_index, Some(1));
        assert_eq!(gpus[2].nvidia_index, Some(0));
        assert_eq!(gpus[0].nvidia_index, None);

        let nvenc = ENCODERS.iter().find(|kind| kind.element == "nvh265enc").unwrap();
        let x264 = ENCODERS.iter().find(|kind| kind.element == "x264enc").unwrap();
        assert_eq!(element_on(nvenc, Some(&gpus[2])).as_deref(), Some("nvh265enc"));
        assert_eq!(element_on(nvenc, Some(&gpus[1])).as_deref(), Some("nvh265device1enc"));
        assert_eq!(element_on(nvenc, Some(&gpus[0])), None, "NVIDIA's encoder is not on an Intel card");
        assert_eq!(element_on(x264, Some(&gpus[0])).as_deref(), Some("x264enc"));
        assert_eq!(element_on(nvenc, None).as_deref(), Some("nvh265enc"));
    }

    /// Every kind of hardware encoder is tried before the CPU, for each codec: NVIDIA, VA-API
    /// (AMD and Intel), Intel Quick Sync, and the V4L2 encoders of ARM boards like the Raspberry Pi.
    #[test]
    fn every_hardware_encoder_comes_before_software() {
        for codec in [VideoCodec::Hevc, VideoCodec::H264] {
            let kinds: Vec<&EncoderKind> = ENCODERS.iter().filter(|kind| kind.codec == codec).collect();
            let first_software = kinds.iter().position(|kind| !kind.hardware).unwrap_or(kinds.len());
            assert!(kinds[first_software..].iter().all(|kind| !kind.hardware), "{codec:?}: hardware after software");
            let hardware: Vec<&str> = kinds[..first_software].iter().map(|kind| kind.element).collect();
            for family in ["nv", "va", "vaapi", "qsv", "msdk", "v4l2"] {
                assert!(hardware.iter().any(|element| element.starts_with(family)), "{codec:?}: no {family} encoder");
            }
        }
        let names: Vec<&str> = ENCODERS.iter().map(|kind| kind.element).collect();
        let at = |name| names.iter().position(|element| *element == name).unwrap();
        assert!(at("x264enc") < at("openh264enc"), "x264 is faster than openh264");
        assert!(at("v4l2h264enc") < at("x264enc"));
    }

    #[test]
    fn each_encoder_gets_its_bitrate_in_its_own_units() {
        assert_eq!(bitrate_setting("x264enc", 8_000_000), ("bitrate", "8000".to_string()));
        assert_eq!(bitrate_setting("qsvh264enc", 8_000_000), ("bitrate", "8000".to_string()));
        assert_eq!(bitrate_setting("openh264enc", 8_000_000), ("bitrate", "8000000".to_string()));
        assert_eq!(
            bitrate_setting("v4l2h264enc", 8_000_000),
            ("extra-controls", "controls,video_bitrate=8000000,video_bitrate_mode=1,h264_i_frame_period=1024".to_string())
        );
        assert_eq!(
            bitrate_setting("v4l2h265enc", 500),
            ("extra-controls", "controls,video_bitrate=500,video_bitrate_mode=1".to_string())
        );
        assert_eq!(bitrate_setting("nvh264enc", 0).1, "1", "never zero");
    }

    #[test]
    fn the_shared_monitor_is_placed_on_the_desktop() {
        let left = (0.0, 0.0, 1920.0, 1080.0);
        let right = (1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(desktop_area(left, &[left]), DesktopArea::default());
        assert_eq!(
            desktop_area(right, &[left, right]),
            DesktopArea { x: 0.5, y: 0.0, width: 0.5, height: 1.0 }
        );
        assert_eq!(desktop_area(left, &[]), DesktopArea::default());
    }

    #[test]
    fn viewers_only_get_codecs_linux_can_make() {
        use VideoCodec::*;
        assert_eq!(codec_order(&[Av1, H264, Hevc], "hevc"), [Hevc, H264]);
        assert_eq!(codec_order(&[Hevc, H264], "h264"), [H264, Hevc]);
        assert_eq!(codec_order(&[H264], "hevc"), [H264]);
        assert_eq!(codec_order(&[Av1], "av1"), [H264]);
    }

    /// Needs GStreamer with an encoder, so it runs where those are installed (`--ignored`).
    #[test]
    #[ignore]
    fn one_picture_in_gives_one_decodable_picture_out() {
        gst::init().unwrap();
        let pipeline = launch(
            "videotestsrc is-live=true ! video/x-raw,format=BGRx,width=1280,height=720,framerate=60/1 \
             ! appsink name=out sync=false max-buffers=1 drop=true",
        )
        .unwrap();
        let sink = pipeline.by_name("out").unwrap().downcast::<AppSink>().unwrap();
        play(&pipeline).unwrap();
        let sample = sink.pull_sample().unwrap();
        for mode in [EncoderModePreference::Hardware, EncoderModePreference::Software] {
            let codecs = [VideoCodec::Hevc, VideoCodec::H264];
            let encoder =
                Encoder::start(&sample, (640, 360), &codecs, mode, "", 60, 4_000_000, true).unwrap();
            assert_eq!(encoder.size, (640, 360));
            let (mut units, mut slowest) = (Vec::new(), Duration::ZERO);
            for frame in 1..=120u64 {
                let sample = sink.pull_sample().unwrap();
                // The live host does the same on its first picture (`fresh`).
                if frame == 1 || frame == 60 {
                    encoder.force_keyframe();
                    encoder.set_bitrate(2_000_000);
                }
                let begin = Instant::now();
                let out = encoder.encode(&sample, frame * 16_667).unwrap();
                slowest = slowest.max(begin.elapsed());
                if frame == 60 {
                    assert!(out.iter().any(|unit| unit.keyframe), "a key frame must come at once");
                }
                units.extend(out.into_iter().map(|unit| unit.payload));
            }
            println!("{}: {} pictures, slowest {slowest:?}", encoder.label(), units.len());
            assert_eq!(units.len(), 120, "a held-back picture is added delay");
            assert_eq!(decoded_pictures(encoder.kind.codec, &units).unwrap(), 120, "{} output must decode", encoder.label());
        }
        pipeline.set_state(gst::State::Null).unwrap();
    }

    /// Needs an X server, for example Xvfb (`--ignored`).
    #[test]
    #[ignore]
    fn x11_screen_is_captured() {
        gst::init().unwrap();
        let source = Source::X11 { x: 0, y: 0, width: 640, height: 480 };
        let capture = Capture::start(&source, 30, true).unwrap();
        let sample = capture.wait(Instant::now() + Duration::from_secs(5)).expect("a picture");
        let info = gstreamer_video::VideoInfo::from_caps(sample.caps().unwrap()).unwrap();
        assert_eq!((info.width(), info.height()), (640, 480));
    }
}
