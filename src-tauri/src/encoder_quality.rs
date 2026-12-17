//! Rate-control policy for the non-NVENC encoder paths.
//!
//! Media Foundation negotiates the supported rate control and GOP with the vendor MFT.

/// `eAVEncCommonRateControlMode` values.
pub const RC_CBR: u32 = 0;
/// Peak-constrained VBR.
pub const RC_PEAK_CONSTRAINED_VBR: u32 = 1;

/// Seconds between periodic IDRs. The client can always request a keyframe, so a
/// long GOP costs nothing in recovery time but saves the periodic I-frame bit
/// spike, which takes several frame times to send.
const GOP_SECONDS: u32 = 10;
/// Sanity bounds for the GOP on unusual frame rates.
const MIN_GOP: u32 = 30;
const MAX_GOP: u32 = 1440;

/// The `ICodecAPI` values a vendor MFT needs for streaming-quality output.
///
/// Everything here is derived from the *media* parameters (bitrate, frame
/// rate, content intent) rather than from device capability, so an AMD, Intel
/// or software encoder all get the same shape of rate control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MftRateControl {
    /// `CODECAPI_AVEncCommonRateControlMode`.
    pub mode: u32,
    /// `CODECAPI_AVEncCommonMeanBitRate`, bits per second.
    pub mean_bitrate_bps: u32,
    /// `CODECAPI_AVEncCommonMaxBitRate`, bits per second.
    pub max_bitrate_bps: u32,
    /// `CODECAPI_AVEncCommonBufferSize`, in the unit this encoder reads.
    pub buffer_size: u32,
    /// `CODECAPI_AVEncCommonQualityVsSpeed`, 0 (speed) to 100 (quality).
    pub quality_vs_speed: u32,
    /// `CODECAPI_AVEncMPVGOPSize`, in frames.
    pub gop_length: u32,
}

impl MftRateControl {
    /// Rate control for a stream at `bitrate_bps` and `fps`.
    ///
    /// Detail pacing requests a more thorough search from the MFT.
    ///
    /// Measured on real hardware (`gpu_encoders_1080p60_in_real_time`): AMD pads every CBR
    /// frame with filler up to the full rate and reads the buffer in bytes. NVIDIA's and
    /// Microsoft's encoders follow live bitrate changes only in CBR and read bits; reading
    /// them too few made the picture mushy. Intel is untested and gets the latter, where a
    /// wrong unit only means larger bursts.
    pub fn for_stream(bitrate_bps: u32, fps: u16, detail: bool, amd: bool) -> Self {
        let fps = u32::from(fps.max(1));
        let mean = bitrate_bps.max(1);
        Self {
            mode: if amd { RC_PEAK_CONSTRAINED_VBR } else { RC_CBR },
            mean_bitrate_bps: mean,
            max_bitrate_bps: mean,
            buffer_size: buffer_for(mean, fps) / if amd { 8 } else { 1 },
            quality_vs_speed: if detail { 85 } else { 50 },
            gop_length: gop_for(fps),
        }
    }
}

/// Media Foundation fixes the frame rate when streaming starts, and the encoder shares the
/// bitrate over that many frames. At a lower real rate each frame gets a larger share.
pub fn bitrate_at(bitrate_bps: u32, configured_fps: u16, fps: u16) -> u32 {
    let scaled = u64::from(bitrate_bps) * u64::from(configured_fps.max(1)) / u64::from(fps.max(1));
    scaled.min(u64::from(u32::MAX)) as u32
}

/// One frame time of rate budget, like the NVENC path. A larger one lets a single busy
/// frame take several frame times to send, which the viewer sees as a hitch.
fn buffer_for(bitrate_bps: u32, fps: u32) -> u32 {
    (bitrate_bps / fps.max(1)).max(8)
}

fn gop_for(fps: u32) -> u32 {
    (fps.max(1) * GOP_SECONDS).clamp(MIN_GOP, MAX_GOP)
}

/// Threads for Microsoft's software encoder: every core but one. With all of them busy
/// encoding, a slow PC answers network packets late, the viewer's ping swings by tens of
/// milliseconds and it reports an unstable network that is really a busy host.
pub fn software_encoder_threads(cores: usize) -> u32 {
    cores.saturating_sub(1).clamp(1, 64) as u32
}

/// Which low-latency requests a Media Foundation encoder accepted.
///
/// Vendor MFTs advertise `ICodecAPI` support they do not implement, so every
/// request on that path is best-effort. Recording the outcome is the only way
/// to explain a host that is a frame behind: a refused low-latency mode or a
/// rejected B-frame count silently costs reorder delay, and the encoder then
/// looks slow for no visible reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MftLatencyReport {
    /// Whether the transform is a hardware encoder. Decides whether a zero
    /// B-frame count is requested at all.
    pub hardware: bool,
    /// `MF_LOW_LATENCY` on the transform attributes.
    pub low_latency_attribute: bool,
    /// `CODECAPI_AVLowLatencyMode`.
    pub low_latency_mode: bool,
    /// `CODECAPI_AVEncMPVDefaultBPictureCount = 0`.
    pub no_b_frames: bool,
    /// A rate-control mode was accepted (peak-constrained VBR or CBR fallback).
    pub rate_control: bool,
}

impl MftLatencyReport {
    /// The requests made on this path, in report order.
    ///
    /// The B-frame request is only made for hardware encoders. Microsoft's
    /// software encoder already defaults to zero B-frames, and a third-party
    /// software MFT that supports them should keep them: a CPU encoder is
    /// short of bits, not short of 16 ms, so stripping reorder delay there
    /// trades away compression for latency it cannot get back. Counting a
    /// request that was never made would also make the label claim a refusal
    /// that did not happen.
    fn entries(&self) -> Vec<(&'static str, bool)> {
        let mut entries = vec![
            ("MF_LOW_LATENCY", self.low_latency_attribute),
            ("low-latency mode", self.low_latency_mode),
            ("rate control", self.rate_control),
        ];
        if self.hardware {
            entries.push(("zero B-frames", self.no_b_frames));
        }
        entries
    }

    /// Number of requests that apply to this path.
    pub fn total(&self) -> usize {
        self.entries().len()
    }

    /// How many of them the encoder accepted.
    pub fn accepted(&self) -> usize {
        self.entries()
            .into_iter()
            .filter(|(_, accepted)| *accepted)
            .count()
    }

    /// The requests the encoder refused, in report order.
    pub fn rejected(&self) -> Vec<&'static str> {
        self.entries()
            .into_iter()
            .filter(|(_, accepted)| !*accepted)
            .map(|(name, _)| name)
            .collect()
    }

    /// True when every request on this path was accepted.
    pub fn is_complete(&self) -> bool {
        self.entries().into_iter().all(|(_, accepted)| accepted)
    }

    /// Compact description for the pipeline label, e.g. `low-latency 4/4` or
    /// `low-latency 2/4 (low-latency mode, zero B-frames rejected)`.
    pub fn label(&self) -> String {
        let rejected = self.rejected();
        let total = self.total();
        if rejected.is_empty() {
            format!("low-latency {total}/{total}")
        } else {
            format!(
                "low-latency {}/{total} ({} rejected)",
                self.accepted(),
                rejected.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_software_encoder_leaves_a_core_for_the_network() {
        assert_eq!(software_encoder_threads(1), 1);
        assert_eq!(software_encoder_threads(2), 1);
        assert_eq!(software_encoder_threads(4), 3);
        assert_eq!(software_encoder_threads(16), 15);
        assert_eq!(software_encoder_threads(0), 1);
    }

    #[test]
    fn a_lower_frame_rate_gives_each_frame_more_bits() {
        assert_eq!(bitrate_at(12_000_000, 60, 60), 12_000_000);
        assert_eq!(bitrate_at(12_000_000, 60, 30), 24_000_000);
        assert_eq!(bitrate_at(u32::MAX, 144, 30), u32::MAX);
    }

    #[test]
    fn a_fully_applied_latency_report_needs_no_caveat() {
        let report = MftLatencyReport {
            hardware: true,
            low_latency_attribute: true,
            low_latency_mode: true,
            no_b_frames: true,
            rate_control: true,
        };
        assert_eq!(report.total(), 4);
        assert_eq!(report.accepted(), report.total());
        assert!(report.is_complete());
        assert_eq!(report.label(), "low-latency 4/4");
    }

    #[test]
    fn refused_requests_are_named_in_the_label_and_the_log_list() {
        // An encoder that ignores both the low-latency mode and the B-frame
        // count is the exact case that used to be invisible.
        let report = MftLatencyReport {
            hardware: true,
            low_latency_attribute: true,
            low_latency_mode: false,
            no_b_frames: false,
            rate_control: true,
        };
        assert_eq!(report.accepted(), 2);
        assert_eq!(report.total(), 4);
        assert!(!report.is_complete());
        assert_eq!(report.rejected(), vec!["low-latency mode", "zero B-frames"]);
        assert_eq!(
            report.label(),
            "low-latency 2/4 (low-latency mode, zero B-frames rejected)"
        );
    }

    #[test]
    fn a_missing_codec_api_reports_only_the_transform_attribute() {
        // `ICodecAPI` absent: nothing but MF_LOW_LATENCY could be requested.
        let report = MftLatencyReport {
            hardware: true,
            low_latency_attribute: true,
            ..MftLatencyReport::default()
        };
        assert_eq!(report.accepted(), 1);
        assert_eq!(report.total(), 4);
        assert_eq!(report.rejected().len(), 3);
        assert!(report.label().contains("low-latency 1/4"));
    }

    #[test]
    fn the_software_fallback_is_never_judged_on_b_frames() {
        // No B-frame request is made on software, so a false `no_b_frames`
        // must not read as a refusal: 3/3, not 3/4 with a phantom failure.
        let report = MftLatencyReport {
            hardware: false,
            low_latency_attribute: true,
            low_latency_mode: true,
            no_b_frames: false,
            rate_control: true,
        };
        assert_eq!(report.total(), 3);
        assert_eq!(report.accepted(), 3);
        assert!(report.is_complete());
        assert!(report.rejected().is_empty());
        assert_eq!(report.label(), "low-latency 3/3");
    }

    #[test]
    fn a_busy_frame_cannot_outgrow_its_share_of_the_bitrate() {
        let amd = MftRateControl::for_stream(24_000_000, 60, false, true);
        assert_eq!((amd.mode, amd.buffer_size), (RC_PEAK_CONSTRAINED_VBR, 50_000));
        let other = MftRateControl::for_stream(24_000_000, 60, false, false);
        assert_eq!((other.mode, other.buffer_size), (RC_CBR, 400_000));
        assert_eq!(amd.mean_bitrate_bps, 24_000_000);
        assert_eq!(amd.max_bitrate_bps, 24_000_000);
        // Degenerate input must not divide by zero or produce a zero ceiling.
        let tiny = MftRateControl::for_stream(0, 0, false, true);
        assert!(tiny.max_bitrate_bps > 0 && tiny.buffer_size > 0);
    }

    #[test]
    fn gop_is_ten_seconds_and_bounded() {
        assert_eq!(gop_for(60), 600);
        assert_eq!(gop_for(144), MAX_GOP);
        assert_eq!(gop_for(1), MIN_GOP);
        assert_eq!(gop_for(0), MIN_GOP);
    }

    #[test]
    fn detail_pacing_asks_for_the_slower_search() {
        let balanced = MftRateControl::for_stream(20_000_000, 60, false, false);
        let detail = MftRateControl::for_stream(20_000_000, 60, true, false);
        assert!(detail.quality_vs_speed > balanced.quality_vs_speed);
        // Effort is not allowed to exceed the documented 0-100 range.
        assert!(detail.quality_vs_speed <= 100);
    }
}
