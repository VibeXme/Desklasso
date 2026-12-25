//! Wire protocol shared between `Desklasso.exe` and the optional `DesklassoService.exe`
//! secure-desktop helper over `\\.\pipe\VmaXSecureDesktop`.
//!
//! Kept free of third-party dependencies so `vmax-service.exe` stays small and
//! links only `std` + the Windows API.

#![allow(dead_code)]

use std::io::{self, Read, Write};

pub const PIPE_NAME: &str = r"\\.\pipe\VmaXSecureDesktop";
pub const SERVICE_NAME: &str = "DesklassoService";
/// Its names up to 8.1. The app keeps using such a service until the new one is installed.
pub const OLD_SERVICE_NAME: &str = "VmaXService";
/// The program's folder in Program Files, and its file: this version's, then the old one.
pub const SERVICE_FILES: [(&str, &str); 2] = [("Desklasso", "DesklassoService.exe"), ("VmaX", "VmaXService.exe")];
pub const PROTO_VERSION: u32 = 1;
pub const MAX_FRAME_WIDTH: u32 = 4096;
pub const MAX_FRAME_HEIGHT: u32 = 2160;
pub const MAX_FRAME_BYTES: usize = (MAX_FRAME_WIDTH as usize) * (MAX_FRAME_HEIGHT as usize) * 4;
pub const MAX_PACKET_BYTES: usize = MAX_FRAME_BYTES + 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WireInputEvent {
    MouseMoveRel { dx: i32, dy: i32 },
    MouseMoveAbs { x_norm: f32, y_norm: f32 },
    TouchPointer { x_norm: f32, y_norm: f32, action: u8, tap_id: u32 },
    Unicode { codepoint: u32 },
    MouseButton { button: u8, pressed: bool },
    MouseWheel { delta_x: i16, delta_y: i16 },
    Key { scan_code: u32, pressed: bool, modifiers: u8 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PipeRequest {
    Status,
    Capture {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        dst_w: u32,
        dst_h: u32,
        draw_cursor: bool,
    },
    InjectInput {
        bounds: Option<[i32; 4]>,
        event: WireInputEvent,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PipeResponse {
    Status {
        protocol_version: u32,
        secure_desktop: bool,
        desktop_name: String,
    },
    Frame {
        width: u32,
        height: u32,
        secure_desktop: bool,
        changed: bool,
        pixels: Vec<u8>,
    },
    InputAck {
        ok: bool,
        secure_desktop: bool,
    },
    Error(String),
}

const REQ_STATUS: u8 = 0x01;
const REQ_CAPTURE: u8 = 0x02;
const REQ_INPUT: u8 = 0x03;

const RESP_STATUS: u8 = 0x81;
const RESP_FRAME: u8 = 0x82;
const RESP_INPUT_ACK: u8 = 0x83;
const RESP_ERROR: u8 = 0xFF;

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(len).ok_or("Packet overflow")?;
        if end > self.bytes.len() {
            return Err("Truncated pipe packet".into());
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    fn i16(&mut self) -> Result<i16, String> {
        let b: [u8; 2] = self.take(2)?.try_into().map_err(|_| "Bad i16")?;
        Ok(i16::from_le_bytes(b))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| "Bad u32")?;
        Ok(u32::from_le_bytes(b))
    }

    fn i32(&mut self) -> Result<i32, String> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| "Bad i32")?;
        Ok(i32::from_le_bytes(b))
    }

    fn f32(&mut self) -> Result<f32, String> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| "Bad f32")?;
        Ok(f32::from_le_bytes(b))
    }

    fn string(&mut self, max_len: usize) -> Result<String, String> {
        let len = self.u32()? as usize;
        if len > max_len {
            return Err("Pipe string exceeds limit".into());
        }
        let bytes = self.take(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn push_string(out: &mut Vec<u8>, value: &str, max_len: usize) {
    let bytes = value.as_bytes();
    let len = bytes.len().min(max_len);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(&bytes[..len]);
}

impl PipeRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        match self {
            Self::Status => out.push(REQ_STATUS),
            Self::Capture {
                left,
                top,
                right,
                bottom,
                dst_w,
                dst_h,
                draw_cursor,
            } => {
                out.push(REQ_CAPTURE);
                out.extend_from_slice(&left.to_le_bytes());
                out.extend_from_slice(&top.to_le_bytes());
                out.extend_from_slice(&right.to_le_bytes());
                out.extend_from_slice(&bottom.to_le_bytes());
                out.extend_from_slice(&dst_w.to_le_bytes());
                out.extend_from_slice(&dst_h.to_le_bytes());
                out.push(u8::from(*draw_cursor));
            }
            Self::InjectInput { bounds, event } => {
                out.push(REQ_INPUT);
                match bounds {
                    Some([l, t, r, b]) => {
                        out.push(1);
                        out.extend_from_slice(&l.to_le_bytes());
                        out.extend_from_slice(&t.to_le_bytes());
                        out.extend_from_slice(&r.to_le_bytes());
                        out.extend_from_slice(&b.to_le_bytes());
                    }
                    None => out.push(0),
                }
                match *event {
                    WireInputEvent::MouseMoveRel { dx, dy } => {
                        out.push(1);
                        out.extend_from_slice(&dx.to_le_bytes());
                        out.extend_from_slice(&dy.to_le_bytes());
                    }
                    WireInputEvent::MouseMoveAbs { x_norm, y_norm } => {
                        out.push(2);
                        out.extend_from_slice(&x_norm.to_le_bytes());
                        out.extend_from_slice(&y_norm.to_le_bytes());
                    }
                    WireInputEvent::TouchPointer {
                        x_norm,
                        y_norm,
                        action,
                        tap_id,
                    } => {
                        out.push(3);
                        out.extend_from_slice(&x_norm.to_le_bytes());
                        out.extend_from_slice(&y_norm.to_le_bytes());
                        out.push(action);
                        out.extend_from_slice(&tap_id.to_le_bytes());
                    }
                    WireInputEvent::Unicode { codepoint } => {
                        out.push(4);
                        out.extend_from_slice(&codepoint.to_le_bytes());
                    }
                    WireInputEvent::MouseButton { button, pressed } => {
                        out.push(5);
                        out.push(button);
                        out.push(u8::from(pressed));
                    }
                    WireInputEvent::MouseWheel { delta_x, delta_y } => {
                        out.push(6);
                        out.extend_from_slice(&delta_x.to_le_bytes());
                        out.extend_from_slice(&delta_y.to_le_bytes());
                    }
                    WireInputEvent::Key {
                        scan_code,
                        pressed,
                        modifiers,
                    } => {
                        out.push(7);
                        out.extend_from_slice(&scan_code.to_le_bytes());
                        out.push(u8::from(pressed));
                        out.push(modifiers);
                    }
                }
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut c = Cursor::new(bytes);
        match c.u8()? {
            REQ_STATUS => Ok(Self::Status),
            REQ_CAPTURE => {
                let left = c.i32()?;
                let top = c.i32()?;
                let right = c.i32()?;
                let bottom = c.i32()?;
                let dst_w = c.u32()?;
                let dst_h = c.u32()?;
                let draw_cursor = c.bool()?;
                if dst_w == 0
                    || dst_h == 0
                    || dst_w > MAX_FRAME_WIDTH
                    || dst_h > MAX_FRAME_HEIGHT
                    || right <= left
                    || bottom <= top
                {
                    return Err("Invalid capture geometry".into());
                }
                Ok(Self::Capture {
                    left,
                    top,
                    right,
                    bottom,
                    dst_w,
                    dst_h,
                    draw_cursor,
                })
            }
            REQ_INPUT => {
                let bounds = if c.bool()? {
                    Some([c.i32()?, c.i32()?, c.i32()?, c.i32()?])
                } else {
                    None
                };
                let event = match c.u8()? {
                    1 => WireInputEvent::MouseMoveRel {
                        dx: c.i32()?,
                        dy: c.i32()?,
                    },
                    2 => WireInputEvent::MouseMoveAbs {
                        x_norm: c.f32()?,
                        y_norm: c.f32()?,
                    },
                    3 => WireInputEvent::TouchPointer {
                        x_norm: c.f32()?,
                        y_norm: c.f32()?,
                        action: c.u8()?,
                        tap_id: c.u32()?,
                    },
                    4 => WireInputEvent::Unicode {
                        codepoint: c.u32()?,
                    },
                    5 => WireInputEvent::MouseButton {
                        button: c.u8()?,
                        pressed: c.bool()?,
                    },
                    6 => WireInputEvent::MouseWheel {
                        delta_x: c.i16()?,
                        delta_y: c.i16()?,
                    },
                    7 => WireInputEvent::Key {
                        scan_code: c.u32()?,
                        pressed: c.bool()?,
                        modifiers: c.u8()?,
                    },
                    _ => return Err("Unknown pipe input event".into()),
                };
                Ok(Self::InjectInput { bounds, event })
            }
            _ => Err("Unknown pipe request opcode".into()),
        }
    }
}

impl PipeResponse {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Status {
                protocol_version,
                secure_desktop,
                desktop_name,
            } => {
                out.push(RESP_STATUS);
                out.extend_from_slice(&protocol_version.to_le_bytes());
                out.push(u8::from(*secure_desktop));
                push_string(&mut out, desktop_name, 128);
            }
            Self::Frame {
                width,
                height,
                secure_desktop,
                changed,
                pixels,
            } => {
                out.reserve(16 + pixels.len());
                out.push(RESP_FRAME);
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
                out.push(u8::from(*secure_desktop));
                out.push(u8::from(*changed));
                out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
                out.extend_from_slice(pixels);
            }
            Self::InputAck { ok, secure_desktop } => {
                out.push(RESP_INPUT_ACK);
                out.push(u8::from(*ok));
                out.push(u8::from(*secure_desktop));
            }
            Self::Error(msg) => {
                out.push(RESP_ERROR);
                push_string(&mut out, msg, 1024);
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut c = Cursor::new(bytes);
        match c.u8()? {
            RESP_STATUS => Ok(Self::Status {
                protocol_version: c.u32()?,
                secure_desktop: c.bool()?,
                desktop_name: c.string(128)?,
            }),
            RESP_FRAME => {
                let width = c.u32()?;
                let height = c.u32()?;
                let secure_desktop = c.bool()?;
                let changed = c.bool()?;
                let len = c.u32()? as usize;
                if width == 0
                    || height == 0
                    || width > MAX_FRAME_WIDTH
                    || height > MAX_FRAME_HEIGHT
                    || len > MAX_FRAME_BYTES
                {
                    return Err("Frame dimensions exceed bounds".into());
                }
                let expected = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or("Frame pixel size overflow")?;
                if changed && len != expected {
                    return Err("Changed frame byte length mismatch".into());
                }
                let pixels = c.take(len)?.to_vec();
                Ok(Self::Frame {
                    width,
                    height,
                    secure_desktop,
                    changed,
                    pixels,
                })
            }
            RESP_INPUT_ACK => Ok(Self::InputAck {
                ok: c.bool()?,
                secure_desktop: c.bool()?,
            }),
            RESP_ERROR => Ok(Self::Error(c.string(1024)?)),
            _ => Err("Unknown pipe response opcode".into()),
        }
    }
}

pub fn write_packet(stream: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_PACKET_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Pipe packet exceeds max size",
        ));
    }
    let len = payload.len() as u32;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(payload)?;
    stream.flush()
}

pub fn read_packet(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_PACKET_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Pipe packet length out of bounds",
        ));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_response_round_trip() {
        let requests = [
            PipeRequest::Status,
            PipeRequest::Capture {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080,
                dst_w: 1920,
                dst_h: 1080,
                draw_cursor: true,
            },
            PipeRequest::InjectInput {
                bounds: Some([0, 0, 2560, 1440]),
                event: WireInputEvent::MouseMoveRel { dx: -12, dy: 8 },
            },
            PipeRequest::InjectInput {
                bounds: Some([0, 0, 2560, 1440]),
                event: WireInputEvent::MouseMoveAbs {
                    x_norm: 0.5,
                    y_norm: 0.75,
                },
            },
            PipeRequest::InjectInput {
                bounds: None,
                event: WireInputEvent::TouchPointer {
                    x_norm: 0.25,
                    y_norm: 0.5,
                    action: 1,
                    tap_id: 7,
                },
            },
            PipeRequest::InjectInput {
                bounds: None,
                event: WireInputEvent::Unicode { codepoint: 0x0041 },
            },
            PipeRequest::InjectInput {
                bounds: None,
                event: WireInputEvent::MouseButton {
                    button: 2,
                    pressed: true,
                },
            },
            PipeRequest::InjectInput {
                bounds: None,
                event: WireInputEvent::MouseWheel {
                    delta_x: -120,
                    delta_y: 240,
                },
            },
            PipeRequest::InjectInput {
                bounds: None,
                event: WireInputEvent::Key {
                    scan_code: 0xE048,
                    pressed: true,
                    modifiers: 2,
                },
            },
        ];
        for req in requests {
            let mut wire = Vec::new();
            write_packet(&mut wire, &req.encode()).unwrap();
            let raw = read_packet(&mut wire.as_slice()).unwrap();
            assert_eq!(PipeRequest::decode(&raw).unwrap(), req);
        }

        let responses = [
            PipeResponse::Status {
                protocol_version: PROTO_VERSION,
                secure_desktop: true,
                desktop_name: "Winlogon".into(),
            },
            PipeResponse::Frame {
                width: 2,
                height: 2,
                secure_desktop: true,
                changed: true,
                pixels: vec![0xAA; 16],
            },
            PipeResponse::Frame {
                width: 2,
                height: 2,
                secure_desktop: true,
                changed: false,
                pixels: vec![],
            },
            PipeResponse::InputAck {
                ok: true,
                secure_desktop: false,
            },
            PipeResponse::Error("denied".into()),
        ];
        for resp in responses {
            let mut wire = Vec::new();
            write_packet(&mut wire, &resp.encode()).unwrap();
            let raw = read_packet(&mut wire.as_slice()).unwrap();
            assert_eq!(PipeResponse::decode(&raw).unwrap(), resp);
        }
    }

    #[test]
    fn oversized_or_invalid_frames_are_rejected() {
        let bad_capture = PipeRequest::Capture {
            left: 100,
            top: 0,
            right: 50,
            bottom: 100,
            dst_w: 100,
            dst_h: 100,
            draw_cursor: false,
        };
        assert!(PipeRequest::decode(&bad_capture.encode()).is_err());

        let bad_frame = PipeResponse::Frame {
            width: 100,
            height: 100,
            secure_desktop: true,
            changed: true,
            pixels: vec![1, 2, 3],
        };
        assert!(PipeResponse::decode(&bad_frame.encode()).is_err());

        let oversized_len = ((MAX_PACKET_BYTES as u32) + 1).to_le_bytes();
        assert!(read_packet(&mut oversized_len.as_slice()).is_err());
    }
}
