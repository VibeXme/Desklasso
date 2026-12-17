// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Hand-declared against the MIT-licensed NVIDIA cuvid interface headers
// (`headers/dynlink_cuviddec.h`, `headers/dynlink_nvcuvid.h`, SDK 13.1,
// pinned in `headers/NOTICE.md`):
//
//   This copyright notice applies to this header file only:
//   Copyright (c) 2010-2026 NVIDIA Corporation
//   Permission is hereby granted, free of charge, to any person obtaining a
//   copy of this software and associated documentation files (the
//   "Software"), to deal in the Software without restriction, ...

//! NVDEC (nvcuvid) FFI types — the version-less cuvid ABI.
//!
//! cuvid has **no struct versioning at all** (contrast NVENC): no version
//! fields, no handshake. Layouts only ever grow into reserved space, and new
//! enum values are additive. These declarations mirror the SDK 13.1 headers;
//! runtime feature support is discovered via `cuvidGetDecoderCaps`, never
//! assumed from the declaration vintage.
//!
//! ## The `unsigned long` trap (top decode pitfall)
//!
//! [`CUVIDDECODECREATEINFO`] and [`CUVIDSOURCEDATAPACKET`] use C
//! `unsigned long` — **4 bytes on Win64, 8 bytes on Linux x86-64**. Those
//! fields are declared [`c_ulong`], never `u64`. Everything else in the
//! cuvid ABI is `unsigned int` / pointers and is layout-identical across the
//! two OSes. The `abi-check` test must therefore pass on **both**.
//!
//! ## Enum representation
//!
//! Every C enum is declared as a `#[repr(transparent)]` newtype over
//! [`c_int`] (clang's underlying type for these enums on both targets) with
//! associated constants, not a Rust `enum`:
//! * several fields are **driver-written** (`CUVIDEOFORMAT.codec`,
//!   `CUVIDGETDECODESTATUS.decodeStatus`, ...) and a future driver may emit
//!   values newer than this declaration — materializing those into a Rust
//!   `enum` would be UB;
//! * every struct is zero-initialized before use (`MaybeUninit::zeroed`),
//!   which requires all-zero bit patterns to be valid for every field.

use std::marker::{PhantomData, PhantomPinned};
use std::os::raw::{c_int, c_longlong, c_uchar, c_uint, c_ulong, c_ulonglong, c_ushort, c_void};

use mini_cuda::{CUcontext, CUresult, CUstream};

// ============================================================================
// Handles
// ============================================================================

opaque_handle!(
    /// Pointee of [`CUvideodecoder`]. The C header types the handle as a bare
    /// `void*`; a distinct opaque pointee prevents accidentally passing a
    /// parser handle where a decoder handle is expected.
    pub CUvideodecoder_st
);
/// `CUvideodecoder` — decoder instance handle (`cuvidCreateDecoder`).
pub type CUvideodecoder = *mut CUvideodecoder_st;

opaque_handle!(
    /// Pointee of [`CUvideoparser`] (C: `void*`; see [`CUvideodecoder_st`]).
    pub CUvideoparser_st
);
/// `CUvideoparser` — bitstream parser handle (`cuvidCreateVideoParser`).
pub type CUvideoparser = *mut CUvideoparser_st;

opaque_handle!(
    /// Pointee of [`CUvideoctxlock`] (C: `struct _CUcontextlock_st*`).
    pub CUcontextlock_st
);
/// `CUvideoctxlock` — context-lock handle; only required for
/// `cudaVideoCreate_PreferCUDA` decoders (`PreferCUVID` decoders can pass a
/// NULL `vidLock`).
pub type CUvideoctxlock = *mut CUcontextlock_st;

/// `CUvideotimestamp` — C `long long`; 10 MHz units by default
/// (`ulClockRate = 0`).
pub type CUvideotimestamp = c_longlong;

// ============================================================================
// Enums (newtype-with-constants; see module doc)
// ============================================================================

/// `cudaVideoCodec` — codec selector for caps / decoder / parser.
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct cudaVideoCodec(pub c_int);

impl cudaVideoCodec {
    pub const MPEG1: Self = Self(0);
    pub const MPEG2: Self = Self(1);
    pub const MPEG4: Self = Self(2);
    pub const VC1: Self = Self(3);
    pub const H264: Self = Self(4);
    pub const JPEG: Self = Self(5);
    pub const H264_SVC: Self = Self(6);
    pub const H264_MVC: Self = Self(7);
    pub const HEVC: Self = Self(8);
    pub const VP8: Self = Self(9);
    pub const VP9: Self = Self(10);
    pub const AV1: Self = Self(11);
    pub const NUM_CODECS: Self = Self(12);
    // Uncompressed-YUV pseudo-codecs (FourCC values); used only by the raw
    // YUV post-processing extensions, declared for header completeness.
    pub const YUV420: Self = Self(1230591318); // ('I'<<24)|('Y'<<16)|('U'<<8)|'V'
    pub const YV12: Self = Self(1498820914);
    pub const NV12: Self = Self(1314271538);
    pub const YUYV: Self = Self(1498765654);
    pub const UYVY: Self = Self(1431918169);
}

/// `cudaVideoSurfaceFormat` — decoded-output surface layout. The full SDK
/// 13.1 set: `NV16`/`P216` are the Blackwell 4:2:2 outputs (mask bits 4/5 in
/// `CUVIDDECODECAPS.nOutputFormatMask`); the `*_Opaque` CUarray variants
/// (6–11) are 13.1 additions, declared for completeness.
///
/// There is **no P010 enumerator** — 10-bit rides `P016` with the 6 LSBs
/// zero (MSB-aligned storage, bit-identical to `P010LE`).
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct cudaVideoSurfaceFormat(pub c_int);

impl cudaVideoSurfaceFormat {
    /// 4:2:0 8-bit semi-planar (Y + interleaved UV), pitched linear.
    pub const NV12: Self = Self(0);
    /// 4:2:0 16-bit semi-planar; carries 10-bit (6 LSBs 0) or 12-bit (4 LSBs 0).
    pub const P016: Self = Self(1);
    /// 4:4:4 8-bit planar (Y, U, V — all planes full pitch).
    pub const YUV444: Self = Self(2);
    /// 4:4:4 16-bit planar; carries 10/12-bit MSB-aligned.
    pub const YUV444_16BIT: Self = Self(3);
    /// 4:2:2 8-bit semi-planar (SDK 13, Blackwell).
    pub const NV16: Self = Self(4);
    /// 4:2:2 16-bit semi-planar; carries 10/12-bit MSB-aligned (SDK 13, Blackwell).
    pub const P216: Self = Self(5);
    /// Opaque CUarray-layout variants (SDK 13.1) — declared for completeness.
    pub const NV12_OPAQUE: Self = Self(6);
    pub const P016_OPAQUE: Self = Self(7);
    pub const YUV444_OPAQUE: Self = Self(8);
    pub const YUV444_16BIT_OPAQUE: Self = Self(9);
    pub const NV16_OPAQUE: Self = Self(10);
    pub const P216_OPAQUE: Self = Self(11);
}

/// `cudaVideoDeinterlaceMode` — Weave for progressive content, Adaptive for
/// interlaced.
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct cudaVideoDeinterlaceMode(pub c_int);

impl cudaVideoDeinterlaceMode {
    pub const WEAVE: Self = Self(0);
    pub const BOB: Self = Self(1);
    pub const ADAPTIVE: Self = Self(2);
}

/// `cudaVideoChromaFormat`.
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct cudaVideoChromaFormat(pub c_int);

impl cudaVideoChromaFormat {
    pub const MONOCHROME: Self = Self(0);
    pub const YUV420: Self = Self(1);
    pub const YUV422: Self = Self(2);
    pub const YUV444: Self = Self(3);
}

/// `cudaVideoCreateFlags` (a `tcu_ulong` field in
/// [`CUVIDDECODECREATEINFO::ulCreationFlags`], so plain constants).
/// `PreferCUVID` = dedicated video engines — the usual choice.
pub const cudaVideoCreate_Default: c_ulong = 0x00;
pub const cudaVideoCreate_PreferCUDA: c_ulong = 0x01;
pub const cudaVideoCreate_PreferDXVA: c_ulong = 0x02;
pub const cudaVideoCreate_PreferCUVID: c_ulong = 0x04;

/// `cuvidDecodeStatus` — driver-written into [`CUVIDGETDECODESTATUS`].
/// `ERROR`/`ERROR_CONCEALED` poison the decoder instance (recreate it).
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct cuvidDecodeStatus(pub c_int);

impl cuvidDecodeStatus {
    pub const INVALID: Self = Self(0);
    pub const IN_PROGRESS: Self = Self(1);
    pub const SUCCESS: Self = Self(2);
    // 3..=7 reserved.
    pub const ERROR: Self = Self(8);
    pub const ERROR_CONCEALED: Self = Self(9);
}

/// Maximum number of decode surfaces (hard driver limit — `CurrPicIdx` range).
pub const MAX_NUM_REGISTERED_DECODE_SURFACES: c_int = 32;

// `CUvideopacketflags` — OR-combination in `CUVIDSOURCEDATAPACKET::flags`
// (a `c_ulong` field, so plain constants rather than a newtype).
/// Last packet of the stream.
pub const CUVID_PKT_ENDOFSTREAM: c_ulong = 0x01;
/// `CUVIDSOURCEDATAPACKET::timestamp` is valid.
pub const CUVID_PKT_TIMESTAMP: c_ulong = 0x02;
/// Discontinuity marker (unused by every known cuvid consumer).
pub const CUVID_PKT_DISCONTINUITY: c_ulong = 0x04;
/// Packet contains exactly one frame (or one field) — lets the parser emit
/// without waiting for the next start code.
pub const CUVID_PKT_ENDOFPICTURE: c_ulong = 0x08;
/// With `ENDOFSTREAM`: an additional dummy display callback with NULL
/// `CUVIDPARSERDISPINFO` marks end of stream.
pub const CUVID_PKT_NOTIFY_EOS: c_ulong = 0x10;

// ============================================================================
// Caps / decoder-creation structs
// ============================================================================

/// `CUVIDDECODECAPS` — in/out of `cuvidGetDecoderCaps` (CUDA context must be
/// current). Fill `eCodecType`/`eChromaFormat`/`nBitDepthMinus8`, zero the
/// rest; the driver zeroes all OUT fields when the IN combination is
/// unsupported.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDDECODECAPS {
    /// IN: codec to query.
    pub eCodecType: cudaVideoCodec,
    /// IN: chroma format to query (4:2:2 probes 4:2:2 decode — Blackwell).
    pub eChromaFormat: cudaVideoChromaFormat,
    /// IN: bit depth minus 8 (0 / 2 / 4).
    pub nBitDepthMinus8: c_uint,
    pub reserved1: [c_uint; 3],
    /// OUT: 1 if supported.
    pub bIsSupported: c_uchar,
    /// OUT: number of NVDEC engines that can decode the IN combination.
    pub nNumNVDECs: c_uchar,
    /// OUT: one bit per [`cudaVideoSurfaceFormat`] value (bit 4 = NV16,
    /// bit 5 = P216 — the 4:2:2 outputs).
    pub nOutputFormatMask: c_ushort,
    /// OUT: max coded width in pixels.
    pub nMaxWidth: c_uint,
    /// OUT: max coded height in pixels.
    pub nMaxHeight: c_uint,
    /// OUT: `CodedWidth*CodedHeight/256` must be `<= nMaxMBCount`.
    pub nMaxMBCount: c_uint,
    /// OUT: min coded width in pixels.
    pub nMinWidth: c_ushort,
    /// OUT: min coded height in pixels.
    pub nMinHeight: c_ushort,
    /// OUT: 1 if Y-histogram output is supported.
    pub bIsHistogramSupported: c_uchar,
    /// OUT: histogram counter bit depth.
    pub nCounterBitDepth: c_uchar,
    /// OUT: max histogram bins.
    pub nMaxHistogramBins: c_ushort,
    /// OUT: 1 if decode statistics are supported.
    pub bIsDecodeStatsSupported: c_uchar,
    pub reserved4: [c_uchar; 3],
    pub reserved3: [c_uint; 9],
}

/// Rectangle used by the crop/aspect fields of [`CUVIDDECODECREATEINFO`] and
/// [`CUVIDRECONFIGUREDECODERINFO`] (anonymous struct in C).
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CUVIDRECT {
    pub left: i16,
    pub top: i16,
    pub right: i16,
    pub bottom: i16,
}

/// `CUVIDDECODECREATEINFO` — input to `cuvidCreateDecoder`.
///
/// **`c_ulong`-audited**: the `ul*` fields are C `unsigned long` (4 bytes
/// Win64 / 8 bytes Linux) — the reason this struct's size differs per OS
/// (112 bytes on Win64) and why the abi-check must run on both.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDDECODECREATEINFO {
    /// IN: coded sequence width in pixels.
    pub ulWidth: c_ulong,
    /// IN: coded sequence height in pixels.
    pub ulHeight: c_ulong,
    /// IN: maximum number of internal decode surfaces (≤ 32).
    pub ulNumDecodeSurfaces: c_ulong,
    pub CodecType: cudaVideoCodec,
    pub ChromaFormat: cudaVideoChromaFormat,
    /// IN: `cudaVideoCreate_*` flags (use [`cudaVideoCreate_PreferCUVID`]).
    pub ulCreationFlags: c_ulong,
    /// IN: bit depth minus 8.
    pub bitDepthMinus8: c_ulong,
    /// IN: 1 only for all-intra streams (H264/HEVC/VP9); saves memory.
    pub ulIntraDecodeOnly: c_ulong,
    /// IN: max coded width for `cuvidReconfigureDecoder` headroom.
    pub ulMaxWidth: c_ulong,
    /// IN: max coded height for `cuvidReconfigureDecoder` headroom.
    pub ulMaxHeight: c_ulong,
    pub Reserved1: c_ulong,
    /// IN: area of the frame to display (crop; 1920×1088 → {0,0,1920,1080}).
    pub display_area: CUVIDRECT,
    pub OutputFormat: cudaVideoSurfaceFormat,
    pub DeinterlaceMode: cudaVideoDeinterlaceMode,
    /// IN: post-processed output width (must be even).
    pub ulTargetWidth: c_ulong,
    /// IN: post-processed output height (must be even).
    pub ulTargetHeight: c_ulong,
    /// IN: maximum number of simultaneously mapped output surfaces.
    pub ulNumOutputSurfaces: c_ulong,
    /// IN: context lock — only needed for `PreferCUDA`; NULL otherwise.
    pub vidLock: CUvideoctxlock,
    /// IN: target rectangle in the output frame (aspect-ratio conversion);
    /// null rect = `{0,0,ulTargetWidth,ulTargetHeight}`.
    pub target_rect: CUVIDRECT,
    /// IN: enable histogram output, if supported.
    pub enableHistogram: c_ulong,
    /// IN: bitwise OR of `cuvidDecodeFeature_*` bits.
    pub enableDecodeFeatures: c_ulong,
    pub Reserved2: [c_ulong; 3],
}

// ============================================================================
// Decode / map / status / reconfigure structs
// ============================================================================

/// `CUVIDPICPARAMS` — input to `cuvidDecodePicture`. In the parser-driven
/// architecture this is **opaque passthrough** (the parser fills it, the
/// decode callback hands it straight to the decoder), but the parser writes
/// the *whole* struct so the size must be exact: **4280 bytes, align 8** on
/// both OSes, with the per-codec union at offset **184** declared as
/// `[u32; 1024]` (4 KiB).
/// Both numbers are pinned by the abi-check.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct CUVIDPICPARAMS {
    /// IN: coded frame width in macroblocks.
    pub PicWidthInMbs: c_int,
    /// IN: coded frame height in macroblocks.
    pub FrameHeightInMbs: c_int,
    /// IN: output index of the current picture (0..ulNumDecodeSurfaces).
    pub CurrPicIdx: c_int,
    /// IN: 0 = frame picture, 1 = field picture.
    pub field_pic_flag: c_int,
    /// IN: 0 = top field, 1 = bottom field (ignored if frame picture).
    pub bottom_field_flag: c_int,
    /// IN: second field of a complementary field pair.
    pub second_field: c_int,
    /// IN: bytes in the bitstream data buffer.
    pub nBitstreamDataLen: c_uint,
    /// IN: slice-layer bitstream for this picture.
    pub pBitstreamData: *const c_uchar,
    /// IN: number of slices.
    pub nNumSlices: c_uint,
    /// IN: `nNumSlices` offsets into the bitstream buffer.
    pub pSliceDataOffsets: *const c_uint,
    /// IN: this picture is a reference picture.
    pub ref_pic_flag: c_int,
    /// IN: this picture is entirely intra coded (keyframe signal).
    pub intra_pic_flag: c_int,
    /// IN: presentation timestamp.
    pub timestamp: CUvideotimestamp,
    pub Reserved: [c_uint; 28],
    /// Per-codec parameters union (`CUVIDH264PICPARAMS` etc. in C) —
    /// parser-filled, deliberately opaque here.
    pub CodecSpecific: [u32; 1024],
}

impl core::fmt::Debug for CUVIDPICPARAMS {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CUVIDPICPARAMS")
            .field("CurrPicIdx", &self.CurrPicIdx)
            .field("nBitstreamDataLen", &self.nBitstreamDataLen)
            .field("intra_pic_flag", &self.intra_pic_flag)
            .field("timestamp", &self.timestamp)
            .finish_non_exhaustive()
    }
}

/// `CUVIDPROCPARAMSEXT` — extension of [`CUVIDPROCPARAMS`] for decode-stats
/// output (SDK 13.1). Declared for completeness; leave `pCuvidProcExt`
/// NULL when decode stats are not wanted.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDPROCPARAMSEXT {
    /// OUT: size of the decode-stats buffer in bytes (0 when absent).
    pub decode_stats_size: c_uint,
    pub reserved1: [c_uint; 31],
    /// IN: receives the GPU address of the decode-stats buffer.
    pub decode_stats_dptr: *mut c_ulonglong,
    pub reserved_ptr: [*mut c_void; 15],
}

/// `CUVIDPROCPARAMS` — input to `cuvidMapVideoFrame64`. The post-processing
/// copy it triggers runs **asynchronously on `output_stream`** — set it to
/// the stream that consumes the mapped frame (same-stream discipline);
/// leaving it null lands the copy on the global stream and serializes
/// multi-decoder workloads.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDPROCPARAMS {
    /// IN: input is progressive (use the *sequence*'s `progressive_sequence`,
    /// not dispinfo's `progressive_frame`, which lies).
    pub progressive_frame: c_int,
    /// IN: output the second field (ignored for Weave).
    pub second_field: c_int,
    /// IN: input frame is top-field-first.
    pub top_field_first: c_int,
    /// IN: input contains a single field.
    pub unpaired_field: c_int,
    // Raw-YUV input extension fields (not used when mapping decoder output).
    pub reserved_flags: c_uint,
    pub reserved_zero: c_uint,
    pub raw_input_dptr: c_ulonglong,
    pub raw_input_pitch: c_uint,
    pub raw_input_format: c_uint,
    pub raw_output_dptr: c_ulonglong,
    pub raw_output_pitch: c_uint,
    pub Reserved1: c_uint,
    /// IN: stream the map's post-processing copy is enqueued on.
    pub output_stream: CUstream,
    pub Reserved: [c_uint; 46],
    /// OUT: histogram device pointer (when histogram output is enabled).
    pub histogram_dptr: *mut c_ulonglong,
    pub pCuvidProcExt: *mut CUVIDPROCPARAMSEXT,
}

/// `CUVIDGETDECODESTATUS` — output of `cuvidGetDecodeStatus` (Turing+,
/// HEVC/H264/JPEG; `CUDA_ERROR_NOT_SUPPORTED` elsewhere is non-fatal).
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDGETDECODESTATUS {
    pub decodeStatus: cuvidDecodeStatus,
    pub reserved: [c_uint; 31],
    pub pReserved: [*mut c_void; 8],
}

/// `CUVIDRECONFIGUREDECODERINFO` — input to `cuvidReconfigureDecoder` (must
/// be called from inside the sequence callback; new size must be ≤ the
/// creation `ulMaxWidth`/`ulMaxHeight`). All-`unsigned int` — portable, no
/// `c_ulong` trap here.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDRECONFIGUREDECODERINFO {
    pub ulWidth: c_uint,
    pub ulHeight: c_uint,
    pub ulTargetWidth: c_uint,
    pub ulTargetHeight: c_uint,
    pub ulNumDecodeSurfaces: c_uint,
    pub reserved1: [c_uint; 12],
    pub display_area: CUVIDRECT,
    pub target_rect: CUVIDRECT,
    pub reserved2: [c_uint; 11],
}

// ============================================================================
// Parser structs (nvcuvid.h)
// ============================================================================

/// `CUVIDEOFORMAT.frame_rate` (anonymous struct in C): numerator /
/// denominator; 0/0 = unspecified or VFR.
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CUVIDEOFORMAT_frame_rate {
    pub numerator: c_uint,
    pub denominator: c_uint,
}

/// `CUVIDEOFORMAT.display_area` (anonymous struct in C; `int` fields — wider
/// than the `short` crop rects in the create/reconfigure structs).
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CUVIDEOFORMAT_display_area {
    pub left: c_int,
    pub top: c_int,
    pub right: c_int,
    pub bottom: c_int,
}

/// `CUVIDEOFORMAT.display_aspect_ratio` (anonymous struct in C).
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CUVIDEOFORMAT_display_aspect_ratio {
    pub x: c_int,
    pub y: c_int,
}

/// `CUVIDEOFORMAT.video_signal_description` (anonymous struct in C) — raw
/// H.273 code points from the bitstream's VUI/colour-config.
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CUVIDEOFORMAT_video_signal_description {
    /// C bitfield byte: `video_format : 3`, `video_full_range_flag : 1`,
    /// `reserved_zero_bits : 4` — accessors below.
    pub bit_fields: u8,
    pub color_primaries: c_uchar,
    pub transfer_characteristics: c_uchar,
    pub matrix_coefficients: c_uchar,
}

bitfield_accessors!(CUVIDEOFORMAT_video_signal_description {
    /// 0-Component, 1-PAL, 2-NTSC, 3-SECAM, 4-MAC, 5-Unspecified.
    video_format / set_video_format: bit_fields[0, 3];
    /// Black level and luma/chroma range flag.
    video_full_range_flag / set_video_full_range_flag: bit_fields[3, 1];
});

/// `CUVIDEOFORMAT` — driver-written into the sequence callback.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDEOFORMAT {
    /// OUT: compression format.
    pub codec: cudaVideoCodec,
    pub frame_rate: CUVIDEOFORMAT_frame_rate,
    /// OUT: 0 = interlaced, 1 = progressive. Cache this — dispinfo's
    /// per-frame `progressive_frame` is unreliable.
    pub progressive_sequence: c_uchar,
    /// OUT: 2 for 10-bit, 4 for 12-bit.
    pub bit_depth_luma_minus8: c_uchar,
    pub bit_depth_chroma_minus8: c_uchar,
    /// OUT: minimum decode-surface count for correct decoding; must be
    /// covered by the sequence callback's `>1` surface-count return.
    pub min_num_decode_surfaces: c_uchar,
    pub coded_width: c_uint,
    pub coded_height: c_uint,
    /// OUT: crop (e.g. 1920×1088 coded → {0,0,1920,1080}).
    pub display_area: CUVIDEOFORMAT_display_area,
    pub chroma_format: cudaVideoChromaFormat,
    /// OUT: bitrate in bps (0 = unknown).
    pub bitrate: c_uint,
    pub display_aspect_ratio: CUVIDEOFORMAT_display_aspect_ratio,
    pub video_signal_description: CUVIDEOFORMAT_video_signal_description,
    /// OUT: additional bytes following ([`CUVIDEOFORMATEX`]).
    pub seqhdr_data_length: c_uint,
}

/// `CUVIDAV1SEQHDR` — AV1 arm of the [`CUVIDEOFORMATEX`] union.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct CUVIDAV1SEQHDR {
    pub max_width: c_uint,
    pub max_height: c_uint,
    pub reserved: [c_uchar; 1016],
}

impl core::fmt::Debug for CUVIDAV1SEQHDR {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CUVIDAV1SEQHDR")
            .field("max_width", &self.max_width)
            .field("max_height", &self.max_height)
            .finish_non_exhaustive()
    }
}

/// Anonymous union tail of [`CUVIDEOFORMATEX`].
#[repr(C)]
#[derive(Copy, Clone)]
pub union CUVIDEOFORMATEX_seqhdr {
    pub av1: CUVIDAV1SEQHDR,
    /// Raw sequence-header bytes (H.26x parameter-set NALs, **≤ 1024 bytes**
    /// — trim oversized extradata to the parameter-set NALs before filling).
    pub raw_seqhdr_data: [c_uchar; 1024],
}

impl core::fmt::Debug for CUVIDEOFORMATEX_seqhdr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("CUVIDEOFORMATEX_seqhdr(union)")
    }
}

/// `CUVIDEOFORMATEX` — [`CUVIDEOFORMAT`] plus raw sequence-header bytes;
/// pointed to by [`CUVIDPARSERPARAMS::pExtVideoInfo`].
#[repr(C)]
#[derive(Copy, Clone)]
pub struct CUVIDEOFORMATEX {
    pub format: CUVIDEOFORMAT,
    pub seqhdr: CUVIDEOFORMATEX_seqhdr,
}

impl core::fmt::Debug for CUVIDEOFORMATEX {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CUVIDEOFORMATEX").field("format", &self.format).finish_non_exhaustive()
    }
}

/// AV1 arm of [`CUVIDOPERATINGPOINTINFO`].
#[repr(C)]
#[derive(Copy, Clone)]
pub struct CUVIDOPERATINGPOINTINFO_av1 {
    pub operating_points_cnt: c_uchar,
    pub reserved24_bits: [c_uchar; 3],
    pub operating_points_idc: [c_ushort; 32],
}

impl core::fmt::Debug for CUVIDOPERATINGPOINTINFO_av1 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CUVIDOPERATINGPOINTINFO_av1")
            .field("operating_points_cnt", &self.operating_points_cnt)
            .finish_non_exhaustive()
    }
}

/// Anonymous union body of [`CUVIDOPERATINGPOINTINFO`].
#[repr(C)]
#[derive(Copy, Clone)]
pub union CUVIDOPERATINGPOINTINFO_u {
    pub av1: CUVIDOPERATINGPOINTINFO_av1,
    pub CodecReserved: [c_uchar; 1024],
}

impl core::fmt::Debug for CUVIDOPERATINGPOINTINFO_u {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("CUVIDOPERATINGPOINTINFO_u(union)")
    }
}

/// `CUVIDOPERATINGPOINTINFO` — AV1 scalable-bitstream operating point,
/// delivered to `pfnGetOperatingPoint`.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDOPERATINGPOINTINFO {
    pub codec: cudaVideoCodec,
    pub info: CUVIDOPERATINGPOINTINFO_u,
}

/// `CUSEIMESSAGE` — one entry of the SEI-message table in
/// [`CUVIDSEIMESSAGEINFO`].
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUSEIMESSAGE {
    /// OUT: SEI message type (137 = MDCV, 144 = CLL, 4 = ITU-T T.35).
    pub sei_message_type: c_uchar,
    pub reserved: [c_uchar; 3],
    /// OUT: SEI message size in bytes.
    pub sei_message_size: c_uint,
}

/// `CUVIDSEIMESSAGEINFO` — driver-written into `pfnGetSEIMsg` when all SEI
/// messages of a frame are parsed.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDSEIMESSAGEINFO {
    /// OUT: concatenated SEI payload bytes.
    pub pSEIData: *mut c_void,
    /// OUT: `sei_message_count` entries describing `pSEIData`.
    pub pSEIMessage: *mut CUSEIMESSAGE,
    pub sei_message_count: c_uint,
    /// OUT: picture index the messages belong to.
    pub picIdx: c_uint,
}

/// `CUVIDPARSERDISPINFO` — driver-written into the display callback
/// (display order).
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDPARSERDISPINFO {
    /// OUT: picture index to map (`cuvidMapVideoFrame64`).
    pub picture_index: c_int,
    /// OUT: unreliable — override with the sequence's `progressive_sequence`.
    pub progressive_frame: c_int,
    pub top_field_first: c_int,
    /// OUT: number of additional fields (1 = ivtc, 2 = frame doubling,
    /// 4 = frame tripling, -1 = unpaired field).
    pub repeat_first_field: c_int,
    pub timestamp: CUvideotimestamp,
}

// SEI-side parsed-payload helper structs (nvcuvid.h declares these for
// H.264/HEVC time-code and HDR SEI consumers).

/// `TIMECODESET` — one clock-timestamp set of an H.264/HEVC time-code SEI.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct TIMECODESET {
    pub time_offset_value: c_uint,
    pub n_frames: c_ushort,
    pub clock_timestamp_flag: c_uchar,
    pub units_field_based_flag: c_uchar,
    pub counting_type: c_uchar,
    pub full_timestamp_flag: c_uchar,
    pub discontinuity_flag: c_uchar,
    pub cnt_dropped_flag: c_uchar,
    pub seconds_value: c_uchar,
    pub minutes_value: c_uchar,
    pub hours_value: c_uchar,
    pub seconds_flag: c_uchar,
    pub minutes_flag: c_uchar,
    pub hours_flag: c_uchar,
    pub time_offset_length: c_uchar,
    pub reserved: c_uchar,
}

/// `MAX_CLOCK_TS` — clock-timestamp sets per time-code SEI.
pub const MAX_CLOCK_TS: usize = 3;

/// `TIMECODE` — H.264/HEVC time-code SEI payload.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct TIMECODE {
    pub time_code_set: [TIMECODESET; MAX_CLOCK_TS],
    pub num_clock_ts: c_uchar,
}

/// `SEIMASTERINGDISPLAYINFO` — mastering-display colour volume SEI (type 137)
/// payload layout.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct SEIMASTERINGDISPLAYINFO {
    pub display_primaries_x: [c_ushort; 3],
    pub display_primaries_y: [c_ushort; 3],
    pub white_point_x: c_ushort,
    pub white_point_y: c_ushort,
    pub max_display_mastering_luminance: c_uint,
    pub min_display_mastering_luminance: c_uint,
}

/// `SEICONTENTLIGHTLEVELINFO` — content-light-level SEI (type 144) payload
/// layout.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct SEICONTENTLIGHTLEVELINFO {
    pub max_content_light_level: c_ushort,
    pub max_pic_average_light_level: c_ushort,
    pub reserved: c_uint,
}

/// `SEIALTERNATIVETRANSFERCHARACTERISTICS` — alternative-transfer SEI (type
/// 147) payload layout.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct SEIALTERNATIVETRANSFERCHARACTERISTICS {
    pub preferred_transfer_characteristics: c_uchar,
}

// ============================================================================
// Parser callbacks + parameters
// ============================================================================

/// Sequence callback: `0` fail / `1` ok / `>1` overrides the parser's decode
/// surface count. Runs on the initial sequence header and on every format
/// change, synchronously inside `cuvidParseVideoData`.
pub type PFNVIDSEQUENCECALLBACK = Option<unsafe extern "C" fn(*mut c_void, *mut CUVIDEOFORMAT) -> c_int>;
/// Decode callback (decode order): `0` fail / `>=1` ok.
pub type PFNVIDDECODECALLBACK = Option<unsafe extern "C" fn(*mut c_void, *mut CUVIDPICPARAMS) -> c_int>;
/// Display callback (display order): `0` fail / `>=1` ok.
pub type PFNVIDDISPLAYCALLBACK = Option<unsafe extern "C" fn(*mut c_void, *mut CUVIDPARSERDISPINFO) -> c_int>;
/// AV1 operating-point callback: `<0` fail / `>=0` = `(operating_point &
/// 0x3FF) | (outputAllLayers << 10)`.
pub type PFNVIDOPPOINTCALLBACK = Option<unsafe extern "C" fn(*mut c_void, *mut CUVIDOPERATINGPOINTINFO) -> c_int>;
/// SEI callback: `0` fail / `>=1` ok.
pub type PFNVIDSEIMSGCALLBACK = Option<unsafe extern "C" fn(*mut c_void, *mut CUVIDSEIMESSAGEINFO) -> c_int>;

/// `CUVIDPARSERPARAMS` — input to `cuvidCreateVideoParser`.
///
/// Callback failures are **swallowed by the parser** — `cuvidParseVideoData`
/// does not return an error just because a callback failed; keep an error
/// side-channel in `pUserData` and check it after every parse call.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDPARSERPARAMS {
    pub CodecType: cudaVideoCodec,
    /// IN: create with a dummy `1`; the real count is returned from the
    /// sequence callback (`>1` return).
    pub ulMaxNumDecodeSurfaces: c_uint,
    /// IN: timestamp units in Hz (0 = default = 10 MHz).
    pub ulClockRate: c_uint,
    /// IN: % error threshold (0-100) for calling `pfnDecodePicture`.
    pub ulErrorThreshold: c_uint,
    /// IN: max display-queue delay: 0 = low latency, 2-4 = throughput.
    pub ulMaxDisplayDelay: c_uint,
    /// C bitfield word: `bAnnexb : 1` (AV1 **Annex-B temporal-unit framing
    /// only**, not H.26x — leave 0), `bMemoryOptimize : 1`, reserved : 30.
    pub bit_fields: u32,
    pub uReserved1: [c_uint; 4],
    /// IN: user data handed to every callback.
    pub pUserData: *mut c_void,
    pub pfnSequenceCallback: PFNVIDSEQUENCECALLBACK,
    pub pfnDecodePicture: PFNVIDDECODECALLBACK,
    pub pfnDisplayPicture: PFNVIDDISPLAYCALLBACK,
    pub pfnGetOperatingPoint: PFNVIDOPPOINTCALLBACK,
    pub pfnGetSEIMsg: PFNVIDSEIMSGCALLBACK,
    pub pvReserved2: [*mut c_void; 5],
    /// IN, optional: out-of-band sequence header (≤ 1024 bytes) — feed the
    /// same bytes as the first packet too; the packet feed is the mechanism
    /// that reliably works.
    pub pExtVideoInfo: *mut CUVIDEOFORMATEX,
}

bitfield_accessors!(CUVIDPARSERPARAMS {
    /// AV1 Annex-B temporal-unit framing (NOT H.26x Annex-B — leave 0).
    bAnnexb / set_bAnnexb: bit_fields[0, 1];
    /// Minimum-picIdx DPB memory optimization (perf may be impacted).
    bMemoryOptimize / set_bMemoryOptimize: bit_fields[1, 1];
});

/// `CUVIDSOURCEDATAPACKET` — input to `cuvidParseVideoData`.
///
/// **`c_ulong`-audited**: `flags` and `payload_size` are C `unsigned long`
/// (4 bytes Win64 / 8 bytes Linux).
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct CUVIDSOURCEDATAPACKET {
    /// IN: `CUVID_PKT_*` combination.
    pub flags: c_ulong,
    /// IN: payload bytes (may be 0 with `CUVID_PKT_ENDOFSTREAM`).
    pub payload_size: c_ulong,
    /// IN: payload (may be NULL with `CUVID_PKT_ENDOFSTREAM`).
    pub payload: *const c_uchar,
    /// IN: presentation timestamp (10 MHz clock), valid only with
    /// `CUVID_PKT_TIMESTAMP`.
    pub timestamp: CUvideotimestamp,
}

// ============================================================================
// Entry-point signatures (consumed by loader.rs)
// ============================================================================
//
// The legacy `cuvidCreateVideoSource*` family (built-in demuxer) is
// deliberately NOT declared — callers demux themselves and feed packets
// to the parser via `cuvidParseVideoData`.

pub type tcuvidGetDecoderCaps = unsafe extern "C" fn(pdc: *mut CUVIDDECODECAPS) -> CUresult;
pub type tcuvidCreateDecoder =
    unsafe extern "C" fn(phDecoder: *mut CUvideodecoder, pdci: *mut CUVIDDECODECREATEINFO) -> CUresult;
pub type tcuvidDestroyDecoder = unsafe extern "C" fn(hDecoder: CUvideodecoder) -> CUresult;
pub type tcuvidDecodePicture =
    unsafe extern "C" fn(hDecoder: CUvideodecoder, pPicParams: *mut CUVIDPICPARAMS) -> CUresult;
pub type tcuvidGetDecodeStatus = unsafe extern "C" fn(
    hDecoder: CUvideodecoder,
    nPicIdx: c_int,
    pDecodeStatus: *mut CUVIDGETDECODESTATUS,
) -> CUresult;
pub type tcuvidReconfigureDecoder =
    unsafe extern "C" fn(hDecoder: CUvideodecoder, pDecReconfigParams: *mut CUVIDRECONFIGUREDECODERINFO) -> CUresult;
/// The 64-bit map entry point — the unsuffixed `cuvidMapVideoFrame` symbol is
/// the 32-bit ABI and must never be resolved on 64-bit targets.
pub type tcuvidMapVideoFrame64 = unsafe extern "C" fn(
    hDecoder: CUvideodecoder,
    nPicIdx: c_int,
    pDevPtr: *mut c_ulonglong,
    pPitch: *mut c_uint,
    pVPP: *mut CUVIDPROCPARAMS,
) -> CUresult;
/// The 64-bit unmap entry point (see [`tcuvidMapVideoFrame64`]).
pub type tcuvidUnmapVideoFrame64 = unsafe extern "C" fn(hDecoder: CUvideodecoder, DevPtr: c_ulonglong) -> CUresult;
pub type tcuvidCtxLockCreate = unsafe extern "C" fn(pLock: *mut CUvideoctxlock, ctx: CUcontext) -> CUresult;
pub type tcuvidCtxLockDestroy = unsafe extern "C" fn(lck: CUvideoctxlock) -> CUresult;
pub type tcuvidCtxLock = unsafe extern "C" fn(lck: CUvideoctxlock, reserved_flags: c_uint) -> CUresult;
pub type tcuvidCtxUnlock = unsafe extern "C" fn(lck: CUvideoctxlock, reserved_flags: c_uint) -> CUresult;
pub type tcuvidCreateVideoParser =
    unsafe extern "C" fn(pObj: *mut CUvideoparser, pParams: *mut CUVIDPARSERPARAMS) -> CUresult;
pub type tcuvidParseVideoData =
    unsafe extern "C" fn(obj: CUvideoparser, pPacket: *mut CUVIDSOURCEDATAPACKET) -> CUresult;
pub type tcuvidDestroyVideoParser = unsafe extern "C" fn(obj: CUvideoparser) -> CUresult;
