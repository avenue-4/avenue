//! The game's commands the classic buttons send, and the conversions of the simulator's fields for the HUD.

// The commands the classic buttons and keys send.

pub(super) const CMD_PAUSE_TOGGLE: u32 = 1_788_042_413;
pub(super) const CMD_SPEED: [u32; 3] = [1_788_042_416, 1_788_042_418, 1_788_042_421];
pub(super) const CMD_MODE_GOD: u32 = 1_788_042_292;
pub(super) const CMD_MODE_MAYOR: u32 = 1_788_042_404;
pub(super) const CMD_MODE_MY_SIM: u32 = 1_788_042_408;
pub(super) const CMD_QUERY: u32 = 1_788_042_483;
pub(super) const CMD_BULLDOZE: u32 = 1_788_042_550;
pub(super) const CMD_CANCEL_TOOL: u32 = 1_788_042_481;

/// The demand simulator's whole-city region and the demand types summed into each bar (R, C, I).
pub(super) const DEMAND_REGION: u32 = 0x20000;
pub(super) const DEMAND_TYPES: [&[u32]; 3] =
    [&[0x1010, 0x1020, 0x1030], &[0x3110, 0x3120, 0x3130, 0x3320, 0x3330], &[0x4100, 0x4200, 0x4300, 0x4400]];

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The date as the status bar shows it: `Mar 2004`.
#[must_use]
pub fn date_label(month: i32, year: i32) -> String {
    let name = usize::try_from(month - 1).ok().and_then(|m| MONTHS.get(m)).copied().unwrap_or("?");
    format!("{name} {year}")
}

/// The HUD's speed (0 paused, 1 slow, 2 medium, 3 fast) from the simulator's pause flag and speed.
#[must_use]
pub fn speed_of(paused: bool, sim_speed: i32) -> u8 {
    match (paused, sim_speed) {
        (true, _) => 0,
        (false, i32::MIN..=0) => 1,
        (false, 1) => 2,
        (false, _) => 3,
    }
}

/// The mayor rating as a 0..=100 score; the game keeps it as -100..=100.
#[must_use]
pub fn rating_score(raw: i32) -> i32 {
    (raw.clamp(-100, 100) + 100) / 2
}

/// One demand bar, -1 (full negative) ..= 1 (full positive), on the classic meter's curve: the mean of the linear
/// and the logarithmic share of the demand in its range.
#[must_use]
pub fn demand_fraction(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        return 0.0;
    }
    let (magnitude, limit) = if value > 0.0 { (value, max) } else { (-value, -min) };
    if !limit.is_finite() || limit <= 0.0 {
        return 0.0;
    }
    let linear = magnitude / limit;
    let curved = if magnitude > 1.0 && limit > 1.0 { magnitude.ln() / limit.ln() } else { linear };
    let fraction = ((curved + linear) * 0.5).clamp(0.0, 1.0);
    if value > 0.0 { fraction } else { -fraction }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// speed setting, the three settings are 1..=3, and the rating the game keeps as -100..=100 is a 0..=100 score.
    #[test]
    fn simulator_fields_map_to_the_snapshot() {
        assert_eq!(speed_of(true, 2), 0);
        assert_eq!((speed_of(false, 0), speed_of(false, 1), speed_of(false, 2)), (1, 2, 3));
        assert_eq!(date_label(3, 2004), "Mar 2004");
        assert_eq!(date_label(13, 2004), "? 2004");
        assert_eq!((rating_score(-100), rating_score(0), rating_score(100), rating_score(500)), (0, 50, 100, 100));
        assert_eq!(demand_fraction(0.0, -100.0, 100.0), 0.0);
        assert_eq!(demand_fraction(100.0, -100.0, 100.0), 1.0);
        assert_eq!(demand_fraction(-100.0, -100.0, 100.0), -1.0);
        assert!(demand_fraction(10.0, -100.0, 100.0) > 0.1, "the meter's curve lifts small demands");
        assert_eq!(demand_fraction(5.0, 0.0, 0.0), 0.0);
    }
}
