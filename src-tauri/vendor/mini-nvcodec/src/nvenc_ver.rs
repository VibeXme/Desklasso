// SPDX-License-Identifier: MIT OR Apache-2.0

//! NVENC API-version ladder + per-vintage struct-version selection.
//!
//! Every NVENC struct's `.version` field must carry the constant **for the
//! API version the session was opened at**, and the per-struct revision
//! numbers are a *set* tied to one SDK vintage — `NV_ENC_LOCK_BITSTREAM_VER`
//! literally zig-zags `2 → 1|bit31 → 2|bit31` across 12.0 → 12.1 → 12.2.
//! Never mix vintages.
//!
//! Strategy (the one rigaya's NVEncC ships): struct *layouts* are declared
//! once from the 13.1 header ([`crate::nvenc_sys`]); at session open the
//! caller iterates [`API_VERSION_LADDER`], rebuilds the function list at
//! that `apiVersion`, calls `nvEncOpenEncodeSessionEx`, and breaks on any
//! status other than `NV_ENC_ERR_INVALID_VERSION`. Every subsequent
//! `.version` is selected through the negotiated [`NvencApiVersion`]. Fields
//! newer than the negotiated version stay zeroed (reserved bytes to older
//! drivers — safe); feature writes are gated on the negotiated version
//! exactly like caps gates.
//!
//! Every value below is verified against FFmpeg's nv-codec-headers
//! (`sdk/12.0`, `sdk/12.1`, `sdk/12.2`, `sdk/13.0` branches + `master` =
//! 13.1), not inferred. The easy one to get wrong by inference:
//! **`NV_ENC_EVENT_PARAMS_VER` is revision 2 at 12.2**, not 1. 13.1 is
//! revision-identical to 13.0 — only the
//! embedded `NVENCAPI_VERSION` changes.

/// One rung of the runtime-negotiation ladder. Ordered newest → oldest in
/// [`API_VERSION_LADDER`].
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NvencApiVersion {
    /// SDK 11.1 — minimum driver 471.41 (Windows) / 470.57.02 (Linux). The
    /// last drivers for Kepler cards (GeForce 600/700, GT 730) stop at R470,
    /// so this rung is the only way their encoder is reached. Every struct
    /// VmaX passes has the same field offsets here as at 12.0 (checked
    /// against FFmpeg's nv-codec-headers `sdk/11.1`); only the `_VER`
    /// stamps differ.
    V11_1,
    /// SDK 12.0 — minimum driver 522.25 (Windows) / 520.56.06 (Linux).
    V12_0,
    /// SDK 12.1 — minimum driver 531.61 / 530.41.03.
    V12_1,
    /// SDK 12.2 — minimum driver 551.76 / 550.54.14.
    V12_2,
    /// SDK 13.0 — minimum driver 570+.
    V13_0,
    /// SDK 13.1 — minimum driver 610+.
    V13_1,
}

/// The runtime-negotiation ladder, newest first. Anything older than 11.1
/// (driver R470) is below the driver floor and not negotiated.
pub const API_VERSION_LADDER: [NvencApiVersion; 6] = [
    NvencApiVersion::V13_1,
    NvencApiVersion::V13_0,
    NvencApiVersion::V12_2,
    NvencApiVersion::V12_1,
    NvencApiVersion::V12_0,
    NvencApiVersion::V11_1,
];

/// `1u32 << 31` — the "extended struct" flag ORed into selected `_VER`
/// constants (per struct, per vintage).
const BIT31: u32 = 1 << 31;

impl NvencApiVersion {
    /// `(major, minor)` of this rung.
    #[inline]
    pub const fn major_minor(self) -> (u32, u32) {
        match self {
            Self::V11_1 => (11, 1),
            Self::V12_0 => (12, 0),
            Self::V12_1 => (12, 1),
            Self::V12_2 => (12, 2),
            Self::V13_0 => (13, 0),
            Self::V13_1 => (13, 1),
        }
    }

    /// `NVENCAPI_VERSION` = `MAJOR | (MINOR << 24)` — the value for
    /// `NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS::apiVersion` and the base of
    /// every struct-version constant.
    #[inline]
    pub const fn nvencapi_version(self) -> u32 {
        let (major, minor) = self.major_minor();
        major | (minor << 24)
    }

    /// The driver-side encoding returned by
    /// `NvEncodeAPIGetMaxSupportedVersion`: `(major << 4) | minor`.
    #[inline]
    pub const fn driver_encoding(self) -> u32 {
        let (major, minor) = self.major_minor();
        (major << 4) | minor
    }

    /// Whether a driver whose `NvEncodeAPIGetMaxSupportedVersion` output is
    /// `driver_max` supports this rung.
    #[inline]
    pub const fn supported_by(self, driver_max: u32) -> bool {
        self.driver_encoding() <= driver_max
    }

    /// `NVENCAPI_STRUCT_VERSION(ver)` =
    /// `NVENCAPI_VERSION | (ver << 16) | (0x7 << 28)` at this rung.
    #[inline]
    pub const fn struct_version(self, ver: u32) -> u32 {
        self.nvencapi_version() | (ver << 16) | (0x7 << 28)
    }

    // ------------------------------------------------------------------
    // Per-struct `_VER` selectors. One line per (struct, vintage) — the
    // whole set comes from that vintage's header, never mixed.
    // ------------------------------------------------------------------

    /// `NV_ENC_INITIALIZE_PARAMS_VER`: 12.0 → 5|b31, 12.1 → 6|b31,
    /// ≥ 12.2 → 7|b31.
    #[inline]
    pub const fn initialize_params_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 => self.struct_version(5) | BIT31,
            Self::V12_1 => self.struct_version(6) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(7) | BIT31,
        }
    }

    /// `NV_ENC_CONFIG_VER`: ≤ 12.1 → 8|b31, ≥ 12.2 → 9|b31.
    #[inline]
    pub const fn config_ver(self) -> u32 {
        match self {
            Self::V11_1 => self.struct_version(7) | BIT31,
            Self::V12_0 | Self::V12_1 => self.struct_version(8) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(9) | BIT31,
        }
    }

    /// `NV_ENC_PIC_PARAMS_VER`: ≤ 12.1 → 6|b31, ≥ 12.2 → 7|b31.
    #[inline]
    pub const fn pic_params_ver(self) -> u32 {
        match self {
            Self::V11_1 => self.struct_version(4) | BIT31,
            Self::V12_0 | Self::V12_1 => self.struct_version(6) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(7) | BIT31,
        }
    }

    /// `NV_ENC_LOCK_BITSTREAM_VER` — the zig-zag: 12.0 → **2 (no bit 31)**,
    /// 12.1 → **1|b31**, ≥ 12.2 → 2|b31.
    #[inline]
    pub const fn lock_bitstream_ver(self) -> u32 {
        match self {
            Self::V11_1 => self.struct_version(1),
            Self::V12_0 => self.struct_version(2),
            Self::V12_1 => self.struct_version(1) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2) | BIT31,
        }
    }

    /// `NV_ENC_REGISTER_RESOURCE_VER`: ≤ 12.1 → 4, ≥ 12.2 → 5.
    #[inline]
    pub const fn register_resource_ver(self) -> u32 {
        match self {
            Self::V11_1 => self.struct_version(3),
            Self::V12_0 | Self::V12_1 => self.struct_version(4),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(5),
        }
    }

    /// `NV_ENC_RECONFIGURE_PARAMS_VER`: ≤ 12.1 → 1|b31, ≥ 12.2 → 2|b31.
    #[inline]
    pub const fn reconfigure_params_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 | Self::V12_1 => self.struct_version(1) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2) | BIT31,
        }
    }

    /// `NV_ENC_PRESET_CONFIG_VER`: ≤ 12.1 → 4|b31, ≥ 12.2 → 5|b31.
    #[inline]
    pub const fn preset_config_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 | Self::V12_1 => self.struct_version(4) | BIT31,
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(5) | BIT31,
        }
    }

    /// `NV_ENC_MAP_INPUT_RESOURCE_VER`: 4 at every supported vintage.
    #[inline]
    pub const fn map_input_resource_ver(self) -> u32 {
        self.struct_version(4)
    }

    /// `NV_ENC_EVENT_PARAMS_VER`: ≤ 12.1 → 1, **≥ 12.2 → 2** (confirmed
    /// against the `sdk/12.2` branch; the header is authoritative).
    #[inline]
    pub const fn event_params_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 | Self::V12_1 => self.struct_version(1),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2),
        }
    }

    /// `NV_ENC_CAPS_PARAM_VER`: 1 everywhere.
    #[inline]
    pub const fn caps_param_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_CREATE_BITSTREAM_BUFFER_VER`: 1 everywhere.
    #[inline]
    pub const fn create_bitstream_buffer_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_CREATE_INPUT_BUFFER_VER`: ≤ 12.1 → 1, ≥ 12.2 → 2.
    #[inline]
    pub const fn create_input_buffer_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 | Self::V12_1 => self.struct_version(1),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2),
        }
    }

    /// `NV_ENC_LOCK_INPUT_BUFFER_VER`: 1 everywhere.
    #[inline]
    pub const fn lock_input_buffer_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_RC_PARAMS_VER`: 1 everywhere.
    #[inline]
    pub const fn rc_params_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER`: 1 everywhere.
    #[inline]
    pub const fn sequence_param_payload_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER`: 1 everywhere.
    #[inline]
    pub const fn open_encode_session_ex_params_ver(self) -> u32 {
        self.struct_version(1)
    }

    /// `NV_ENC_STAT_VER`: ≤ 12.1 → 1, ≥ 12.2 → 2.
    #[inline]
    pub const fn stat_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 | Self::V12_1 => self.struct_version(1),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2),
        }
    }

    /// `NV_ENC_RESTORE_ENCODER_STATE_PARAMS_VER`: 12.1 → 1, ≥ 12.2 → 2.
    /// The entry point does not exist at 12.0 (the function-list slot is
    /// NULL there); calling this selector at `V12_0` is a caller bug.
    #[inline]
    pub const fn restore_encoder_state_params_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 => panic!("nvEncRestoreEncoderState does not exist before API 12.1"),
            Self::V12_1 => self.struct_version(1),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2),
        }
    }

    /// `NV_ENC_LOOKAHEAD_PIC_PARAMS_VER`: 12.1 → 1, ≥ 12.2 → 2. Same 12.0
    /// caveat as [`Self::restore_encoder_state_params_ver`].
    #[inline]
    pub const fn lookahead_pic_params_ver(self) -> u32 {
        match self {
            Self::V11_1 | Self::V12_0 => panic!("nvEncLookaheadPicture does not exist before API 12.1"),
            Self::V12_1 => self.struct_version(1),
            Self::V12_2 | Self::V13_0 | Self::V13_1 => self.struct_version(2),
        }
    }

    /// `NV_ENCODE_API_FUNCTION_LIST_VER`: structure revision 2 at every
    /// supported vintage (only the embedded `NVENCAPI_VERSION` differs) —
    /// this is the constant `NvEncodeAPICreateInstance` validates.
    #[inline]
    pub const fn function_list_ver(self) -> u32 {
        self.struct_version(2)
    }
}
