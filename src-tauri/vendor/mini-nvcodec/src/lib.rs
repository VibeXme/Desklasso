// SPDX-License-Identifier: MIT OR Apache-2.0

//! Hand-written NVDEC (nvcuvid) / NVENC (nvEncodeAPI) FFI + split loader
//! tables, following the same opaque-handle, newtype-enum and runtime-loader
//! pattern as `mini-cuda`.
//!
//! **Runtime-only loading.** The crate does **not** depend on the NVIDIA
//! Video Codec SDK at build time. nvcuvid loads via
//! [`loader::try_init_cuvid`]; nvEncodeAPI loads via
//! [`loader::try_init_nvenc`]. Each is an independent dlopen — decode-only
//! and encode-only driver installs exist, and the two tables must fail
//! independently.
//!
//! Struct layouts are hand-declared against the **MIT-licensed SDK 13.1
//! interface headers** vendored (reference/testing only, never compiled)
//! under `headers/` — provenance and NVIDIA's copyright notice in
//! `headers/NOTICE.md`. The feature-gated `abi-check` test bindgen-diffs
//! every declared struct/enum against those headers, and must pass on both
//! Windows and Linux (the cuvid `unsigned long` fields make the two OSes
//! have *different* right answers).
//!
//! CUDA types (`CUresult`, `CUcontext`, `CUstream`, `CUdeviceptr`, ...)
//! come from [`mini_cuda`] — never duplicated — so handles cross the
//! crate boundary without transmutes. Note `mini_cuda::CUresult` is a
//! `#[repr(transparent)]` newtype over the raw driver code (driver-written
//! enums are never fieldless Rust enums — see the representation rules in
//! [`cuvid_sys`] and [`nvenc_sys`]); cuvid entry points return the same
//! code space, unknown codes propagate losslessly.
//!
//! ## Module layout
//!
//! - [`cuvid_sys`] — version-less cuvid ABI (c_ulong-audited structs, full
//!   13.1 enum set, parser callbacks).
//! - [`nvenc_sys`] — NVENC 13.1 struct layouts, enums, function list.
//! - [`nvenc_ver`] — `NVENCAPI_VERSION` ladder + per-vintage `_VER`
//!   selection (the load-bearing NVENC subtlety).
//! - [`guids`] — hand-written codec/profile/preset GUID literals.
//! - [`error`] — [`error::CuvidError`] / [`error::NvencError`] +
//!   the [`error::NvencStatusCode`] mirror.
//! - [`loader`] — the two `OnceLock` dispatch tables.

#![allow(non_snake_case)]
#![allow(non_camel_case_types)]
#![allow(non_upper_case_globals)]
// reason: this is a hand-written NVIDIA video-codec binding; the enums,
// structs and entry-point tables mirror the C ABI verbatim (same rationale
// as mini-cuda). Items the current call graph doesn't dispatch on are kept
// so the binding stays complete — a consumer can reach for them without
// an FFI-table edit.
#![allow(dead_code)]

// ============================================================================
// Crate-internal macros (must precede the module declarations)
// ============================================================================

/// Opaque-handle helper — the same pattern as `mini-cuda`'s opaque CUDA
/// handles: a zero-sized `#[repr(C)]` struct with a
/// `PhantomData<(*mut u8, PhantomPinned)>` marker, making the pointee
/// `!Send + !Sync + !Unpin` and unconstructible, so handles are only ever
/// used as `*mut <Opaque>`.
macro_rules! opaque_handle {
    ($(#[$meta:meta])* $vis:vis $name:ident) => {
        $(#[$meta])*
        #[repr(C)]
        // Opaque handles are never inspected — they only exist as the
        // pointee of `*mut <Opaque>`; callers debug-print the pointer.
        #[allow(missing_debug_implementations)]
        $vis struct $name {
            _data:   [u8; 0],
            _marker: PhantomData<(*mut u8, PhantomPinned)>,
        }
    };
}

/// Shift/mask accessors for C bitfield words declared as plain integer
/// fields (`bit_fields: u32` / `u8`). Getter returns the raw field value
/// zero-extended to `u32`; setter masks the value into the word. `$lo` is
/// the LSB offset within the word, `$w` the field width in bits — exactly
/// the little-endian layout clang allocates for the C bitfields on both
/// supported targets (cross-checked against bindgen output; the word
/// *offsets* are pinned by the abi-check).
macro_rules! bitfield_accessors {
    ($T:ty { $( $(#[$m:meta])* $get:ident / $set:ident : $word:ident [$lo:expr, $w:expr] );+ $(;)? }) => {
        impl $T {
            $(
                $(#[$m])*
                #[inline]
                pub fn $get(&self) -> u32 {
                    ((self.$word as u32) >> $lo) & (((1u64 << $w) - 1) as u32)
                }

                $(#[$m])*
                #[inline]
                pub fn $set(&mut self, value: u32) {
                    let mask = (((1u64 << $w) - 1) as u32) << $lo;
                    let word = ((self.$word as u32) & !mask) | ((value << $lo) & mask);
                    self.$word = word as _;
                }
            )+
        }
    };
}

// ============================================================================
// Modules
// ============================================================================

pub mod cuvid_sys;
pub mod error;
pub mod guids;
pub mod loader;
pub mod nvenc_sys;
pub mod nvenc_ver;

// Re-export the public surface so call sites reach the loader entry points
// and the error types without sub-module paths (the sys modules stay
// namespaced — their C-named types are deliberately behind `cuvid_sys::` /
// `nvenc_sys::`).
pub use error::{CuvidError, NvencError, NvencStatusCode};
pub use loader::{CuvidApi, DriverUnavailable, NvencApi, require_cuvid, require_nvenc, try_init_cuvid, try_init_nvenc};
pub use nvenc_ver::{API_VERSION_LADDER, NvencApiVersion};

// Compiles the README's examples as doctests (`no_run`: they need an NVIDIA
// driver to run), so the page crates.io shows cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
