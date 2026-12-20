//! Screen hosting on Android, offered on Chromebooks.
//!
//! tools/VmaxHost.kt asks for the screen and lets it draw straight into an H.264 encoder. This
//! loop sets the size, speed and bitrate, and sends what comes out. Guests only watch: Android
//! lets no app press keys or click outside its own windows.
use super::*;
use crate::android_jni::{AppClass, app_class};
use crate::capture::fit_resolution;
use crate::encoder::is_keyframe;
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString, JValue};
use jni::sys::{jboolean, jint};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

/// A key frame a decoder can start from: the encoder hands its settings over once, separately.
fn with_headers(headers: &[u8], picture: Vec<u8>) -> Vec<u8> {
    if picture.starts_with(headers) { picture } else { [headers, &picture].concat() }
}

enum Event {
    Encoded { data: Vec<u8>, config: bool, size: (u16, u16), encode_us: u32 },
    EncoderFailed,
    Ended,
}

/// Where the Kotlin side delivers to: the session being hosted now.
static EVENTS: StdMutex<Option<Sender<Event>>> = StdMutex::new(None);

fn deliver(event: Event) {
    if let Ok(events) = EVENTS.lock()
        && let Some(events) = events.as_ref()
    {
        let _ = events.send(event);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxHost_nativeEncoded(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    data: JByteArray<'_>,
    config: jboolean,
    width: jint,
    height: jint,
    encode_us: jint,
) {
    if let Ok(data) = env.convert_byte_array(&data) {
        deliver(Event::Encoded { data, config: config != 0, size: (width as u16, height as u16), encode_us: encode_us.max(0) as u32 });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxHost_nativeEncoderFailed(_env: JNIEnv<'_>, _class: JClass<'_>) {
    deliver(Event::EncoderFailed);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vmax_app_VmaxHost_nativeSharingEnded(_env: JNIEnv<'_>, _class: JClass<'_>) {
    deliver(Event::Ended);
}

/// The Kotlin half. Stops sharing when dropped.
struct Share(AppClass);

impl Share {
    fn text(&self, method: &str, signature: &str, args: &[JValue<'_, '_>]) -> Result<String, String> {
        self.0.call(|env, class| {
            let answer = env.call_static_method(class, method, signature, args)?.l()?;
            let answer = JString::from(answer);
            Ok(env.get_string(&answer)?.into())
        })
    }

    /// Asks the person at the Chromebook; returns once they have answered.
    fn start(&self) -> Result<(), String> {
        let activity = JValue::Object(self.0.activity.as_obj());
        let problem = self.text("startSharing", "(Landroid/app/Activity;)Ljava/lang/String;", &[activity])?;
        if problem.is_empty() { Ok(()) } else { Err(problem) }
    }

    fn screen(&self) -> Option<(u32, u32)> {
        let packed = self.0.call(|env, class| env.call_static_method(class, "screenSize", "()I", &[])?.i()).ok()? as u32;
        (packed != 0).then_some((packed >> 16, packed & 0xffff))
    }

    /// Returns the encoder's name.
    fn encode(&self, (width, height): (u32, u32), fps: u16, bitrate: u32) -> Result<String, String> {
        let numbers = [width as jint, height as jint, jint::from(fps), bitrate as jint].map(JValue::Int);
        let name = self.text("startEncoder", "(IIII)Ljava/lang/String;", &numbers)?;
        match name.strip_prefix('!') {
            Some(problem) => Err(problem.to_string()),
            None => Ok(name),
        }
    }

    fn tell(&self, method: &str, signature: &str, args: &[JValue<'_, '_>]) {
        if let Err(error) = self.0.call(|env, class| env.call_static_method(class, method, signature, args).map(|_| ())) {
            tracing::warn!(%error, method, "screen sharing call failed");
        }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.tell("stopSharing", "()V", &[]);
        if let Ok(mut events) = EVENTS.lock() {
            *events = None;
        }
    }
}

pub(super) async fn spawn(
    app: AppHandle,
    params: StartSessionParams,
    video_tx: crate::network::VideoSender,
    controls: HostRuntimeControls,
    stop_flag: Arc<AtomicBool>,
) -> Result<std::thread::JoinHandle<()>, String> {
    let window = app.get_webview_window("main").ok_or("Desklasso has no window")?;
    let share = Share(app_class(&window, "com.vmax.app.VmaxHost").await?);
    let (ready, started) = tokio::sync::oneshot::channel();
    let log = app.clone();
    let thread = std::thread::Builder::new()
        .name("vmax-host-video".into())
        .spawn(move || {
            let (sender, events) = channel();
            if let Ok(mut current) = EVENTS.lock() {
                *current = Some(sender);
            }
            let mut ready = Some(ready);
            let result = share.start().and_then(|()| run(&app, &params, &video_tx, &controls, &stop_flag, &share, &events, &mut ready));
            drop(share);
            let Err(error) = result else { return };
            if let Some(ready) = ready {
                let _ = ready.send(Err(error));
            } else if !stop_flag.load(Ordering::Relaxed) {
                emit_packet_log(&app, "CAPTURE", "ERR", format!("Screen sharing stopped: {error}"));
                tauri::async_runtime::spawn(async move {
                    let _ = stop_session(app.clone(), app.state()).await;
                });
            }
        })
        .map_err(|e| format!("failed to spawn host capture thread: {e}"))?;
    match started.await {
        Ok(Ok(label)) => {
            emit_packet_log(&log, "CAPTURE", "INIT", format!("Initialized {label}"));
            Ok(thread)
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Err("Screen sharing stopped before it started".into()),
    }
}

type Ready = Option<tokio::sync::oneshot::Sender<Result<String, String>>>;

/// A lone picture can be lost, and a new viewer needs one, so a still screen is drawn again.
const STILL_REDRAW: Duration = Duration::from_secs(1);
/// How long a requested key frame may take before the screen is drawn again for it.
const KEYFRAME_WAIT: Duration = Duration::from_millis(150);

#[allow(clippy::too_many_arguments)]
fn run(
    app: &AppHandle,
    params: &StartSessionParams,
    video_tx: &crate::network::VideoSender,
    controls: &HostRuntimeControls,
    stop_flag: &AtomicBool,
    share: &Share,
    events: &Receiver<Event>,
    ready: &mut Ready,
) -> Result<(), String> {
    let wanted = || {
        let (w, h) = (controls.desired_max_w.load(Ordering::Relaxed), controls.desired_max_h.load(Ordering::Relaxed));
        let fps = controls.desired_fps.load(Ordering::Relaxed).clamp(30, 144);
        let display = controls.client_display.lock().ok().and_then(|display| *display);
        let fps = display.map_or(fps, |display| display.constrain(w, h, fps).2);
        // Turning a Chromebook into a tablet, or another screen mode, changes its size.
        let (native_w, native_h) = share.screen().unwrap_or((1920, 1080));
        (fit_resolution(native_w, native_h, w, h), fps)
    };

    let started = Instant::now();
    let mut bitrate = controls.target_bitrate_bps.load(Ordering::Relaxed);
    let mut current = wanted();
    let mut label = share.encode(current.0, current.1, bitrate)?;
    if let Some(ready) = ready.take() {
        let _ = ready.send(Ok(label.clone()));
    }
    controls.publish_screens(Some(Vec::new()), Some(None));

    let mut headers = Vec::new();
    let mut frame_id = 1u32;
    let mut paused = false;
    let mut failures = 0;
    let mut encode_ms = 0.0f32;
    let mut last_idr: Option<(Instant, Duration)> = None;
    let mut idr_asked: Option<Instant> = None;
    let mut last_picture = started;
    let mut cpu = None;
    let mut second = started;
    let mut shown = 0u32;

    while !stop_flag.load(Ordering::Relaxed) {
        let now = Instant::now();
        let live = controls.connected.load(Ordering::Relaxed);
        let _ = controls.take_display_switch();
        // Every viewer plays H.264, so the list of what they support changes nothing here.
        if let Ok(mut codecs) = controls.pending_codecs.lock() {
            *codecs = None;
        }

        if second.elapsed() >= Duration::from_secs(1) {
            let fps = (f64::from(std::mem::take(&mut shown)) / second.elapsed().as_secs_f64()).round() as u32;
            second = now;
            tracing::info!(fps, encode_ms, bitrate, "HOST");
            let _ = app.emit("vmax://hardware-telemetry", HardwareTelemetryPayload {
                cpu_load_pct: sample_cpu_load_pct(&mut cpu),
                encode_latency_ms: round_2dp(encode_ms),
                fps,
                pipeline_label: label.clone(),
                ..Default::default()
            });
            if live {
                let (app, micros) = (app.clone(), (encode_ms * 1000.0) as u32);
                tauri::async_runtime::spawn(async move {
                    if let Some(tx) = app.state::<AppState>().active_tx.lock().await.as_ref() {
                        let _ = tx.control_tx.try_send(ControlMessage::EncoderLatency { micros, capture_fps: Some(fps) });
                    }
                });
            }
            let next = wanted();
            if next != current || failures > 0 {
                current = next;
                match share.encode(current.0, current.1, bitrate) {
                    Ok(name) => {
                        label = name;
                        let ((w, h), fps) = current;
                        emit_packet_log(app, "VIDEO", "RECONF", format!("{label} ({w}x{h} @ {fps} FPS)"));
                        paused = false;
                        controls.force_idr.store(true, Ordering::Release);
                        (last_idr, idr_asked, last_picture) = (None, None, now);
                    }
                    Err(error) if failures >= 5 => return Err(error),
                    Err(error) => {
                        failures += 1;
                        emit_packet_log(app, "VIDEO", "WARN", format!("Encoder restart failed, retrying: {error}"));
                    }
                }
            }
        }

        // Nobody watches, or the network is full: leave pictures out before they are encoded.
        let pause = !live || controls.send_backlog.saturated();
        if pause != paused {
            paused = pause;
            share.tell("setPaused", "(Z)V", &[JValue::Bool(pause.into())]);
        }
        if !live {
            // A new viewer never saw the last key frame, so its request must not be merged.
            (last_idr, idr_asked, last_picture) = (None, None, now);
        } else if !paused {
            let target = controls.target_bitrate_bps.load(Ordering::Relaxed);
            if target != bitrate {
                bitrate = target;
                share.tell("setBitrate", "(I)V", &[JValue::Int(target as jint)]);
            }
            // There is no partial repair here, so every recovery request becomes a key frame.
            if (controls.force_idr.load(Ordering::Acquire) || controls.force_intra_refresh.load(Ordering::Acquire) > 0)
                && idr_asked.is_none()
                && !last_idr.is_some_and(|(at, window)| at.elapsed() < window)
            {
                controls.force_idr.store(false, Ordering::Release);
                controls.force_intra_refresh.store(0, Ordering::Release);
                controls.invalidate_after_frame_id.store(u32::MAX, Ordering::Release);
                idr_asked = Some(now);
                share.tell("requestKeyframe", "()V", &[]);
            }
            let overdue = idr_asked.is_some_and(|at| at.elapsed() >= KEYFRAME_WAIT);
            if overdue || last_picture.elapsed() >= STILL_REDRAW {
                if overdue {
                    idr_asked = Some(now);
                    share.tell("requestKeyframe", "()V", &[]);
                }
                last_picture = now;
                share.tell("redraw", "()V", &[]);
            }
        }

        let (data, size, encode_us) = match events.recv_timeout(Duration::from_millis(20)) {
            Ok(Event::Encoded { data, config: true, .. }) => {
                headers = data;
                continue;
            }
            Ok(Event::Encoded { data, size, encode_us, .. }) => (data, size, encode_us),
            Ok(Event::EncoderFailed) => {
                failures += 1;
                if failures > 5 {
                    return Err("the video encoder keeps failing".into());
                }
                continue;
            }
            Ok(Event::Ended) => return Err("sharing was ended on this device".into()),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        failures = 0;
        last_picture = Instant::now();
        if !live {
            continue;
        }
        let keyframe = is_keyframe(VideoCodec::H264, &data);
        let payload = if keyframe { with_headers(&headers, data) } else { data };
        if keyframe {
            idr_asked = None;
            let rtt_ms = crate::capture::latest_network_latency_ms() * 2.0;
            last_idr = Some((Instant::now(), idr_arrival_window(rtt_ms, payload.len(), bitrate)));
        }
        let took_ms = encode_us as f32 / 1000.0;
        encode_ms = if encode_ms == 0.0 { took_ms } else { encode_ms * 0.85 + took_ms * 0.15 };
        let mut meta = crate::telemetry::FrameTelemetry::full_range_hardware(
            crate::nvenc::CodecId::for_codec(VideoCodec::H264).wire_id(),
            size.0,
            size.1,
        );
        meta.chroma_and_range &= !crate::telemetry::FLAG_FULL_RANGE;
        meta.host_encode_us = encode_us;
        meta.capture_to_send_us = encode_us;
        shown += 1;
        let frame = OutboundVideoFrame {
            meta,
            frame_id,
            timestamp_us: started.elapsed().as_micros() as u64,
            captured_at: Instant::now(),
            fps: current.1,
            codec: VideoCodec::H264,
            is_keyframe: keyframe,
            payload: Bytes::from(payload),
        };
        frame_id = frame_id.wrapping_add(1);
        if video_tx.publish(frame).is_err() {
            controls.force_idr.store(true, Ordering::Release);
        }
    }
    Ok(())
}
