// SPDX-License-Identifier: MIT OR Apache-2.0

//! Runtime loader tables for nvcuvid (decode) and nvEncodeAPI (encode).
//!
//! The same pattern as `mini-cuda`'s driver-API table: each table is a
//! process-wide `OnceLock<Option<T>>` resolved at most once — a missing
//! driver is a routine "backend unavailable" (cached, never retried, no
//! panics). The two tables fail **independently**: decode-only and
//! encode-only driver installs exist (Debian splits the packages), so a
//! missing `libnvidia-encode.so.1` must not take NVDEC down with it.
//!
//! Exact sonames only — the driver installs `nvcuvid.dll` /
//! `libnvcuvid.so.1` and `nvEncodeAPI64.dll` / `libnvidia-encode.so.1`
//! under those names; a search cascade is a toolkit-library concern that
//! does not apply here, and a bare-`.so` fallback would only ever match
//! devel-package symlinks.

use std::os::raw::c_void;
use std::sync::OnceLock;

use mini_cuda::dl;

use crate::cuvid_sys::*;
use crate::nvenc_sys::*;
use crate::nvenc_ver::{API_VERSION_LADDER, NvencApiVersion};

/// A driver library (or a required symbol / the NVENC instance handshake)
/// is unavailable. Dispatch layers treat this as "backend unavailable" and
/// fall through — it is not a runtime error. The precise reason (missing
/// library vs missing symbol vs too-old driver) is logged at first probe.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("{lib} unavailable — NVIDIA driver not present, too old, or incomplete")]
pub struct DriverUnavailable {
    /// The library the table dlopens (`"nvcuvid"` / `"nvEncodeAPI"`).
    pub lib: &'static str,
}

// ============================================================================
// CuvidApi — nvcuvid.dll / libnvcuvid.so.1
// ============================================================================

/// nvcuvid entry-point table. Resolved once per process via
/// [`try_init_cuvid`]; every NVDEC codepath consults this static.
///
/// All 15 symbols are **eager** — absence of any one fails the whole table
/// (they have shipped together since well below this crate's R520 driver
/// floor, so a missing symbol is indistinguishable from "no NVDEC driver").
/// The map/unmap entries resolve the `…64` names **only** — the unsuffixed
/// exports are the 32-bit ABI. The legacy `cuvidCreateVideoSource*` family
/// (built-in demuxer) is never declared or resolved.
pub struct CuvidApi {
    _lib: dl::Library,

    // Caps + decoder lifecycle.
    pub cuvidGetDecoderCaps: dl::Symbol<tcuvidGetDecoderCaps>,
    pub cuvidCreateDecoder: dl::Symbol<tcuvidCreateDecoder>,
    pub cuvidDestroyDecoder: dl::Symbol<tcuvidDestroyDecoder>,
    pub cuvidDecodePicture: dl::Symbol<tcuvidDecodePicture>,
    pub cuvidGetDecodeStatus: dl::Symbol<tcuvidGetDecodeStatus>,
    pub cuvidReconfigureDecoder: dl::Symbol<tcuvidReconfigureDecoder>,

    // Zero-copy output map/unmap (64-bit entry points).
    pub cuvidMapVideoFrame64: dl::Symbol<tcuvidMapVideoFrame64>,
    pub cuvidUnmapVideoFrame64: dl::Symbol<tcuvidUnmapVideoFrame64>,

    // Context lock (only needed for PreferCUDA decoders; resolved eagerly
    // because every driver ships them and the table stays complete).
    pub cuvidCtxLockCreate: dl::Symbol<tcuvidCtxLockCreate>,
    pub cuvidCtxLockDestroy: dl::Symbol<tcuvidCtxLockDestroy>,
    pub cuvidCtxLock: dl::Symbol<tcuvidCtxLock>,
    pub cuvidCtxUnlock: dl::Symbol<tcuvidCtxUnlock>,

    // Parser.
    pub cuvidCreateVideoParser: dl::Symbol<tcuvidCreateVideoParser>,
    pub cuvidParseVideoData: dl::Symbol<tcuvidParseVideoData>,
    pub cuvidDestroyVideoParser: dl::Symbol<tcuvidDestroyVideoParser>,
}

impl core::fmt::Debug for CuvidApi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CuvidApi").finish_non_exhaustive()
    }
}

impl CuvidApi {
    /// dlopen nvcuvid (Windows: `nvcuvid.dll`; everywhere else:
    /// `libnvcuvid.so.1`) and resolve every entry point. Returns `Err` if
    /// the library is missing OR any symbol is absent.
    unsafe fn new() -> Result<Self, libloading::Error> {
        unsafe {
            let lib_name = if cfg!(target_os = "windows") { "nvcuvid.dll" } else { "libnvcuvid.so.1" };
            let lib = dl::Library::new(lib_name)?;

            Ok(Self {
                cuvidGetDecoderCaps: lib.get(b"cuvidGetDecoderCaps")?,
                cuvidCreateDecoder: lib.get(b"cuvidCreateDecoder")?,
                cuvidDestroyDecoder: lib.get(b"cuvidDestroyDecoder")?,
                cuvidDecodePicture: lib.get(b"cuvidDecodePicture")?,
                cuvidGetDecodeStatus: lib.get(b"cuvidGetDecodeStatus")?,
                cuvidReconfigureDecoder: lib.get(b"cuvidReconfigureDecoder")?,
                // ONLY the `…64` names — bare names are the 32-bit ABI.
                cuvidMapVideoFrame64: lib.get(b"cuvidMapVideoFrame64")?,
                cuvidUnmapVideoFrame64: lib.get(b"cuvidUnmapVideoFrame64")?,
                cuvidCtxLockCreate: lib.get(b"cuvidCtxLockCreate")?,
                cuvidCtxLockDestroy: lib.get(b"cuvidCtxLockDestroy")?,
                cuvidCtxLock: lib.get(b"cuvidCtxLock")?,
                cuvidCtxUnlock: lib.get(b"cuvidCtxUnlock")?,
                cuvidCreateVideoParser: lib.get(b"cuvidCreateVideoParser")?,
                cuvidParseVideoData: lib.get(b"cuvidParseVideoData")?,
                cuvidDestroyVideoParser: lib.get(b"cuvidDestroyVideoParser")?,

                _lib: lib,
            })
        }
    }
}

// SAFETY: every symbol here is a pure-C function with thread-safe
// semantics (nvcuvid serializes internally per decoder/parser object; the
// caller provides per-object exclusivity), and the table is never mutated
// after construction — which is what `OnceLock<Option<CuvidApi>>` shared
// across threads requires.
//
// With libloading 0.9 (the version this crate depends on), `dl::Library`
// is unconditionally `Send + Sync` and `dl::Symbol<T>` is `Send + Sync`
// whenever `T` is (fn pointers are), so these impls are redundant.
// They are kept as the explicit, reviewed statement of the table's
// thread-safety contract: that contract rests on nvcuvid's entry points,
// not on libloading's wrapper types, so it must not silently track a
// future libloading or platform auto-trait change. (Same rationale as
// mini-cuda's `DriverApi`.)
unsafe impl Send for CuvidApi {}
unsafe impl Sync for CuvidApi {}

/// Process-wide cache for the cuvid table. `None` only if the first probe
/// failed; hot-installing the driver afterwards requires a process restart
/// (the `OnceLock` commits to its first value — same no-retry rationale as
/// mini-cuda).
static CUVID: OnceLock<Option<CuvidApi>> = OnceLock::new();

/// Try to resolve nvcuvid. Returns `None` if dlopen failed or any symbol is
/// absent — NVDEC codepaths must handle that and fall through to a non-NVDEC
/// backend. The result is process-wide cached. Independent of
/// [`try_init_nvenc`].
pub fn try_init_cuvid() -> Option<&'static CuvidApi> {
    CUVID
        .get_or_init(|| match unsafe { CuvidApi::new() } {
            Ok(t) => Some(t),
            Err(e) => {
                log::debug!("nvcuvid unavailable: {e}");
                None
            }
        })
        .as_ref()
}

/// [`try_init_cuvid`] ⊕ "if absent, return [`DriverUnavailable`]".
pub fn require_cuvid() -> Result<&'static CuvidApi, DriverUnavailable> {
    try_init_cuvid().ok_or(DriverUnavailable { lib: "nvcuvid" })
}

// ============================================================================
// NvencApi — nvEncodeAPI64.dll / libnvidia-encode.so.1
// ============================================================================

/// NVENC entry-point table. Only **two** symbols are dlopen'd
/// (`NvEncodeAPIGetMaxSupportedVersion`, `NvEncodeAPICreateInstance`); the
/// remaining 42 arrive in the driver-filled
/// [`NV_ENCODE_API_FUNCTION_LIST`], unwrapped once into typed fields below
/// (non-`Option` except the two SDK 12.1+ slots). Table construction
/// already performs the function-list half of the version negotiation:
/// `NvEncodeAPICreateInstance` is walked down [`API_VERSION_LADDER`] until
/// the driver accepts a `NV_ENCODE_API_FUNCTION_LIST_VER`; the accepted
/// rung is recorded in [`Self::created_with`]. Session open (left to the
/// caller) negotiates `apiVersion` over rungs `<= created_with`, rebuilding
/// the list per rung via [`Self::create_function_list`].
pub struct NvencApi {
    _lib: dl::Library,

    /// Raw dlopen symbol — returns `(major << 4) | minor`.
    pub NvEncodeAPIGetMaxSupportedVersion: dl::Symbol<PNVENCODEAPIGETMAXSUPPORTEDVERSION>,
    /// Raw dlopen symbol — fills a function list for a given
    /// `NV_ENCODE_API_FUNCTION_LIST_VER`.
    pub NvEncodeAPICreateInstance: dl::Symbol<PNVENCODEAPICREATEINSTANCE>,

    /// The driver's `NvEncodeAPIGetMaxSupportedVersion` output,
    /// `(major << 4) | minor`.
    pub max_supported_version: u32,
    /// The newest ladder rung whose function-list version the driver
    /// accepted — the starting rung for session-open `apiVersion`
    /// negotiation.
    pub created_with: NvencApiVersion,

    // ---- driver-filled function list, unwrapped (slot order per the
    // ---- 13.1 header; every slot below is present since SDK ≤ 11.x,
    // ---- i.e. guaranteed at this crate's R520 driver floor).
    pub nvEncOpenEncodeSession: unsafe extern "C" fn(*mut c_void, u32, *mut *mut c_void) -> NVENCSTATUS,
    pub nvEncGetEncodeGUIDCount: unsafe extern "C" fn(*mut c_void, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodeProfileGUIDCount: unsafe extern "C" fn(*mut c_void, GUID, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodeProfileGUIDs: unsafe extern "C" fn(*mut c_void, GUID, *mut GUID, u32, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodeGUIDs: unsafe extern "C" fn(*mut c_void, *mut GUID, u32, *mut u32) -> NVENCSTATUS,
    pub nvEncGetInputFormatCount: unsafe extern "C" fn(*mut c_void, GUID, *mut u32) -> NVENCSTATUS,
    pub nvEncGetInputFormats:
        unsafe extern "C" fn(*mut c_void, GUID, *mut NV_ENC_BUFFER_FORMAT, u32, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodeCaps:
        unsafe extern "C" fn(*mut c_void, GUID, *mut NV_ENC_CAPS_PARAM, *mut std::os::raw::c_int) -> NVENCSTATUS,
    pub nvEncGetEncodePresetCount: unsafe extern "C" fn(*mut c_void, GUID, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodePresetGUIDs: unsafe extern "C" fn(*mut c_void, GUID, *mut GUID, u32, *mut u32) -> NVENCSTATUS,
    pub nvEncGetEncodePresetConfig:
        unsafe extern "C" fn(*mut c_void, GUID, GUID, *mut NV_ENC_PRESET_CONFIG) -> NVENCSTATUS,
    pub nvEncInitializeEncoder: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_INITIALIZE_PARAMS) -> NVENCSTATUS,
    pub nvEncCreateInputBuffer: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_CREATE_INPUT_BUFFER) -> NVENCSTATUS,
    pub nvEncDestroyInputBuffer: unsafe extern "C" fn(*mut c_void, NV_ENC_INPUT_PTR) -> NVENCSTATUS,
    pub nvEncCreateBitstreamBuffer:
        unsafe extern "C" fn(*mut c_void, *mut NV_ENC_CREATE_BITSTREAM_BUFFER) -> NVENCSTATUS,
    pub nvEncDestroyBitstreamBuffer: unsafe extern "C" fn(*mut c_void, NV_ENC_OUTPUT_PTR) -> NVENCSTATUS,
    pub nvEncEncodePicture: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_PIC_PARAMS) -> NVENCSTATUS,
    pub nvEncLockBitstream: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_LOCK_BITSTREAM) -> NVENCSTATUS,
    pub nvEncUnlockBitstream: unsafe extern "C" fn(*mut c_void, NV_ENC_OUTPUT_PTR) -> NVENCSTATUS,
    pub nvEncLockInputBuffer: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_LOCK_INPUT_BUFFER) -> NVENCSTATUS,
    pub nvEncUnlockInputBuffer: unsafe extern "C" fn(*mut c_void, NV_ENC_INPUT_PTR) -> NVENCSTATUS,
    pub nvEncGetEncodeStats: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_STAT) -> NVENCSTATUS,
    pub nvEncGetSequenceParams: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_SEQUENCE_PARAM_PAYLOAD) -> NVENCSTATUS,
    pub nvEncRegisterAsyncEvent: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_EVENT_PARAMS) -> NVENCSTATUS,
    pub nvEncUnregisterAsyncEvent: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_EVENT_PARAMS) -> NVENCSTATUS,
    pub nvEncMapInputResource: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_MAP_INPUT_RESOURCE) -> NVENCSTATUS,
    pub nvEncUnmapInputResource: unsafe extern "C" fn(*mut c_void, NV_ENC_INPUT_PTR) -> NVENCSTATUS,
    pub nvEncDestroyEncoder: unsafe extern "C" fn(*mut c_void) -> NVENCSTATUS,
    pub nvEncInvalidateRefFrames: unsafe extern "C" fn(*mut c_void, u64) -> NVENCSTATUS,
    pub nvEncOpenEncodeSessionEx:
        unsafe extern "C" fn(*mut NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS, *mut *mut c_void) -> NVENCSTATUS,
    pub nvEncRegisterResource: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_REGISTER_RESOURCE) -> NVENCSTATUS,
    pub nvEncUnregisterResource: unsafe extern "C" fn(*mut c_void, NV_ENC_REGISTERED_PTR) -> NVENCSTATUS,
    pub nvEncReconfigureEncoder: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_RECONFIGURE_PARAMS) -> NVENCSTATUS,
    pub nvEncCreateMVBuffer: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_CREATE_MV_BUFFER) -> NVENCSTATUS,
    pub nvEncDestroyMVBuffer: unsafe extern "C" fn(*mut c_void, NV_ENC_OUTPUT_PTR) -> NVENCSTATUS,
    pub nvEncRunMotionEstimationOnly: unsafe extern "C" fn(*mut c_void, *mut NV_ENC_MEONLY_PARAMS) -> NVENCSTATUS,
    pub nvEncGetLastErrorString: unsafe extern "C" fn(*mut c_void) -> *const std::os::raw::c_char,
    pub nvEncSetIOCudaStreams:
        unsafe extern "C" fn(*mut c_void, NV_ENC_CUSTREAM_PTR, NV_ENC_CUSTREAM_PTR) -> NVENCSTATUS,
    pub nvEncGetEncodePresetConfigEx:
        unsafe extern "C" fn(*mut c_void, GUID, GUID, NV_ENC_TUNING_INFO, *mut NV_ENC_PRESET_CONFIG) -> NVENCSTATUS,
    pub nvEncGetSequenceParamEx: unsafe extern "C" fn(
        *mut c_void,
        *mut NV_ENC_INITIALIZE_PARAMS,
        *mut NV_ENC_SEQUENCE_PARAM_PAYLOAD,
    ) -> NVENCSTATUS,
    /// SDK 12.1+ slot — `None` on 12.0-era (R520) drivers.
    pub nvEncRestoreEncoderState: PNVENCRESTOREENCODERSTATE,
    /// SDK 12.1+ slot — `None` on 12.0-era (R520) drivers.
    pub nvEncLookaheadPicture: PNVENCLOOKAHEADPICTURE,
}

impl core::fmt::Debug for NvencApi {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NvencApi")
            .field("max_supported_version", &self.max_supported_version)
            .field("created_with", &self.created_with)
            .finish_non_exhaustive()
    }
}

/// Internal init failure detail — logged once at first probe, then the
/// table caches `None`.
enum NvencInitError {
    Load(libloading::Error),
    /// `NvEncodeAPIGetMaxSupportedVersion` itself failed.
    VersionQuery(NVENCSTATUS),
    /// No ladder rung's function-list version was accepted — driver older
    /// than the 11.1 floor. Carries the driver's `(major << 4) | minor`.
    DriverTooOld(u32),
    /// `NvEncodeAPICreateInstance` failed with a non-version error.
    CreateInstance(NVENCSTATUS),
    /// The driver-filled list left a mandatory slot NULL.
    MissingSlot(&'static str),
}

impl core::fmt::Display for NvencInitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Load(e) => write!(f, "dlopen failed: {e}"),
            Self::VersionQuery(s) => write!(f, "NvEncodeAPIGetMaxSupportedVersion failed: {s:?}"),
            Self::DriverTooOld(found) => {
                write!(f, "driver supports NVENC API {}.{} at most, below the 11.1 floor", found >> 4, found & 0xF)
            }
            Self::CreateInstance(s) => write!(f, "NvEncodeAPICreateInstance failed: {s:?}"),
            Self::MissingSlot(name) => write!(f, "driver left mandatory function-list slot {name} NULL"),
        }
    }
}

/// Unwrap one mandatory function-list slot.
macro_rules! slot {
    ($list:expr, $name:ident) => {
        $list.$name.ok_or(NvencInitError::MissingSlot(stringify!($name)))?
    };
}

impl NvencApi {
    /// dlopen nvEncodeAPI (Windows x64: `nvEncodeAPI64.dll`; everywhere
    /// else: `libnvidia-encode.so.1`), query the driver's max supported
    /// version, and create the instance at the newest ladder rung the
    /// driver accepts.
    unsafe fn new() -> Result<Self, NvencInitError> {
        unsafe {
            let lib_name = if cfg!(target_os = "windows") { "nvEncodeAPI64.dll" } else { "libnvidia-encode.so.1" };
            let lib = dl::Library::new(lib_name).map_err(NvencInitError::Load)?;

            let get_max_version: dl::Symbol<PNVENCODEAPIGETMAXSUPPORTEDVERSION> =
                lib.get(b"NvEncodeAPIGetMaxSupportedVersion").map_err(NvencInitError::Load)?;
            let create_instance: dl::Symbol<PNVENCODEAPICREATEINSTANCE> =
                lib.get(b"NvEncodeAPICreateInstance").map_err(NvencInitError::Load)?;

            let mut max_supported_version = 0u32;
            let status = get_max_version(&mut max_supported_version);
            if status != NVENCSTATUS::SUCCESS {
                return Err(NvencInitError::VersionQuery(status));
            }

            // Function-list half of the version negotiation: walk the ladder
            // (skipping rungs the driver already reports as unsupported) and
            // take the first function-list version CreateInstance accepts.
            let mut created: Option<(NvencApiVersion, NV_ENCODE_API_FUNCTION_LIST)> = None;
            for rung in API_VERSION_LADDER {
                if !rung.supported_by(max_supported_version) {
                    continue;
                }
                let mut list: NV_ENCODE_API_FUNCTION_LIST = core::mem::zeroed();
                list.version = rung.function_list_ver();
                match create_instance(&mut list) {
                    NVENCSTATUS::SUCCESS => {
                        created = Some((rung, list));
                        break;
                    }
                    // Defensive: a driver that reports a version but rejects
                    // its function list — walk down.
                    NVENCSTATUS::ERR_INVALID_VERSION => continue,
                    other => return Err(NvencInitError::CreateInstance(other)),
                }
            }
            let Some((created_with, list)) = created else {
                return Err(NvencInitError::DriverTooOld(max_supported_version));
            };

            Ok(Self {
                nvEncOpenEncodeSession: slot!(list, nvEncOpenEncodeSession),
                nvEncGetEncodeGUIDCount: slot!(list, nvEncGetEncodeGUIDCount),
                nvEncGetEncodeProfileGUIDCount: slot!(list, nvEncGetEncodeProfileGUIDCount),
                nvEncGetEncodeProfileGUIDs: slot!(list, nvEncGetEncodeProfileGUIDs),
                nvEncGetEncodeGUIDs: slot!(list, nvEncGetEncodeGUIDs),
                nvEncGetInputFormatCount: slot!(list, nvEncGetInputFormatCount),
                nvEncGetInputFormats: slot!(list, nvEncGetInputFormats),
                nvEncGetEncodeCaps: slot!(list, nvEncGetEncodeCaps),
                nvEncGetEncodePresetCount: slot!(list, nvEncGetEncodePresetCount),
                nvEncGetEncodePresetGUIDs: slot!(list, nvEncGetEncodePresetGUIDs),
                nvEncGetEncodePresetConfig: slot!(list, nvEncGetEncodePresetConfig),
                nvEncInitializeEncoder: slot!(list, nvEncInitializeEncoder),
                nvEncCreateInputBuffer: slot!(list, nvEncCreateInputBuffer),
                nvEncDestroyInputBuffer: slot!(list, nvEncDestroyInputBuffer),
                nvEncCreateBitstreamBuffer: slot!(list, nvEncCreateBitstreamBuffer),
                nvEncDestroyBitstreamBuffer: slot!(list, nvEncDestroyBitstreamBuffer),
                nvEncEncodePicture: slot!(list, nvEncEncodePicture),
                nvEncLockBitstream: slot!(list, nvEncLockBitstream),
                nvEncUnlockBitstream: slot!(list, nvEncUnlockBitstream),
                nvEncLockInputBuffer: slot!(list, nvEncLockInputBuffer),
                nvEncUnlockInputBuffer: slot!(list, nvEncUnlockInputBuffer),
                nvEncGetEncodeStats: slot!(list, nvEncGetEncodeStats),
                nvEncGetSequenceParams: slot!(list, nvEncGetSequenceParams),
                nvEncRegisterAsyncEvent: slot!(list, nvEncRegisterAsyncEvent),
                nvEncUnregisterAsyncEvent: slot!(list, nvEncUnregisterAsyncEvent),
                nvEncMapInputResource: slot!(list, nvEncMapInputResource),
                nvEncUnmapInputResource: slot!(list, nvEncUnmapInputResource),
                nvEncDestroyEncoder: slot!(list, nvEncDestroyEncoder),
                nvEncInvalidateRefFrames: slot!(list, nvEncInvalidateRefFrames),
                nvEncOpenEncodeSessionEx: slot!(list, nvEncOpenEncodeSessionEx),
                nvEncRegisterResource: slot!(list, nvEncRegisterResource),
                nvEncUnregisterResource: slot!(list, nvEncUnregisterResource),
                nvEncReconfigureEncoder: slot!(list, nvEncReconfigureEncoder),
                nvEncCreateMVBuffer: slot!(list, nvEncCreateMVBuffer),
                nvEncDestroyMVBuffer: slot!(list, nvEncDestroyMVBuffer),
                nvEncRunMotionEstimationOnly: slot!(list, nvEncRunMotionEstimationOnly),
                nvEncGetLastErrorString: slot!(list, nvEncGetLastErrorString),
                nvEncSetIOCudaStreams: slot!(list, nvEncSetIOCudaStreams),
                nvEncGetEncodePresetConfigEx: slot!(list, nvEncGetEncodePresetConfigEx),
                nvEncGetSequenceParamEx: slot!(list, nvEncGetSequenceParamEx),
                // SDK 12.1+ slots — legitimately NULL on 12.0 drivers.
                nvEncRestoreEncoderState: list.nvEncRestoreEncoderState,
                nvEncLookaheadPicture: list.nvEncLookaheadPicture,

                NvEncodeAPIGetMaxSupportedVersion: get_max_version,
                NvEncodeAPICreateInstance: create_instance,
                max_supported_version,
                created_with,

                _lib: lib,
            })
        }
    }

    /// Rebuild a function list at `rung` — the session-open negotiation
    /// primitive (the mechanism rigaya's NVEncC uses: re-init the list per
    /// rung, then `nvEncOpenEncodeSessionEx`, break on any status other than
    /// `NV_ENC_ERR_INVALID_VERSION`). On failure returns the raw status so
    /// the caller can distinguish the version-walk signal.
    pub fn create_function_list(&self, rung: NvencApiVersion) -> Result<NV_ENCODE_API_FUNCTION_LIST, NVENCSTATUS> {
        // SAFETY: zero is a valid bit pattern for every field of the
        // function list (raw fn pointers are nullable `Option`s), and the
        // driver contract requires zeroed reserved bytes + a version.
        let mut list: NV_ENCODE_API_FUNCTION_LIST = unsafe { core::mem::zeroed() };
        list.version = rung.function_list_ver();
        let status = unsafe { (self.NvEncodeAPICreateInstance)(&mut list) };
        if status == NVENCSTATUS::SUCCESS { Ok(list) } else { Err(status) }
    }
}

// SAFETY: same rationale as `CuvidApi` (and mini-cuda's `DriverApi`) —
// pure-C thread-safe entry points, table immutable after construction; the
// per-session serialization contract lives on the session objects built on
// top, not on the dispatch table. Redundant with libloading 0.9's
// auto-traits, kept as the explicit statement of that contract.
unsafe impl Send for NvencApi {}
unsafe impl Sync for NvencApi {}

/// Process-wide cache for the NVENC table. Independent of [`CUVID`] —
/// decode-only driver installs must keep working when this is `None`.
static NVENC: OnceLock<Option<NvencApi>> = OnceLock::new();

/// Try to resolve nvEncodeAPI. Returns `None` if the library is missing, a
/// mandatory symbol/slot is absent, or the driver predates the NVENC 12.0
/// floor — NVENC codepaths must fall through to another encode backend.
/// The result is process-wide cached. Independent of [`try_init_cuvid`].
pub fn try_init_nvenc() -> Option<&'static NvencApi> {
    NVENC
        .get_or_init(|| match unsafe { NvencApi::new() } {
            Ok(t) => Some(t),
            Err(e) => {
                log::debug!("nvEncodeAPI unavailable: {e}");
                None
            }
        })
        .as_ref()
}

/// [`try_init_nvenc`] ⊕ "if absent, return [`DriverUnavailable`]".
pub fn require_nvenc() -> Result<&'static NvencApi, DriverUnavailable> {
    try_init_nvenc().ok_or(DriverUnavailable { lib: "nvEncodeAPI" })
}
