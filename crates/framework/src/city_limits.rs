//! The widest city: the original game's, the engine's own cap, and the one in force now.
//!
//! The limit in force follows the published rule values ([`crate::extension::rules`]): `max_city_side` and
//! `max_region_units`, kept between the original game's limit and the engine's cap. With no mod running the limit is
//! the original game's: 256 cells (4 region units) a side.

use crate::extension::rules;

/// The widest city side of the original game, in cells.
pub const ORIGINAL_MAX_CITY_CELLS: u32 = 256;
/// The most region units a city of the original game spans per side.
pub const ORIGINAL_MAX_REGION_UNITS: u32 = 4;
/// The widest city side the engine opens, in cells: the traffic and path-finding keys pack a cell into 10 bits per
/// axis.
pub const ENGINE_MAX_CITY_CELLS: u32 = 1024;
/// The most region units a city the engine opens spans per side.
pub const ENGINE_MAX_REGION_UNITS: u32 = 16;

/// The widest city side in force, in cells.
#[must_use]
pub fn active_max_city_side() -> u32 {
    rules::with_current(|r| r.max_city_side).clamp(ORIGINAL_MAX_CITY_CELLS, ENGINE_MAX_CITY_CELLS)
}

/// The most region units a city spans per side now.
#[must_use]
pub fn active_max_region_units() -> u32 {
    rules::with_current(|r| r.max_region_units).clamp(ORIGINAL_MAX_REGION_UNITS, ENGINE_MAX_REGION_UNITS)
}

/// Whether a city of `cells_x` × `cells_z` cells is wider, on either side, than the original game opens.
#[must_use]
pub fn exceeds_original_city_size(cells_x: u32, cells_z: u32) -> bool {
    cells_x > ORIGINAL_MAX_CITY_CELLS || cells_z > ORIGINAL_MAX_CITY_CELLS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::rules::RuleSet;

    fn publish_limits(max_city_side: u32, max_region_units: u32) {
        rules::publish(RuleSet { max_city_side, max_region_units, ..RuleSet::default() });
    }

    /// Behaviour: the engine's cap is 16 region units of 64 cells, and the original's 4.
    /// Why: city sides are whole region units.
    #[test]
    fn the_limits_are_whole_region_units() {
        assert_eq!(ORIGINAL_MAX_CITY_CELLS, ORIGINAL_MAX_REGION_UNITS * 64);
        assert_eq!(ENGINE_MAX_CITY_CELLS, ENGINE_MAX_REGION_UNITS * 64);
    }

    /// Behaviour: with no mod the limit in force is the original's.
    /// Why: the original game opens cities up to 256 cells (4 region units) a side.
    #[test]
    fn with_no_mod_the_limit_is_the_original() {
        let _only = rules::exclusive();
        assert_eq!(active_max_city_side(), 256);
        assert_eq!(active_max_region_units(), 4);
    }

    /// Behaviour: a published limit between the original's and the engine's is in force as is; one below the
    /// original is the original, one past the engine's cap is the cap.
    /// Why: a rule may only widen cities, and never past what the simulators address.
    #[test]
    fn the_published_limit_is_clamped() {
        let _only = rules::exclusive();
        publish_limits(512, 8);
        assert_eq!(active_max_city_side(), 512);
        assert_eq!(active_max_region_units(), 8);
        publish_limits(1024, 16);
        assert_eq!(active_max_city_side(), 1024);
        assert_eq!(active_max_region_units(), 16);
        publish_limits(64, 1);
        assert_eq!(active_max_city_side(), 256);
        assert_eq!(active_max_region_units(), 4);
        publish_limits(1088, 17);
        assert_eq!(active_max_city_side(), 1024);
        assert_eq!(active_max_region_units(), 16);
        publish_limits(u32::MAX, u32::MAX);
        assert_eq!(active_max_city_side(), 1024);
        assert_eq!(active_max_region_units(), 16);
        publish_limits(0, 0);
        assert_eq!(active_max_city_side(), 256);
        assert_eq!(active_max_region_units(), 4);
        rules::reset();
        assert_eq!(active_max_city_side(), 256);
        assert_eq!(active_max_region_units(), 4);
    }

    /// Behaviour: a city exceeds the original size when either side is past 256 cells, whatever the limit in force.
    /// Why: such a city cannot be opened by the original game, so its save is marked.
    #[test]
    fn exceeds_original_city_size_is_either_side_past_256() {
        let _only = rules::exclusive();
        assert!(!exceeds_original_city_size(256, 256));
        assert!(!exceeds_original_city_size(64, 128));
        assert!(!exceeds_original_city_size(0, 0));
        assert!(exceeds_original_city_size(257, 256));
        assert!(exceeds_original_city_size(256, 257));
        assert!(exceeds_original_city_size(1024, 1024));
        publish_limits(1024, 16);
        assert!(!exceeds_original_city_size(256, 256), "the limit in force does not move the original");
        assert!(exceeds_original_city_size(512, 64));
    }
}
