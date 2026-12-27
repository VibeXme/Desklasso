//! Desklasso's own PipeWire screen reader, for desktops whose screen share GStreamer's `pipewiresrc`
//! can't take ("no more input formats").
//!
//! `pipewiresrc` only knows the 8-bit formats GStreamer has names for, so a screen in 10-bit
//! colour (Hyprland or niri with `bitdepth 10`, HDR panels) or a desktop that shares only
//! graphics-memory buffers gets nowhere. This reader offers every 8-bit and 10-bit RGB format,
//! shared memory first and plain (linear) graphics memory second, turns each picture into 8-bit
//! BGRx and hands it on as a GStreamer sample, so the encoders after it are unchanged.
//!
//! libpipewire is opened at run time, so Desklasso still starts on a PC without PipeWire.
use gstreamer as gst;
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

// SPA and PipeWire numbers, checked against spa-0.2 / libpipewire-0.3 headers.
const TYPE_ID: u32 = 3;
const TYPE_INT: u32 = 4;
const TYPE_LONG: u32 = 5;
const TYPE_RECTANGLE: u32 = 10;
const TYPE_FRACTION: u32 = 11;
const TYPE_OBJECT: u32 = 15;
const TYPE_CHOICE: u32 = 19;
const OBJECT_FORMAT: u32 = 0x40003;
const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
const PARAM_ENUM_FORMAT: u32 = 3;
const PARAM_FORMAT: u32 = 4;
const PARAM_BUFFERS: u32 = 5;
const FORMAT_MEDIA_TYPE: u32 = 1;
const FORMAT_MEDIA_SUBTYPE: u32 = 2;
const FORMAT_VIDEO_FORMAT: u32 = 0x20001;
const FORMAT_VIDEO_MODIFIER: u32 = 0x20002;
const FORMAT_VIDEO_SIZE: u32 = 0x20003;
const FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;
const MEDIA_TYPE_VIDEO: u32 = 2;
const MEDIA_SUBTYPE_RAW: u32 = 1;
const CHOICE_NONE: u32 = 0;
const CHOICE_RANGE: u32 = 1;
const CHOICE_ENUM: u32 = 3;
const CHOICE_FLAGS: u32 = 4;
const PROP_MANDATORY_DONT_FIXATE: u32 = 8 | 16;
const BUFFERS_DATA_TYPE: u32 = 6;
const DATA_MEM_PTR: u32 = 1;
const DATA_MEM_FD: u32 = 2;
const DATA_DMA_BUF: u32 = 3;
const CHUNK_CORRUPTED: i32 = 1;
const STREAM_AUTOCONNECT: u32 = 1;
const STREAM_MAP_BUFFERS: u32 = 4;
const DIRECTION_INPUT: c_int = 0;
const STATE_ERROR: c_int = -1;
const STATE_STREAMING: c_int = 3;
const DRM_FORMAT_MOD_LINEAR: i64 = 0;

/// The RGB layouts a screen can come in, one 32-bit word per pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// 8 bits a channel with the same name in GStreamer, passed on as it is.
    Eight(&'static str),
    /// 10 bits a channel, turned into BGRx here: where red, green and blue start in the word.
    Ten { red: u32, green: u32, blue: u32 },
}

/// SPA format ids in the order offered, most common first.
pub const FORMATS: [(u32, Layout); 16] = [
    (8, Layout::Eight("BGRx")),
    (12, Layout::Eight("BGRA")),
    (7, Layout::Eight("RGBx")),
    (11, Layout::Eight("RGBA")),
    (9, Layout::Eight("xRGB")),
    (13, Layout::Eight("ARGB")),
    (10, Layout::Eight("xBGR")),
    (14, Layout::Eight("ABGR")),
    // xRGB_210LE / ARGB_210LE: DRM XRGB2101010, blue in the low bits.
    (80, Layout::Ten { red: 20, green: 10, blue: 0 }),
    (84, Layout::Ten { red: 20, green: 10, blue: 0 }),
    // xBGR_210LE / ABGR_210LE: DRM XBGR2101010, red in the low bits.
    (81, Layout::Ten { red: 0, green: 10, blue: 20 }),
    (85, Layout::Ten { red: 0, green: 10, blue: 20 }),
    // RGBx_102LE / RGBA_102LE: DRM RGBX1010102, two spare bits at the bottom.
    (82, Layout::Ten { red: 22, green: 12, blue: 2 }),
    (86, Layout::Ten { red: 22, green: 12, blue: 2 }),
    // BGRx_102LE / BGRA_102LE: DRM BGRX1010102.
    (83, Layout::Ten { red: 2, green: 12, blue: 22 }),
    (87, Layout::Ten { red: 2, green: 12, blue: 22 }),
];

fn layout(format: u32) -> Option<Layout> {
    FORMATS.iter().find(|(id, _)| *id == format).map(|(_, layout)| *layout)
}

/// Copies one picture out of a PipeWire buffer into tightly packed rows, as GStreamer expects.
/// 10-bit pictures come out as BGRx. `out` is an earlier picture whose memory is used again.
pub fn convert(layout: Layout, src: &[u8], stride: usize, width: usize, height: usize, mut out: Vec<u8>) -> Option<Vec<u8>> {
    let row = width * 4;
    if stride < row || src.len() < stride * (height - 1) + row {
        return None;
    }
    out.resize(row * height, 0);
    for (y, line) in out.chunks_exact_mut(row).enumerate() {
        let from = &src[y * stride..y * stride + row];
        match layout {
            Layout::Eight(_) => line.copy_from_slice(from),
            Layout::Ten { red, green, blue } => {
                for (px, word) in line.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                    let v = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                    // Top 8 of each 10 bits.
                    px[0] = (v >> (blue + 2)) as u8;
                    px[1] = (v >> (green + 2)) as u8;
                    px[2] = (v >> (red + 2)) as u8;
                    px[3] = 255;
                }
            }
        }
    }
    Some(out)
}

/// Pictures the encoder is done with. A new 4K picture needs 33 MB, which the system hands over
/// slowly because it clears it first.
#[derive(Clone, Default)]
struct Used(Arc<Mutex<Vec<Vec<u8>>>>);

impl Used {
    fn take(&self) -> Vec<u8> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_default()
    }
}

/// A picture that goes back to `Used` once nobody reads it any more.
struct Picture(Vec<u8>, Used);

impl AsRef<[u8]> for Picture {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl AsMut<[u8]> for Picture {
    fn as_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let mut used = self.1.0.lock().unwrap_or_else(|e| e.into_inner());
        if used.len() < 3 {
            used.push(std::mem::take(&mut self.0));
        }
    }
}

/// Writes SPA pods: a 32-bit size and type, the body, padded to 8 bytes.
#[derive(Default)]
pub struct Pod(Vec<u8>);

impl Pod {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_ne_bytes());
    }
    fn pad(&mut self) {
        while self.0.len() % 8 != 0 {
            self.0.push(0);
        }
    }
    /// Starts a pod whose size is filled in by `end`.
    fn begin(&mut self, kind: u32) -> usize {
        let at = self.0.len();
        self.u32(0);
        self.u32(kind);
        at
    }
    fn end(&mut self, at: usize) {
        let size = (self.0.len() - at - 8) as u32;
        self.0[at..at + 4].copy_from_slice(&size.to_ne_bytes());
        self.pad();
    }
    fn prop(&mut self, key: u32, flags: u32) {
        self.u32(key);
        self.u32(flags);
    }
    fn id(&mut self, v: u32) {
        self.u32(4);
        self.u32(TYPE_ID);
        self.u32(v);
        self.pad();
    }
    /// A choice whose values are each `size` bytes of `kind`; the first value is the default.
    fn choice(&mut self, how: u32, kind: u32, size: u32, values: &[&[u8]]) {
        let at = self.begin(TYPE_CHOICE);
        self.u32(how);
        self.u32(0);
        self.u32(size);
        self.u32(kind);
        for value in values {
            self.0.extend_from_slice(value);
        }
        self.end(at);
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

fn pair(a: u32, b: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&a.to_ne_bytes());
    out[4..].copy_from_slice(&b.to_ne_bytes());
    out
}

/// What Desklasso can read: every format in `FORMATS`, in shared memory, or with `linear` in
/// graphics memory the CPU can read row by row.
pub fn enum_format(formats: &[u32], fps: u32, linear: bool) -> Pod {
    let mut pod = Pod::default();
    let object = pod.begin(TYPE_OBJECT);
    pod.u32(OBJECT_FORMAT);
    pod.u32(PARAM_ENUM_FORMAT);
    pod.prop(FORMAT_MEDIA_TYPE, 0);
    pod.id(MEDIA_TYPE_VIDEO);
    pod.prop(FORMAT_MEDIA_SUBTYPE, 0);
    pod.id(MEDIA_SUBTYPE_RAW);
    pod.prop(FORMAT_VIDEO_FORMAT, 0);
    let ids: Vec<[u8; 4]> =
        std::iter::once(formats[0]).chain(formats.iter().copied()).map(u32::to_ne_bytes).collect();
    let ids: Vec<&[u8]> = ids.iter().map(|id| id.as_slice()).collect();
    pod.choice(CHOICE_ENUM, TYPE_ID, 4, &ids);
    if linear {
        pod.prop(FORMAT_VIDEO_MODIFIER, PROP_MANDATORY_DONT_FIXATE);
        let linear = DRM_FORMAT_MOD_LINEAR.to_ne_bytes();
        pod.choice(CHOICE_ENUM, TYPE_LONG, 8, &[&linear, &linear]);
    }
    pod.prop(FORMAT_VIDEO_SIZE, 0);
    pod.choice(CHOICE_RANGE, TYPE_RECTANGLE, 8, &[&pair(1920, 1080), &pair(1, 1), &pair(16384, 16384)]);
    pod.prop(FORMAT_VIDEO_FRAMERATE, 0);
    pod.choice(CHOICE_RANGE, TYPE_FRACTION, 8, &[&pair(fps, 1), &pair(0, 1), &pair(1000, 1)]);
    pod.end(object);
    pod
}

/// Which kind of memory the buffers should be in, once the format is agreed.
fn buffers(dma: bool) -> Pod {
    let mut pod = Pod::default();
    let object = pod.begin(TYPE_OBJECT);
    pod.u32(OBJECT_PARAM_BUFFERS);
    pod.u32(PARAM_BUFFERS);
    pod.prop(BUFFERS_DATA_TYPE, 0);
    let mask: u32 = if dma { 1 << DATA_DMA_BUF } else { (1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD) };
    // A set of allowed kinds, as OBS and the portals write it.
    pod.choice(CHOICE_FLAGS, TYPE_INT, 4, &[&mask.to_ne_bytes()]);
    pod.end(object);
    pod
}

/// The agreed format: (SPA format, width, height, has a modifier).
pub fn parse_format(pod: &[u8]) -> Option<(u32, u32, u32, bool)> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_ne_bytes(pod.get(at..at + 4)?.try_into().ok()?))
    };
    let (size, kind) = (word(0)? as usize, word(4)?);
    if kind != TYPE_OBJECT || pod.len() < 8 + size {
        return None;
    }
    let (mut at, end) = (16, 8 + size);
    let (mut format, mut width, mut height, mut modifier) = (None, 0, 0, false);
    while at + 16 <= end {
        let key = word(at)?;
        let value_size = word(at + 8)? as usize;
        let value_kind = word(at + 12)?;
        let body = at + 16;
        // A choice the other side left open: its default comes first.
        let (kind, first) = if value_kind == TYPE_CHOICE {
            let how = word(body)?;
            if how != CHOICE_NONE && how != CHOICE_ENUM && how != CHOICE_RANGE {
                return None;
            }
            (word(body + 12)?, body + 16)
        } else {
            (value_kind, body)
        };
        match key {
            FORMAT_VIDEO_FORMAT if kind == TYPE_ID => format = Some(word(first)?),
            FORMAT_VIDEO_SIZE if kind == TYPE_RECTANGLE => (width, height) = (word(first)?, word(first + 4)?),
            FORMAT_VIDEO_MODIFIER => modifier = true,
            _ => {}
        }
        at = body + value_size.div_ceil(8) * 8;
    }
    Some((format?, width, height, modifier))
}

#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    control_info: *const c_void,
    io_changed: *const c_void,
    param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    add_buffer: *const c_void,
    remove_buffer: *const c_void,
    process: Option<unsafe extern "C" fn(*mut c_void)>,
    drained: *const c_void,
    command: *const c_void,
    trigger_done: *const c_void,
}

#[repr(C)]
struct Hook {
    _space: [usize; 6],
}

#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut c_void,
    datas: *mut SpaData,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: *mut c_void,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

type Ptr = *mut c_void;

/// The few libpipewire calls used, looked up once.
struct Api {
    _lib: Library,
    thread_loop_new: unsafe extern "C" fn(*const c_char, *const c_void) -> Ptr,
    thread_loop_get_loop: unsafe extern "C" fn(Ptr) -> Ptr,
    thread_loop_start: unsafe extern "C" fn(Ptr) -> c_int,
    thread_loop_stop: unsafe extern "C" fn(Ptr),
    thread_loop_destroy: unsafe extern "C" fn(Ptr),
    thread_loop_lock: unsafe extern "C" fn(Ptr),
    thread_loop_unlock: unsafe extern "C" fn(Ptr),
    context_new: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_destroy: unsafe extern "C" fn(Ptr),
    context_connect: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_connect_fd: unsafe extern "C" fn(Ptr, c_int, Ptr, usize) -> Ptr,
    core_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    properties_new: unsafe extern "C" fn(*const c_char, ...) -> Ptr,
    stream_new: unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> Ptr,
    stream_add_listener: unsafe extern "C" fn(Ptr, *mut Hook, *const StreamEvents, Ptr),
    stream_connect: unsafe extern "C" fn(Ptr, c_int, u32, u32, *const *const c_void, u32) -> c_int,
    stream_update_params: unsafe extern "C" fn(Ptr, *const *const c_void, u32) -> c_int,
    stream_dequeue_buffer: unsafe extern "C" fn(Ptr) -> *mut PwBuffer,
    stream_queue_buffer: unsafe extern "C" fn(Ptr, *mut PwBuffer) -> c_int,
    stream_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    stream_destroy: unsafe extern "C" fn(Ptr),
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = Library::new("libpipewire-0.3.so.0").map_err(|e| format!("PipeWire is not installed ({e})"))?;
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("PipeWire is too old ({e})"))?
            };
        }
        let init: unsafe extern "C" fn(*mut c_int, *mut c_void) = sym!("pw_init");
        init(std::ptr::null_mut(), std::ptr::null_mut());
        Ok(Api {
            thread_loop_new: sym!("pw_thread_loop_new"),
            thread_loop_get_loop: sym!("pw_thread_loop_get_loop"),
            thread_loop_start: sym!("pw_thread_loop_start"),
            thread_loop_stop: sym!("pw_thread_loop_stop"),
            thread_loop_destroy: sym!("pw_thread_loop_destroy"),
            thread_loop_lock: sym!("pw_thread_loop_lock"),
            thread_loop_unlock: sym!("pw_thread_loop_unlock"),
            context_new: sym!("pw_context_new"),
            context_destroy: sym!("pw_context_destroy"),
            context_connect: sym!("pw_context_connect"),
            context_connect_fd: sym!("pw_context_connect_fd"),
            core_disconnect: sym!("pw_core_disconnect"),
            properties_new: sym!("pw_properties_new"),
            stream_new: sym!("pw_stream_new"),
            stream_add_listener: sym!("pw_stream_add_listener"),
            stream_connect: sym!("pw_stream_connect"),
            stream_update_params: sym!("pw_stream_update_params"),
            stream_dequeue_buffer: sym!("pw_stream_dequeue_buffer"),
            stream_queue_buffer: sym!("pw_stream_queue_buffer"),
            stream_disconnect: sym!("pw_stream_disconnect"),
            stream_destroy: sym!("pw_stream_destroy"),
            _lib: lib,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether the system's libpipewire can be used, for the self-test.
pub fn available() -> Result<(), String> {
    api().map(|_| ())
}

/// Where pictures go: the newest one, how many came, and why the stream stopped.
#[derive(Default)]
pub struct Slot {
    pub sample: Option<gst::Sample>,
    pub count: u32,
    pub error: Option<String>,
}

pub type Mailbox = Arc<(Mutex<Slot>, Condvar)>;

#[derive(Default)]
struct Agreed {
    layout: Option<Layout>,
    width: usize,
    height: usize,
    caps: Option<gst::Caps>,
    streaming: bool,
}

/// Lives on the heap at a fixed place, since PipeWire's thread holds a pointer to it.
struct Shared {
    stream: Ptr,
    linear: bool,
    agreed: Mutex<Agreed>,
    mailbox: Mailbox,
    ready: (Mutex<bool>, Condvar),
    used: Used,
}

impl Shared {
    fn fail(&self, error: String) {
        let mut slot = self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner());
        slot.error.get_or_insert(error);
        self.mailbox.1.notify_all();
        *self.ready.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.ready.1.notify_all();
    }
}

unsafe extern "C" fn on_state(data: *mut c_void, _old: c_int, state: c_int, error: *const c_char) {
    let shared = unsafe { &*(data as *const Shared) };
    if state == STATE_ERROR {
        let text = if error.is_null() {
            "the screen share stopped".to_string()
        } else {
            unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned()
        };
        shared.fail(format!("stream error: {text}"));
    } else if state == STATE_STREAMING {
        shared.agreed.lock().unwrap_or_else(|e| e.into_inner()).streaming = true;
    }
}

unsafe extern "C" fn on_param(data: *mut c_void, id: u32, param: *const c_void) {
    let shared = unsafe { &*(data as *const Shared) };
    if id != PARAM_FORMAT || param.is_null() {
        return;
    }
    let size = unsafe { *(param as *const u32) } as usize + 8;
    let pod = unsafe { std::slice::from_raw_parts(param as *const u8, size) };
    let Some((format, width, height, modifier)) = parse_format(pod) else {
        return shared.fail("the screen share sent a format Desklasso can't read".into());
    };
    let Some(layout) = layout(format).filter(|_| width > 0 && height > 0) else {
        return shared.fail(format!("the screen share chose format {format}, which Desklasso didn't offer"));
    };
    let name = match layout {
        Layout::Eight(name) => name,
        Layout::Ten { .. } => "BGRx",
    };
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", name)
        .field("width", width as i32)
        .field("height", height as i32)
        .field("framerate", gst::Fraction::new(0, 1))
        .build();
    *shared.agreed.lock().unwrap_or_else(|e| e.into_inner()) =
        Agreed { layout: Some(layout), width: width as usize, height: height as usize, caps: Some(caps), streaming: false };
    let params = buffers(modifier && shared.linear);
    let list = [params.bytes().as_ptr() as *const c_void];
    if let Ok(api) = api() {
        unsafe { (api.stream_update_params)(shared.stream, list.as_ptr(), 1) };
    }
    *shared.ready.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    shared.ready.1.notify_all();
}

/// Reads graphics memory the CPU may only see through a mapping, with the kernel told when.
unsafe fn read_dma_buf(fd: c_int, offset: u32, size: u32, read: impl FnOnce(&[u8])) -> bool {
    const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
    const SYNC_READ: u64 = 1;
    const SYNC_END: u64 = 4;
    let length = (offset + size) as usize;
    let map = unsafe { libc::mmap(std::ptr::null_mut(), length, libc::PROT_READ, libc::MAP_SHARED, fd, 0) };
    if map == libc::MAP_FAILED {
        return false;
    }
    let mut sync = SYNC_READ;
    unsafe { libc::ioctl(fd, DMA_BUF_IOCTL_SYNC, &mut sync) };
    read(unsafe { std::slice::from_raw_parts((map as *const u8).add(offset as usize), size as usize) });
    let mut sync = SYNC_READ | SYNC_END;
    unsafe {
        libc::ioctl(fd, DMA_BUF_IOCTL_SYNC, &mut sync);
        libc::munmap(map, length);
    }
    true
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    let shared = unsafe { &*(data as *const Shared) };
    let Ok(api) = api() else { return };
    // Only the newest picture matters; older ones go straight back.
    let mut newest: *mut PwBuffer = std::ptr::null_mut();
    loop {
        let next = unsafe { (api.stream_dequeue_buffer)(shared.stream) };
        if next.is_null() {
            break;
        }
        if !newest.is_null() {
            unsafe { (api.stream_queue_buffer)(shared.stream, newest) };
        }
        newest = next;
    }
    if newest.is_null() {
        return;
    }
    let picture = unsafe { picture(shared, &*newest) };
    unsafe { (api.stream_queue_buffer)(shared.stream, newest) };
    if let Some(sample) = picture {
        let mut slot = shared.mailbox.0.lock().unwrap_or_else(|e| e.into_inner());
        slot.sample = Some(sample);
        slot.count += 1;
        shared.mailbox.1.notify_one();
    }
}

unsafe fn picture(shared: &Shared, buffer: &PwBuffer) -> Option<gst::Sample> {
    let agreed = shared.agreed.lock().unwrap_or_else(|e| e.into_inner());
    let (layout, caps) = (agreed.layout?, agreed.caps.clone()?);
    let spa = unsafe { buffer.buffer.as_ref()? };
    if spa.n_datas == 0 {
        return None;
    }
    let plane = unsafe { &*spa.datas };
    let chunk = unsafe { plane.chunk.as_ref()? };
    // Desktops may leave the sizes of graphics memory at 0; only shared memory needs them.
    let dma = plane.kind == DATA_DMA_BUF;
    if chunk.flags & CHUNK_CORRUPTED != 0 || chunk.size == 0 && !dma {
        return None;
    }
    let stride = if chunk.stride > 0 { chunk.stride as usize } else { agreed.width * 4 };
    let (width, height) = (agreed.width, agreed.height);
    let maxsize = if dma && plane.maxsize == 0 { chunk.offset + (stride * height) as u32 } else { plane.maxsize };
    let mut pixels = None;
    // Other kinds (a memory id) carry a number, not an address, in `data`.
    let mapped = matches!(plane.kind, DATA_MEM_PTR | DATA_MEM_FD | DATA_DMA_BUF) && maxsize > 0;
    if mapped && !plane.data.is_null() {
        let size = (maxsize as usize).saturating_sub(chunk.offset as usize);
        let src = unsafe { std::slice::from_raw_parts((plane.data as *const u8).add(chunk.offset as usize), size) };
        pixels = convert(layout, src, stride, width, height, shared.used.take());
    } else if mapped && dma {
        unsafe {
            read_dma_buf(plane.fd as c_int, plane.mapoffset + chunk.offset, maxsize.saturating_sub(chunk.offset), |src| {
                pixels = convert(layout, src, stride, width, height, shared.used.take());
            })
        };
    }
    let buffer = gst::Buffer::from_mut_slice(Picture(pixels?, shared.used.clone()));
    Some(gst::Sample::builder().buffer(&buffer).caps(&caps).build())
}

static EVENTS: StreamEvents = StreamEvents {
    version: 2,
    destroy: None,
    state_changed: Some(on_state),
    control_info: std::ptr::null(),
    io_changed: std::ptr::null(),
    param_changed: Some(on_param),
    add_buffer: std::ptr::null(),
    remove_buffer: std::ptr::null(),
    process: Some(on_process),
    drained: std::ptr::null(),
    command: std::ptr::null(),
    trigger_done: std::ptr::null(),
};

unsafe impl Sync for StreamEvents {}

/// A running screen share read by Desklasso itself. Dropping it ends the stream.
pub struct PwCapture {
    api: &'static Api,
    thread_loop: Ptr,
    context: Ptr,
    core: Ptr,
    shared: Box<Shared>,
    _hook: Box<Hook>,
    pub mailbox: Mailbox,
}

unsafe impl Send for PwCapture {}

impl PwCapture {
    /// Reads node `node` of the PipeWire connection `fd` (the portal's), or of the user's own
    /// PipeWire when `fd` is None. With `linear`, graphics-memory buffers are taken too.
    pub fn start(fd: Option<&OwnedFd>, node: u32, fps: u32, linear: bool) -> Result<Self, String> {
        let api = api()?;
        let mailbox: Mailbox = Arc::default();
        unsafe {
            let name = CString::new("vmax-screen").unwrap_or_default();
            let thread_loop = (api.thread_loop_new)(name.as_ptr(), std::ptr::null());
            if thread_loop.is_null() {
                return Err("PipeWire could not start".into());
            }
            let mut capture = Self {
                api,
                thread_loop,
                context: std::ptr::null_mut(),
                core: std::ptr::null_mut(),
                shared: Box::new(Shared {
                    stream: std::ptr::null_mut(),
                    linear,
                    agreed: Mutex::default(),
                    mailbox: mailbox.clone(),
                    ready: Default::default(),
                    used: Used::default(),
                }),
                _hook: Box::new(Hook { _space: [0; 6] }),
                mailbox,
            };
            (api.thread_loop_lock)(thread_loop);
            let started = capture.connect(fd, node, fps, linear);
            (api.thread_loop_unlock)(thread_loop);
            started?;
            if (api.thread_loop_start)(thread_loop) < 0 {
                return Err("PipeWire could not start its thread".into());
            }
            capture.wait_ready()?;
            Ok(capture)
        }
    }

    unsafe fn connect(&mut self, fd: Option<&OwnedFd>, node: u32, fps: u32, linear: bool) -> Result<(), String> {
        let api = self.api;
        unsafe {
            self.context = (api.context_new)((api.thread_loop_get_loop)(self.thread_loop), std::ptr::null_mut(), 0);
            if self.context.is_null() {
                return Err("PipeWire could not start".into());
            }
            self.core = match fd {
                Some(fd) => {
                    // PipeWire closes the connection it is given; the portal's stays ours.
                    let copy = libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3);
                    if copy < 0 {
                        return Err("the screen share's connection is closed".into());
                    }
                    (api.context_connect_fd)(self.context, copy, std::ptr::null_mut(), 0)
                }
                None => (api.context_connect)(self.context, std::ptr::null_mut(), 0),
            };
            if self.core.is_null() {
                return Err("could not connect to PipeWire".into());
            }
            let keys: [CString; 6] = ["media.type", "Video", "media.category", "Capture", "media.role", "Screen"]
                .map(|text| CString::new(text).unwrap_or_default());
            let properties = (api.properties_new)(
                keys[0].as_ptr(),
                keys[1].as_ptr(),
                keys[2].as_ptr(),
                keys[3].as_ptr(),
                keys[4].as_ptr(),
                keys[5].as_ptr(),
                std::ptr::null::<c_char>(),
            );
            let name = CString::new("Desklasso screen").unwrap_or_default();
            let stream = (api.stream_new)(self.core, name.as_ptr(), properties);
            if stream.is_null() {
                return Err("PipeWire could not make a stream".into());
            }
            self.shared.stream = stream;
            let data = &*self.shared as *const Shared as Ptr;
            (api.stream_add_listener)(stream, &mut *self._hook, &EVENTS, data);
            let formats: Vec<u32> = FORMATS.iter().map(|(id, _)| *id).collect();
            // Shared memory first: graphics memory read by the CPU is slow on a graphics card.
            let shm = enum_format(&formats, fps, false);
            let dma = enum_format(&formats, fps, true);
            let mut params = vec![shm.bytes().as_ptr() as *const c_void];
            if linear {
                params.push(dma.bytes().as_ptr() as *const c_void);
            }
            let flags = STREAM_AUTOCONNECT | STREAM_MAP_BUFFERS;
            let result = (api.stream_connect)(stream, DIRECTION_INPUT, node, flags, params.as_ptr(), params.len() as u32);
            if result < 0 {
                return Err(format!("PipeWire could not connect the stream ({result})"));
            }
            Ok(())
        }
    }

    fn wait_ready(&self) -> Result<(), String> {
        let ready = self.shared.ready.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self
            .shared
            .ready
            .1
            .wait_timeout_while(ready, Duration::from_secs(5), |ready| !*ready)
            .unwrap_or_else(|e| e.into_inner());
        if let Some(error) = self.error() {
            return Err(error);
        }
        if self.shared.agreed.lock().unwrap_or_else(|e| e.into_inner()).layout.is_none() {
            return Err("the screen share agreed on no format".into());
        }
        Ok(())
    }

    /// Why the stream stopped, once it has.
    pub fn error(&self) -> Option<String> {
        self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner()).error.clone()
    }

    /// Takes the newest picture, waiting for one until `deadline`. The host reads the mailbox.
    #[cfg(test)]
    pub fn wait(&self, deadline: std::time::Instant) -> Option<gst::Sample> {
        let slot = self.mailbox.0.lock().unwrap_or_else(|e| e.into_inner());
        let timeout = deadline.saturating_duration_since(std::time::Instant::now());
        self.mailbox
            .1
            .wait_timeout_while(slot, timeout, |slot| slot.sample.is_none() && slot.error.is_none())
            .unwrap_or_else(|e| e.into_inner())
            .0
            .sample
            .take()
    }

    /// The format agreed on, for diagnostics: "BGRx" or "10-bit".
    pub fn format(&self) -> &'static str {
        match self.shared.agreed.lock().unwrap_or_else(|e| e.into_inner()).layout {
            Some(Layout::Eight(name)) => name,
            Some(Layout::Ten { .. }) => "10-bit",
            None => "none",
        }
    }
}

impl Drop for PwCapture {
    fn drop(&mut self) {
        let api = self.api;
        unsafe {
            // PipeWire's thread first, as PipeWire's own examples do: freeing the stream, core
            // and context while that thread can still wake from its wait let it run a callback
            // on freed memory, which crashed the CI run between two screens.
            (api.thread_loop_stop)(self.thread_loop);
            if !self.shared.stream.is_null() {
                (api.stream_disconnect)(self.shared.stream);
                (api.stream_destroy)(self.shared.stream);
                self.shared.stream = std::ptr::null_mut();
            }
            if !self.core.is_null() {
                (api.core_disconnect)(self.core);
            }
            if !self.context.is_null() {
                (api.context_destroy)(self.context);
            }
            (api.thread_loop_destroy)(self.thread_loop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Built by spa_pod_builder from spa-0.2's headers (BGRx, BGRx, RGBx; 320x240 in 1..8192;
    /// 60/1 in 0/1..360/1; a modifier choice), so this writer matches PipeWire's own byte for byte.
    const REFERENCE: &str = "100100000f000000030004000300000001000000000000000400000003000000020000000000000002000000000000000400000003000000010000000000000001000200000000001c000000130000000300000000000000040000000300000008000000080000000700000000000000030002000000000028000000130000000100000000000000080000000a00000040010000f000000001000000010000000020000000200000040002000000000028000000130000000100000000000000080000000b0000003c0000000100000000000000010000006801000001000000020002001800000028000000130000000300000000000000080000000500000000000000000000000000000000000000ffffffffffffff00";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn format_pods_match_pipewires_own_builder() {
        let mut pod = Pod::default();
        let object = pod.begin(TYPE_OBJECT);
        pod.u32(OBJECT_FORMAT);
        pod.u32(PARAM_ENUM_FORMAT);
        pod.prop(FORMAT_MEDIA_TYPE, 0);
        pod.id(MEDIA_TYPE_VIDEO);
        pod.prop(FORMAT_MEDIA_SUBTYPE, 0);
        pod.id(MEDIA_SUBTYPE_RAW);
        pod.prop(FORMAT_VIDEO_FORMAT, 0);
        pod.choice(CHOICE_ENUM, TYPE_ID, 4, &[&8u32.to_ne_bytes(), &8u32.to_ne_bytes(), &7u32.to_ne_bytes()]);
        pod.prop(FORMAT_VIDEO_SIZE, 0);
        pod.choice(CHOICE_RANGE, TYPE_RECTANGLE, 8, &[&pair(320, 240), &pair(1, 1), &pair(8192, 8192)]);
        pod.prop(FORMAT_VIDEO_FRAMERATE, 0);
        pod.choice(CHOICE_RANGE, TYPE_FRACTION, 8, &[&pair(60, 1), &pair(0, 1), &pair(360, 1)]);
        pod.prop(FORMAT_VIDEO_MODIFIER, PROP_MANDATORY_DONT_FIXATE);
        let implicit = 0x00ff_ffff_ffff_ffffi64.to_ne_bytes();
        pod.choice(CHOICE_ENUM, TYPE_LONG, 8, &[&0i64.to_ne_bytes(), &0i64.to_ne_bytes(), &implicit]);
        pod.end(object);
        assert_eq!(hex(pod.bytes()), REFERENCE);
    }

    #[test]
    fn the_agreed_format_and_size_are_read_back() {
        let formats: Vec<u32> = FORMATS.iter().map(|(id, _)| *id).collect();
        // An offer reads back as its defaults: the first format and the default size.
        assert_eq!(parse_format(enum_format(&formats, 60, false).bytes()), Some((8, 1920, 1080, false)));
        assert_eq!(parse_format(enum_format(&[80], 60, true).bytes()), Some((80, 1920, 1080, true)));
        let reference: Vec<u8> = (0..REFERENCE.len() / 2)
            .map(|i| u8::from_str_radix(&REFERENCE[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        assert_eq!(parse_format(&reference), Some((8, 320, 240, true)));
    }

    #[test]
    fn ten_bit_screens_become_eight_bit_bgrx() {
        // One pixel of red 1023, green 512, blue 4, in each 10-bit layout.
        let (r, g, b) = (1023u32, 512u32, 4u32);
        for (id, layout) in FORMATS {
            let Layout::Ten { red, green, blue } = layout else { continue };
            let word = (r << red) | (g << green) | (b << blue);
            let out = convert(layout, &word.to_le_bytes(), 4, 1, 1, vec![]).unwrap();
            assert_eq!(out, [1, 128, 255, 255], "format {id}");
        }
    }

    #[test]
    fn padded_rows_are_packed() {
        // 2x2 BGRx with 4 spare bytes at the end of each row.
        let src: Vec<u8> = (0..24).collect();
        let out = convert(Layout::Eight("BGRx"), &src, 12, 2, 2, vec![1; 99]).unwrap();
        assert_eq!(out, [0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 15, 16, 17, 18, 19]);
        assert!(convert(Layout::Eight("BGRx"), &src[..20], 12, 2, 2, vec![]).is_some(), "the last row needs no padding");
        // The memory comes back when the last reader lets go, and is used again.
        gst::init().unwrap();
        let used = Used::default();
        let picture = gst::Buffer::from_mut_slice(Picture(out, used.clone()));
        let reader = picture.copy();
        drop(picture);
        assert!(used.take().is_empty());
        drop(reader);
        assert_eq!(used.take().len(), 16);
        assert_eq!(convert(Layout::Eight("BGRx"), &src[..19], 12, 2, 2, vec![]), None, "a short buffer is refused");
    }

    /// A screen share stand-in: a PipeWire video source that offers only `format`.
    struct Producer {
        /// Owns the test screen's stream, kept until the test is done with it.
        _capture: PwCapture,
        node: u32,
        stop: Arc<std::sync::atomic::AtomicBool>,
        ticker: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for Producer {
        fn drop(&mut self) {
            // The ticker must be gone before the stream it pokes.
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(ticker) = self.ticker.take() {
                let _ = ticker.join();
            }
        }
    }

    struct Fill {
        stream: Ptr,
        word: u32,
    }

    const WIDTH: u32 = 64;
    const HEIGHT: u32 = 32;

    unsafe extern "C" fn fill(data: *mut c_void) {
        let fill = unsafe { &*(data as *const Fill) };
        let api = api().unwrap();
        let buffer = unsafe { (api.stream_dequeue_buffer)(fill.stream) };
        if buffer.is_null() {
            return;
        }
        unsafe {
            let plane = &mut *(*(*buffer).buffer).datas;
            if !plane.data.is_null() && plane.maxsize > 0 {
                let stride = WIDTH as usize * 4 + 16;
                let bytes = std::slice::from_raw_parts_mut(plane.data as *mut u8, stride * HEIGHT as usize);
                for row in bytes.chunks_exact_mut(stride) {
                    for px in row[..WIDTH as usize * 4].chunks_exact_mut(4) {
                        px.copy_from_slice(&fill.word.to_le_bytes());
                    }
                }
                let chunk = &mut *plane.chunk;
                (chunk.offset, chunk.size, chunk.stride, chunk.flags) = (0, (stride * HEIGHT as usize) as u32, stride as i32, 0);
            }
            (api.stream_queue_buffer)(fill.stream, buffer);
        }
    }

    static FILL_EVENTS: StreamEvents = StreamEvents {
        version: 2,
        destroy: None,
        state_changed: None,
        control_info: std::ptr::null(),
        io_changed: std::ptr::null(),
        param_changed: None,
        add_buffer: std::ptr::null(),
        remove_buffer: std::ptr::null(),
        process: Some(fill),
        drained: std::ptr::null(),
        command: std::ptr::null(),
        trigger_done: std::ptr::null(),
    };

    fn fixed_format(format: u32) -> Pod {
        let mut pod = Pod::default();
        let object = pod.begin(TYPE_OBJECT);
        pod.u32(OBJECT_FORMAT);
        pod.u32(PARAM_ENUM_FORMAT);
        pod.prop(FORMAT_MEDIA_TYPE, 0);
        pod.id(MEDIA_TYPE_VIDEO);
        pod.prop(FORMAT_MEDIA_SUBTYPE, 0);
        pod.id(MEDIA_SUBTYPE_RAW);
        pod.prop(FORMAT_VIDEO_FORMAT, 0);
        pod.id(format);
        pod.prop(FORMAT_VIDEO_SIZE, 0);
        pod.u32(8);
        pod.u32(TYPE_RECTANGLE);
        pod.0.extend_from_slice(&pair(WIDTH, HEIGHT));
        pod.prop(FORMAT_VIDEO_FRAMERATE, 0);
        pod.u32(8);
        pod.u32(TYPE_FRACTION);
        pod.0.extend_from_slice(&pair(30, 1));
        pod.end(object);
        pod
    }

    fn producer_buffers() -> Pod {
        let stride = WIDTH * 4 + 16;
        let mut pod = Pod::default();
        let object = pod.begin(TYPE_OBJECT);
        pod.u32(OBJECT_PARAM_BUFFERS);
        pod.u32(PARAM_BUFFERS);
        for (key, value) in [(1, 4), (2, 1), (3, stride * HEIGHT), (4, stride)] {
            pod.prop(key, 0);
            pod.u32(4);
            pod.u32(TYPE_INT);
            pod.u32(value);
            pod.pad();
        }
        // Shared memory, as compositors send it.
        pod.prop(BUFFERS_DATA_TYPE, 0);
        let mask: u32 = (1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD);
        pod.choice(CHOICE_FLAGS, TYPE_INT, 4, &[&mask.to_ne_bytes()]);

        pod.end(object);
        pod
    }

    impl Producer {
        fn start(format: u32, word: u32) -> Self {
            const DRIVER: u32 = 8;
            const OUTPUT: c_int = 1;
            let api = api().unwrap();
            // The stream's own events and thread come from a reader that never connects.
            let mut capture = PwCapture {
                api,
                thread_loop: unsafe { (api.thread_loop_new)(c"vmax-test-screen".as_ptr(), std::ptr::null()) },
                context: std::ptr::null_mut(),
                core: std::ptr::null_mut(),
                shared: Box::new(Shared {
                    stream: std::ptr::null_mut(),
                    linear: false,
                    agreed: Mutex::default(),
                    mailbox: Arc::default(),
                    ready: Default::default(),
                    used: Used::default(),
                }),
                _hook: Box::new(Hook { _space: [0; 6] }),
                mailbox: Arc::default(),
            };
            let lib = unsafe { Library::new("libpipewire-0.3.so.0").unwrap() };
            let node_id: unsafe extern "C" fn(Ptr) -> u32 = unsafe { *lib.get(b"pw_stream_get_node_id\0").unwrap() };
            let trigger: unsafe extern "C" fn(Ptr) -> c_int = unsafe { *lib.get(b"pw_stream_trigger_process\0").unwrap() };
            unsafe {
                (api.thread_loop_lock)(capture.thread_loop);
                capture.context = (api.context_new)((api.thread_loop_get_loop)(capture.thread_loop), std::ptr::null_mut(), 0);
                capture.core = (api.context_connect)(capture.context, std::ptr::null_mut(), 0);
                assert!(!capture.core.is_null(), "PipeWire must be running");
                let properties = (api.properties_new)(
                    c"media.class".as_ptr(),
                    c"Video/Source".as_ptr(),
                    std::ptr::null::<c_char>(),
                );
                let stream = (api.stream_new)(capture.core, c"Desklasso test screen".as_ptr(), properties);
                capture.shared.stream = stream;
                let fill = Box::leak(Box::new(Fill { stream, word }));
                (api.stream_add_listener)(stream, &mut *capture._hook, &FILL_EVENTS, fill as *mut Fill as Ptr);
                let (format, buffers) = (fixed_format(format), producer_buffers());
                let params = [format.bytes().as_ptr() as *const c_void, buffers.bytes().as_ptr() as *const c_void];
                // As PipeWire's own video-src example: PipeWire gives the memory.
                let flags = DRIVER | STREAM_MAP_BUFFERS;
                assert!((api.stream_connect)(stream, OUTPUT, u32::MAX, flags, params.as_ptr(), 2) >= 0);
                (api.thread_loop_unlock)(capture.thread_loop);
                (api.thread_loop_start)(capture.thread_loop);
            }
            let mut node = u32::MAX;
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(20));
                unsafe {
                    (api.thread_loop_lock)(capture.thread_loop);
                    node = node_id(capture.shared.stream);
                    (api.thread_loop_unlock)(capture.thread_loop);
                }
                if node != u32::MAX {
                    break;
                }
            }
            assert_ne!(node, u32::MAX, "the test screen got no node");
            // A driver sends pictures when told to, like a compositor on each new frame.
            let (stream, thread_loop) = (capture.shared.stream as usize, capture.thread_loop as usize);
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stopped = stop.clone();
            let ticker = std::thread::spawn(move || {
                while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(33));
                    unsafe {
                        (api.thread_loop_lock)(thread_loop as Ptr);
                        trigger(stream as Ptr);
                        (api.thread_loop_unlock)(thread_loop as Ptr);
                    }
                }
            });
            std::mem::forget(lib);
            Self { _capture: capture, node, stop, ticker: Some(ticker) }
        }
    }

    /// Needs a running PipeWire and session manager (`--ignored`); CI starts both.
    /// A 10-bit screen is what Hyprland and niri share with `bitdepth 10`, which GStreamer's
    /// pipewiresrc gives up on with "no more input formats".
    #[test]
    #[ignore]
    fn pipewire_screens_in_any_rgb_format_are_read() {
        gst::init().unwrap();
        // One colour, red 1023, green 512, blue 4 (8-bit: 255, 128, 1), in every layout offered.
        for (format, layout) in FORMATS {
            let word = match layout {
                Layout::Ten { red, green, blue } => (1023 << red) | (512 << green) | (4 << blue),
                Layout::Eight(name) => {
                    let at = |c: char| name.find(c).unwrap() as u32 * 8;
                    let mut word = (255 << at('R')) | (128 << at('G')) | (1 << at('B'));
                    if let Some(spare) = name.find(['x', 'A']) {
                        word |= 255 << (spare as u32 * 8);
                    }
                    word
                }
            };
            let (name, want) = match layout {
                Layout::Eight(name) => {
                    let at = |c: char| name.find(c).unwrap();
                    let mut px = [0u8; 4];
                    (px[at('R')], px[at('G')], px[at('B')]) = (255, 128, 1);
                    px[name.find(['x', 'A']).unwrap()] = 255;
                    (name.to_string(), px)
                }
                Layout::Ten { .. } => (format!("10-bit {format}"), [1, 128, 255, 255]),
            };
            let producer = Producer::start(format, word);
            let capture = PwCapture::start(None, producer.node, 30, false).unwrap();
            let sample = capture.wait(Instant::now() + Duration::from_secs(5)).expect("a picture");
            let caps = sample.caps().unwrap().structure(0).unwrap().to_owned();
            assert_eq!(caps.get::<i32>("width").unwrap(), WIDTH as i32, "{name}");
            assert_eq!(caps.get::<i32>("height").unwrap(), HEIGHT as i32, "{name}");
            let expected = match layout {
                Layout::Eight(name) => name,
                Layout::Ten { .. } => "BGRx",
            };
            assert_eq!(caps.get::<&str>("format").unwrap(), expected, "{name}");
            let buffer = sample.buffer().unwrap().map_readable().unwrap();
            assert_eq!(buffer.len(), (WIDTH * HEIGHT * 4) as usize, "{name}: rows are packed");
            assert_eq!(&buffer[..4], &want, "{name}: the colour survives");
            assert_eq!(&buffer[buffer.len() - 4..], &want, "{name}: down to the last pixel");
            println!("{name}: Desklasso read it as {}", capture.format());
            drop(capture);
            drop(producer);
        }
    }
}
