//! Thermal storage spectrum: six color stops interpolated in Rust so the same
//! palette drives folder rows, drive capacity bars, and inspector breakdowns.
//!
//! Stops follow the product spec:
//!   0–5%    Emerald / Mint Green
//!   5–15%   Teal / Cyan-Green
//!   15–30%  Vibrant Sky Blue
//!   30–50%  Deep Indigo / Cobalt
//!   50–75%  Warm Amber / Golden Yellow
//!   75–100% Crimson / Coral Red

use slint::Color;

/// Color stops at the boundaries of each tier.
const STOPS: [(f32, (u8, u8, u8)); 7] = [
    (0.0, (16, 185, 129)),  // emerald
    (5.0, (16, 185, 129)),  // emerald band
    (15.0, (6, 182, 212)),  // teal
    (30.0, (59, 130, 246)), // sky blue
    (50.0, (99, 102, 241)), // indigo
    (75.0, (245, 158, 11)), // amber
    (100.0, (239, 68, 68)), // crimson
];

/// Interpolates the thermal spectrum for a 0–100 share value.
pub fn thermal_color(ratio_percent: f32) -> Color {
    let ratio = ratio_percent.clamp(0.0, 100.0);
    let mut lower = STOPS[0];
    let mut upper = STOPS[STOPS.len() - 1];
    for window in STOPS.windows(2) {
        if ratio >= window[0].0 && ratio <= window[1].0 {
            lower = window[0];
            upper = window[1];
            break;
        }
    }
    let span = upper.0 - lower.0;
    let t = if span <= f32::EPSILON {
        0.0
    } else {
        ((ratio - lower.0) / span).clamp(0.0, 1.0)
    };
    let mix = |a: u8, b: u8| -> u8 {
        (a as f32 + (b as f32 - a as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::from_rgb_u8(
        mix(lower.1.0, upper.1.0),
        mix(lower.1.1, upper.1.1),
        mix(lower.1.2, upper.1.2),
    )
}

/// Human-readable tier label for the inspector and details pane.
pub fn thermal_tier(ratio_percent: f32) -> &'static str {
    match ratio_percent.clamp(0.0, 100.0) {
        value if value < 5.0 => "Extremely light",
        value if value < 15.0 => "Light",
        value if value < 30.0 => "Mid-ground",
        value if value < 50.0 => "Approaching heavy",
        value if value < 75.0 => "Heavy — warning",
        _ => "Dominant storage",
    }
}

/// Zero-based tier index (0–5) for badges and tests.
pub fn thermal_tier_index(ratio_percent: f32) -> i32 {
    match ratio_percent.clamp(0.0, 100.0) {
        value if value < 5.0 => 0,
        value if value < 15.0 => 1,
        value if value < 30.0 => 2,
        value if value < 50.0 => 3,
        value if value < 75.0 => 4,
        _ => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_emerald_and_ends_crimson() {
        assert_eq!(thermal_color(0.0), Color::from_rgb_u8(16, 185, 129));
        assert_eq!(thermal_color(100.0), Color::from_rgb_u8(239, 68, 68));
    }

    #[test]
    fn interpolates_between_stops() {
        let midpoint = thermal_color(40.0);
        assert!(midpoint.red() > 70);
        assert!(midpoint.blue() > 230);
        assert!(midpoint.green() < 160);
    }

    #[test]
    fn clamps_out_of_range() {
        assert_eq!(thermal_color(-50.0), thermal_color(0.0));
        assert_eq!(thermal_color(500.0), thermal_color(100.0));
    }

    #[test]
    fn tier_labels_cover_the_spectrum() {
        assert_eq!(thermal_tier(1.0), "Extremely light");
        assert_eq!(thermal_tier(10.0), "Light");
        assert_eq!(thermal_tier(20.0), "Mid-ground");
        assert_eq!(thermal_tier(40.0), "Approaching heavy");
        assert_eq!(thermal_tier(60.0), "Heavy — warning");
        assert_eq!(thermal_tier(90.0), "Dominant storage");
    }
}
