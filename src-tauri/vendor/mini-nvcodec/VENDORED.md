# mini-nvcodec, vendored

This is mini-nvcodec 0.1.0 from crates.io (MIT OR Apache-2.0), copied here so
Desklasso can reach the hardware encoder on older NVIDIA cards.

The published crate negotiates NVENC API 12.0 to 13.1, which needs driver R520
or newer. Kepler cards (GeForce 600 and 700 series, GT 710/730 GK208) stopped
getting drivers at R470, which tops out at API 11.1, so the crate reported "driver
too old" and Desklasso fell back to the CPU.

The only change is in `src/nvenc_ver.rs` (and the floor wording in
`src/loader.rs`): a `V11_1` rung at the bottom of `API_VERSION_LADDER`, with the
`_VER` stamps from FFmpeg's nv-codec-headers `sdk/11.1` branch. Every struct
Desklasso passes (`NV_ENC_INITIALIZE_PARAMS`, `NV_ENC_CONFIG`, `NV_ENC_CONFIG_H264`,
`NV_ENC_RC_PARAMS`, `NV_ENC_PIC_PARAMS`, `NV_ENC_LOCK_BITSTREAM`,
`NV_ENC_REGISTER_RESOURCE`, `NV_ENC_MAP_INPUT_RESOURCE`, the function list)
has the same field offsets at 11.1 as at 12.0; 12.0 only added fields in
reserved space. The build script, examples, ABI-check test and SDK headers of
the published crate are left out.
