// SPDX-License-Identifier: MIT OR Apache-2.0

//! Error types for cuvid and NVENC calls.
//!
//! Callers map these into their own domain errors; nothing here panics,
//! and **a `Drop` impl built on this crate should never `.expect()` on
//! teardown failures** — log and continue, because aborting in `Drop` is
//! the anti-pattern this crate deliberately avoids.

use mini_cuda::CUresult;

use crate::nvenc_sys::NVENCSTATUS;

// ============================================================================
// cuvid
// ============================================================================

/// A cuvid entry point returned a non-success [`CUresult`]. `call` names the
/// entry point (static, no allocation on the error path).
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("{call} failed (CUresult = {code:?})")]
pub struct CuvidError {
    /// The raw driver result code (mini-cuda's shared `CUresult`).
    pub code: CUresult,
    /// The cuvid entry point that failed (e.g. `"cuvidCreateDecoder"`).
    pub call: &'static str,
}

// ============================================================================
// NVENC
// ============================================================================

/// Safe mirror of the non-success [`NVENCSTATUS`] codes (26 variants at SDK
/// 13.1) plus a lossless catch-all for codes newer than this declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NvencStatusCode {
    NoEncodeDevice,
    UnsupportedDevice,
    InvalidEncoderDevice,
    InvalidDevice,
    DeviceNotExist,
    InvalidPtr,
    InvalidEvent,
    InvalidParam,
    InvalidCall,
    /// At session open this usually means the GeForce concurrent-session cap
    /// (driver-dependent: 8 on R550, 12 since 591.44) — retry with backoff.
    OutOfMemory,
    EncoderNotInitialized,
    UnsupportedParam,
    /// Transient: non-blocking `nvEncLockBitstream` would block.
    LockBusy,
    NotEnoughBuffer,
    /// The version-negotiation signal: wrong struct/API version for this
    /// driver — try the next ladder rung.
    InvalidVersion,
    MapFailed,
    /// Transient: the encoder is buffering for reordering — keep feeding;
    /// do **not** lock the bitstream yet.
    NeedMoreInput,
    /// Transient: HW encoder busy — retry after a few milliseconds.
    EncoderBusy,
    EventNotRegistered,
    Generic,
    IncompatibleClientKey,
    Unimplemented,
    /// `nvEncRegisterResource` failure — error 23. Registering a bare
    /// CUDA-VMM virtual address lands here; register CUDA-imported external
    /// memory instead.
    ResourceRegisterFailed,
    ResourceNotRegistered,
    ResourceNotMapped,
    /// AV1 `nvEncRestoreEncoderState` needs an extra output buffer.
    NeedMoreOutput,
    /// A status code newer than this declaration's SDK vintage.
    Unrecognized(u32),
}

impl NvencStatusCode {
    /// Classify a raw status. `NV_ENC_SUCCESS` maps to `Ok(())`.
    pub fn from_raw(status: NVENCSTATUS) -> Result<(), Self> {
        Err(match status {
            NVENCSTATUS::SUCCESS => return Ok(()),
            NVENCSTATUS::ERR_NO_ENCODE_DEVICE => Self::NoEncodeDevice,
            NVENCSTATUS::ERR_UNSUPPORTED_DEVICE => Self::UnsupportedDevice,
            NVENCSTATUS::ERR_INVALID_ENCODERDEVICE => Self::InvalidEncoderDevice,
            NVENCSTATUS::ERR_INVALID_DEVICE => Self::InvalidDevice,
            NVENCSTATUS::ERR_DEVICE_NOT_EXIST => Self::DeviceNotExist,
            NVENCSTATUS::ERR_INVALID_PTR => Self::InvalidPtr,
            NVENCSTATUS::ERR_INVALID_EVENT => Self::InvalidEvent,
            NVENCSTATUS::ERR_INVALID_PARAM => Self::InvalidParam,
            NVENCSTATUS::ERR_INVALID_CALL => Self::InvalidCall,
            NVENCSTATUS::ERR_OUT_OF_MEMORY => Self::OutOfMemory,
            NVENCSTATUS::ERR_ENCODER_NOT_INITIALIZED => Self::EncoderNotInitialized,
            NVENCSTATUS::ERR_UNSUPPORTED_PARAM => Self::UnsupportedParam,
            NVENCSTATUS::ERR_LOCK_BUSY => Self::LockBusy,
            NVENCSTATUS::ERR_NOT_ENOUGH_BUFFER => Self::NotEnoughBuffer,
            NVENCSTATUS::ERR_INVALID_VERSION => Self::InvalidVersion,
            NVENCSTATUS::ERR_MAP_FAILED => Self::MapFailed,
            NVENCSTATUS::ERR_NEED_MORE_INPUT => Self::NeedMoreInput,
            NVENCSTATUS::ERR_ENCODER_BUSY => Self::EncoderBusy,
            NVENCSTATUS::ERR_EVENT_NOT_REGISTERD => Self::EventNotRegistered,
            NVENCSTATUS::ERR_GENERIC => Self::Generic,
            NVENCSTATUS::ERR_INCOMPATIBLE_CLIENT_KEY => Self::IncompatibleClientKey,
            NVENCSTATUS::ERR_UNIMPLEMENTED => Self::Unimplemented,
            NVENCSTATUS::ERR_RESOURCE_REGISTER_FAILED => Self::ResourceRegisterFailed,
            NVENCSTATUS::ERR_RESOURCE_NOT_REGISTERED => Self::ResourceNotRegistered,
            NVENCSTATUS::ERR_RESOURCE_NOT_MAPPED => Self::ResourceNotMapped,
            NVENCSTATUS::ERR_NEED_MORE_OUTPUT => Self::NeedMoreOutput,
            NVENCSTATUS(other) => Self::Unrecognized(other as u32),
        })
    }

    /// Whether the code is a routine flow-control / retry signal rather
    /// than a failure: `NeedMoreInput` (reorder queue filling),
    /// `EncoderBusy` and `LockBusy` (retry after a few milliseconds).
    #[inline]
    pub fn is_transient(self) -> bool {
        matches!(self, Self::NeedMoreInput | Self::EncoderBusy | Self::LockBusy)
    }
}

/// An NVENC entry point returned a non-success status.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
#[error("nvenc: {status:?}{}", detail.as_deref().map(|d| format!(" — {d}")).unwrap_or_default())]
pub struct NvencError {
    pub status: NvencStatusCode,
    /// `nvEncGetLastErrorString` capture — fetched lazily by the caller
    /// (skip it for hot recoverable codes; it allocates).
    pub detail: Option<String>,
}

impl NvencError {
    /// New error without a driver detail string.
    pub fn new(status: NvencStatusCode) -> Self {
        Self { status, detail: None }
    }

    /// See [`NvencStatusCode::is_transient`].
    #[inline]
    pub fn is_transient(&self) -> bool {
        self.status.is_transient()
    }
}
