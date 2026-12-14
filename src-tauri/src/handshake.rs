use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Desktop,
    Mobile,
    Handheld,
}

/// Optional limits in the reliable ClientCapabilities message. Zero means
/// unknown. max_decode_mbps is measured in megabits per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientDisplay {
    pub device_type: DeviceType,
    pub screen_width: u16,
    pub screen_height: u16,
    pub max_refresh_hz: u16,
    pub max_decode_mbps: u16,
    pub supports_haptics: bool,
    #[serde(default)]
    pub hevc_main10: bool,
    #[serde(default)]
    pub hevc_444: bool,
}

impl ClientDisplay {
    /// Applies only the limits that cannot be worked around: the client's
    /// display refresh rate caps presentation. The stream size is *not*
    /// clamped to the client's screen, because the resolution the host selects
    /// is the resolution the client receives and displays (scaled by the
    /// client's own renderer when the panel is smaller).
    pub fn constrain(&self, width: u32, height: u32, fps: u16) -> (u32, u32, u16) {
        let _ = (self.screen_width, self.screen_height, self.device_type);
        let fps = if self.max_refresh_hz >= 30 {
            fps.min(self.max_refresh_hz)
        } else {
            fps
        };
        (width, height, fps)
    }
}

/// Picks the host monitor mode for "Match the viewer's screen". A viewer whose
/// screen has the shape of the requested size keeps that size. A viewer with
/// another shape (a 4:3 or 16:10 tablet, a 20:9 phone) gets the advertised mode
/// at `hz` whose shape is closest to its screen, no larger in area than the
/// requested size; the largest such mode wins a tie. `None` keeps the request.
pub fn pick_display_mode(
    modes: &[(u32, u32, u32)],
    viewer: (u32, u32),
    requested: (u32, u32),
    hz: u32,
) -> Option<(u32, u32, u32)> {
    fn shape((width, height): (u32, u32)) -> Option<f64> {
        let (long, short) = (width.max(height), width.min(height));
        (short != 0).then(|| f64::from(long) / f64::from(short))
    }
    let viewer_shape = shape(viewer)?;
    let requested_shape = shape(requested)?;
    if (viewer_shape - requested_shape).abs() < 0.02 {
        return None;
    }
    let ceiling = u64::from(requested.0) * u64::from(requested.1);
    let area = |(width, height, _): &(u32, u32, u32)| u64::from(*width) * u64::from(*height);
    let distance = |(width, height, _): &(u32, u32, u32)| {
        shape((*width, *height)).map_or(f64::MAX, |mode| (mode - viewer_shape).abs())
    };
    let best = modes
        .iter()
        .filter(|mode| mode.2 == hz && area(mode) <= ceiling && mode.0 >= mode.1)
        .min_by(|a, b| {
            let (da, db) = (distance(a), distance(b));
            if (da - db).abs() < 0.01 {
                area(b).cmp(&area(a))
            } else {
                da.total_cmp(&db)
            }
        })?;
    // Only move off the requested size when the mode is a closer fit.
    (distance(best) + 0.01 < (requested_shape - viewer_shape).abs()).then_some(*best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_resolution_is_kept_and_only_refresh_caps_the_cadence() {
        let phone = ClientDisplay {
            device_type: DeviceType::Mobile,
            screen_width: 1080,
            screen_height: 2400,
            max_refresh_hz: 90,
            max_decode_mbps: 0,
            supports_haptics: true,
            hevc_main10: false,
            hevc_444: false,
        };
        // A 4K host selection stays 4K: the client scales it to its own panel.
        assert_eq!(phone.constrain(3840, 2160, 120), (3840, 2160, 90));
        let mut legacy = serde_json::to_value(phone).unwrap();
        assert_eq!(legacy.get("hevc444"), Some(&serde_json::Value::Bool(false)));
        legacy.as_object_mut().unwrap().remove("hevc444");
        let legacy: ClientDisplay = serde_json::from_value(legacy).unwrap();
        assert!(!legacy.hevc_444);
        assert_eq!(phone.constrain(1280, 720, 60), (1280, 720, 60));
    }

    #[test]
    fn display_mode_follows_the_viewer_screen_shape() {
        let modes = [
            (3840, 2160, 60),
            (2560, 1600, 60),
            (2560, 1440, 60),
            (1920, 1440, 60),
            (1920, 1200, 60),
            (1920, 1080, 60),
            (1600, 1200, 60),
            (1280, 960, 60),
            (1920, 1200, 144),
        ];
        // A 16:9 viewer keeps the requested size.
        assert_eq!(pick_display_mode(&modes, (1080, 1920), (1920, 1080), 60), None);
        // A 16:10 tablet held either way gets the 16:10 mode that fits.
        assert_eq!(pick_display_mode(&modes, (1600, 2560), (2560, 1440), 60), Some((1920, 1200, 60)));
        // Without a closer shape under the ceiling, the request stays.
        assert_eq!(pick_display_mode(&modes, (1600, 2560), (1920, 1080), 60), None);
        assert_eq!(pick_display_mode(&modes, (2560, 1600), (2560, 1440), 60), Some((1920, 1200, 60)));
        // A 4:3 iPad-shaped screen gets the largest 4:3 mode under the ceiling.
        assert_eq!(pick_display_mode(&modes, (2048, 1536), (2560, 1440), 60), Some((1920, 1440, 60)));
        // The refresh rate has to match, and nothing above the ceiling is used.
        assert_eq!(pick_display_mode(&modes, (2560, 1600), (2560, 1440), 144), Some((1920, 1200, 144)));
        assert_eq!(pick_display_mode(&modes, (2560, 1600), (2560, 1440), 75), None);
        // An unknown viewer screen keeps the request.
        assert_eq!(pick_display_mode(&modes, (0, 0), (1920, 1080), 60), None);
    }
}
