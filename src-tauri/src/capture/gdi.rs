// Screen capture through GDI, for graphics drivers that refuse Desktop Duplication:
// drivers from before Windows 8 (the GeForce 200 series' last driver, for one),
// Microsoft's basic display driver and broken installs. Slower, but it works on any card.
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HALFTONE,
    HBITMAP, HDC, HGDIOBJ, ROP_CODE, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx,
    SetStretchBltMode, StretchBlt,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HICON, ICONINFO,
};

pub(crate) struct ScreenGrab {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    /// The display's place on the desktop, in physical pixels.
    bounds: RECT,
    width: u32,
    height: u32,
    /// The last picture, to tell a still desktop from a changed one.
    last: Vec<u8>,
}

// The DCs and bitmap are used from one thread at a time, behind the capturer.
unsafe impl Send for ScreenGrab {}

impl ScreenGrab {
    /// Grabs `bounds` of the desktop scaled to `width` x `height`.
    pub(crate) fn new(bounds: RECT, width: u32, height: u32) -> Result<Self, String> {
        dpi_aware();
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err("GetDC for the screen failed".into());
            }
            let memory = CreateCompatibleDC(Some(screen));
            if memory.is_invalid() {
                ReleaseDC(None, screen);
                return Err("CreateCompatibleDC failed".into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    // Negative: rows run top to bottom, as textures do.
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) if !bits.is_null() => bitmap,
                result => {
                    if let Ok(bitmap) = result {
                        let _ = DeleteObject(bitmap.into());
                    }
                    let _ = DeleteDC(memory);
                    ReleaseDC(None, screen);
                    return Err("CreateDIBSection failed".into());
                }
            };
            let previous = SelectObject(memory, bitmap.into());
            SetStretchBltMode(memory, HALFTONE);
            let _ = SetBrushOrgEx(memory, 0, 0, None);
            Ok(Self {
                screen,
                memory,
                bitmap,
                previous,
                bits: bits.cast(),
                bounds,
                width,
                height,
                last: Vec::new(),
            })
        }
    }

    /// Copies the screen, with the pointer when `pointer` is set. Returns
    /// whether the picture differs from the last one.
    pub(crate) fn grab(&mut self, pointer: bool) -> Result<bool, String> {
        dpi_aware();
        let RECT { left, top, right, bottom } = self.bounds;
        let (src_w, src_h) = (right - left, bottom - top);
        let (w, h) = (self.width as i32, self.height as i32);
        let rop = ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
        unsafe {
            let copied = if (src_w, src_h) == (w, h) {
                BitBlt(self.memory, 0, 0, w, h, Some(self.screen), left, top, rop).is_ok()
            } else {
                StretchBlt(self.memory, 0, 0, w, h, Some(self.screen), left, top, src_w, src_h, rop).as_bool()
            };
            if !copied {
                return Err("Windows refused to copy the screen".into());
            }
            if pointer {
                self.draw_pointer(src_w, src_h);
            }
            let _ = GdiFlush();
        }
        let len = self.width as usize * self.height as usize * 4;
        // SAFETY: the DIB section holds width * height 32-bit pixels while self lives,
        // and nothing writes to it before this slice's last use below.
        let pixels = unsafe { std::slice::from_raw_parts(self.bits, len) };
        let changed = self.last.as_slice() != pixels;
        if changed {
            self.last.clear();
            self.last.extend_from_slice(pixels);
        }
        Ok(changed)
    }

    /// Hands over the last picture, as BGRA.
    pub(crate) fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.last)
    }

    unsafe fn draw_pointer(&self, src_w: i32, src_h: i32) {
        let mut cursor = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if unsafe { GetCursorInfo(&mut cursor) }.is_err() || cursor.flags.0 & CURSOR_SHOWING.0 == 0 || cursor.hCursor.is_invalid() {
            return;
        }
        let icon = HICON(cursor.hCursor.0);
        let mut info = ICONINFO::default();
        let hotspot = if unsafe { GetIconInfo(icon, &mut info) }.is_ok() {
            for bitmap in [info.hbmMask, info.hbmColor] {
                if !bitmap.is_invalid() {
                    let _ = unsafe { DeleteObject(bitmap.into()) };
                }
            }
            (info.xHotspot as i32, info.yHotspot as i32)
        } else {
            (0, 0)
        };
        let (x, y) = pointer_spot(
            (cursor.ptScreenPos.x - self.bounds.left, cursor.ptScreenPos.y - self.bounds.top),
            hotspot,
            (src_w, src_h),
            (self.width as i32, self.height as i32),
        );
        let _ = unsafe { DrawIconEx(self.memory, x, y, icon, 0, 0, 0, None, DI_NORMAL) };
    }

    /// The last grabbed picture, BGRA rows of `width * 4` bytes.
    pub(crate) fn pixels(&self) -> &[u8] {
        // SAFETY: the DIB section holds width * height 32-bit pixels while self lives.
        unsafe { std::slice::from_raw_parts(self.bits, self.width as usize * self.height as usize * 4) }
    }

    pub(crate) fn pitch(&self) -> u32 {
        self.width * 4
    }
}

impl Drop for ScreenGrab {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}

/// GDI coordinates follow the calling thread's DPI awareness, and capture runs on its own thread.
fn dpi_aware() {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Where the pointer's corner goes in the scaled picture: its tip scales with
/// the picture, the image keeps its size.
fn pointer_spot(position: (i32, i32), hotspot: (i32, i32), source: (i32, i32), target: (i32, i32)) -> (i32, i32) {
    let scale = |at: i32, from: i32, to: i32| (i64::from(at) * i64::from(to) / i64::from(from.max(1))) as i32;
    (
        scale(position.0, source.0, target.0) - hotspot.0,
        scale(position.1, source.1, target.1) - hotspot.1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_tip_lands_where_it_is_on_the_scaled_screen() {
        assert_eq!(pointer_spot((960, 540), (0, 0), (1920, 1080), (1280, 720)), (640, 360));
        assert_eq!(pointer_spot((100, 50), (4, 2), (1920, 1080), (1920, 1080)), (96, 48));
        assert_eq!(pointer_spot((0, 0), (0, 0), (0, 0), (1280, 720)), (0, 0));
    }

    #[test]
    fn the_screen_can_be_grabbed_through_gdi() {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        dpi_aware();
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let bounds = RECT { left: 0, top: 0, right: w, bottom: h };
        let mut grab = match ScreenGrab::new(bounds, 640, 360) {
            Ok(grab) => grab,
            Err(error) => panic!("GDI capture could not start: {error}"),
        };
        assert!(grab.grab(true).expect("first grab"), "the first picture is always new");
        assert_eq!(grab.pixels().len(), 640 * 360 * 4);
        assert_eq!(grab.pitch(), 640 * 4);
    }
}
