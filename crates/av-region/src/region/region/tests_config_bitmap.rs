//! The region reads back the `config.bmp` encodings past the original's: the classic white 8×8 block, anchored
//! rectangles of any size up to the whole region, and the original's red, green and blue squares. These encodings
//! exist only in Avenue; with no `max_region_units` rule the region reads exactly what the original reads.

use super::config_bitmap::{
    ANCHOR, ANCHOR_ENDS_COLUMN, ANCHOR_ENDS_ROW, BODY, COLUMN_END, CityLocation, ROW_END, WHITE, scan_city_locations,
};
use super::*;

fn loc(x: i32, y: i32, width: i32, height: i32) -> CityLocation {
    CityLocation { x, y, width, height }
}

/// A `w` × `h` grid of black pixels.
struct Grid {
    w: u32,
    h: u32,
    pixels: Vec<(u8, u8, u8)>,
}

impl Grid {
    fn new(w: u32, h: u32) -> Self {
        Self { w, h, pixels: vec![(0, 0, 0); (w * h) as usize] }
    }

    fn set(&mut self, x: u32, y: u32, rgb: (u8, u8, u8)) {
        let at = (y * self.w + x) as usize;
        self.pixels[at] = rgb;
    }

    fn pixel(&self, x: u32, y: u32) -> Option<(u8, u8, u8)> {
        self.pixels.get((y * self.w + x) as usize).copied()
    }

    /// Paints the giant block of `width` × `height` units at `(x, y)` the way the encoding is read: white for the
    /// classic 8×8, else an anchor, a row end, a column end and body pixels.
    fn block(&mut self, x: u32, y: u32, width: u32, height: u32) {
        if (width, height) == (8, 8) {
            for (px, py) in (0..width).flat_map(|i| (0..height).map(move |j| (i, j))) {
                self.set(x + px, y + py, WHITE);
            }
            return;
        }
        for (px, py) in (0..width).flat_map(|i| (0..height).map(move |j| (i, j))) {
            self.set(x + px, y + py, BODY);
        }
        if width > 1 {
            self.set(x + width - 1, y, ROW_END);
        }
        if height > 1 {
            self.set(x, y + height - 1, COLUMN_END);
        }
        let flags = if width == 1 { ANCHOR_ENDS_ROW } else { 0 } | if height == 1 { ANCHOR_ENDS_COLUMN } else { 0 };
        self.set(x, y, (ANCHOR.0, ANCHOR.1 | flags, ANCHOR.2));
    }

    /// A square of an original colour: red 1×1, green 2×2, blue 4×4.
    fn square(&mut self, x: u32, y: u32, side: u32, rgb: (u8, u8, u8)) {
        for (px, py) in (0..side).flat_map(|i| (0..side).map(move |j| (i, j))) {
            self.set(x + px, y + py, rgb);
        }
    }

    fn read(&self, giant: bool) -> Vec<CityLocation> {
        scan_city_locations(i64::from(self.w), i64::from(self.h), giant, &|x, y| self.pixel(x, y))
    }
}

/// A 32 × 16 region holding a 10×6 block, a 12×12 block, the classic 8×8, a 1×7 block and a blue 4×4 square.
fn mixed_region() -> Grid {
    let mut g = Grid::new(32, 16);
    g.block(0, 0, 10, 6);
    g.block(10, 0, 12, 12);
    g.block(22, 0, 8, 8);
    g.block(30, 0, 1, 7);
    g.square(0, 6, 4, (0, 0, 255));
    g
}

/// Behaviour: the classic 8×8 block (all white) reads back as one 8×8 location of size class 3.
/// Why: the white encoding is the default block; the region must place it as before.
#[test]
fn classic_8x8_round_trips() {
    let mut g = Grid::new(8, 8);
    g.block(0, 0, 8, 8);
    assert_eq!(g.read(true), [loc(0, 0, 8, 8)]);
    assert_eq!(loc(0, 0, 8, 8).size_class(), 3);
}

/// Behaviour: anchored blocks of other sizes read back with their true width and height, one unit wide or tall
/// included.
/// Why: a power-of-two reader would lose them.
#[test]
fn anchored_blocks_round_trip() {
    for (w, h) in [(12, 12), (16, 16), (10, 6), (6, 10), (1, 7), (7, 1), (2, 9)] {
        let mut g = Grid::new(16, 16);
        g.block(0, 0, w, h);
        assert_eq!(g.read(true), [loc(0, 0, i32::try_from(w).unwrap(), i32::try_from(h).unwrap())], "{w}x{h}");
    }
}

/// Behaviour: two blocks side by side read as two, and the original squares keep their colours' sizes.
/// Why: the walk never leaves its block, so neighbours never run into each other.
#[test]
fn neighbours_and_original_squares_read_separately() {
    let found = mixed_region().read(true);
    for want in [loc(0, 0, 10, 6), loc(10, 0, 12, 12), loc(22, 0, 8, 8), loc(30, 0, 1, 7), loc(0, 6, 4, 4)] {
        assert!(found.contains(&want), "{want:?} in {found:?}");
    }
    assert_eq!(found.len(), 5);
    assert_eq!(mixed_region().read(false), [loc(0, 6, 4, 4)], "the original reads only its squares");
}

/// Behaviour: the region stores a giant location under its size class and reports its true extent.
/// Why: the location list keeps the original's record layout; the extent lives beside it.
#[test]
fn region_keeps_size_classes_and_true_extents() {
    let _rules = rule(16);
    let g = mixed_region();
    let r = RegionImpl::new();
    r.parse_city_locations_from(32, 16, &|x, y| g.pixel(x, y));
    assert_eq!(r.city_location_rects(), g.read(true));
    let classes: Vec<_> = r.locations.borrow().iter().map(|l| (l.x, l.y, l.size)).collect();
    assert!(classes.contains(&(10, 0, 3)), "12x12 keeps class 3: {classes:?}");
    assert!(classes.contains(&(0, 0, 2)), "10x6 keeps class 2: {classes:?}");
    assert!(classes.contains(&(0, 6, 2)), "a blue square keeps class 2: {classes:?}");
}

/// Publishes a rule set whose `max_region_units` is `units`.
fn rule(units: u32) -> impl Drop {
    crate::test_support::publish_rules(framework::extension::RuleSet {
        max_region_units: units,
        ..framework::extension::RuleSet::default()
    })
}

/// Behaviour: a giant location takes only a city at its corner with its exact width and height; a city elsewhere
/// inside the block, or of another size, is not placed. Original squares keep the original rule (corner and width).
/// Why: a giant city file must land on the block painted for it, never on part of it.
#[test]
fn giant_locations_take_only_a_city_of_their_exact_rectangle() {
    let _rules = rule(16);
    let g = mixed_region();
    let r = RegionImpl::new();
    r.parse_city_locations_from(32, 16, &|x, y| g.pixel(x, y));
    assert!(r.location_takes_city(0, 0, 10, 6));
    assert!(!r.location_takes_city(0, 0, 10, 10), "taller than the block");
    assert!(!r.location_takes_city(0, 0, 6, 6), "narrower than the block");
    assert!(!r.location_takes_city(4, 2, 4, 4), "inside the block, not at its corner");
    assert!(r.location_takes_city(10, 0, 12, 12));
    assert!(r.location_takes_city(22, 0, 8, 8));
    assert!(r.location_takes_city(30, 0, 1, 7));
    assert!(r.location_takes_city(0, 6, 4, 4), "an original square");
    assert!(r.location_takes_city(0, 6, 4, 1), "an original square checks the width only, as the original");
    assert!(!r.location_takes_city(1, 6, 1, 1), "inside an original square");
}

/// Behaviour: with no rule the region keeps no giant extent and places no giant city.
/// Why: vanilla parity; a giant city file then stays in place.
#[test]
fn default_rules_place_no_large_city() {
    let _rules = crate::test_support::publish_rules(framework::extension::RuleSet::default());
    let g = mixed_region();
    let r = RegionImpl::new();
    r.parse_city_locations_from(32, 16, &|x, y| g.pixel(x, y));
    assert!(r.giant_locations.borrow().is_empty());
    assert!(!r.location_takes_city(0, 0, 10, 6));
    assert!(!r.location_takes_city(22, 0, 8, 8));
    assert!(r.location_takes_city(0, 6, 4, 4));
}

/// The locations a region reads from [`mixed_region`] with `max_region_units` published.
fn region_reads_with_rule(max_region_units: u32) -> Vec<CityLocation> {
    let _rules = rule(max_region_units);
    let g = mixed_region();
    let r = RegionImpl::new();
    r.parse_city_locations_from(32, 16, &|x, y| g.pixel(x, y));
    r.city_location_rects()
}

/// Behaviour: the `max_region_units` rule lets the region read the giant encodings up to that many units a side: at
/// 16 every block of the mixed region reads; at 8 the classic white block and the blocks up to 8 units read and the
/// wider ones do not; at the original's 4 only the original squares read.
/// Why: a mod raises the city size limit through the rule values, and with none the region reads exactly what the
/// original reads.
#[test]
fn the_region_units_rule_reads_the_blocks_up_to_its_limit() {
    assert_eq!(region_reads_with_rule(16), mixed_region().read(true));
    let eight = region_reads_with_rule(8);
    for want in [loc(22, 0, 8, 8), loc(30, 0, 1, 7), loc(0, 6, 4, 4)] {
        assert!(eight.contains(&want), "{want:?} in {eight:?}");
    }
    assert!(eight.iter().all(|l| l.width <= 8 && l.height <= 8), "{eight:?}");
    assert_eq!(region_reads_with_rule(4), mixed_region().read(false));
}

/// Behaviour: the region units in force are the rule's; the original's 4 with none.
#[test]
fn the_region_units_limit_follows_the_rule() {
    use framework::city_limits::{ENGINE_MAX_REGION_UNITS, ORIGINAL_MAX_REGION_UNITS};
    for rule_units in [ORIGINAL_MAX_REGION_UNITS, ENGINE_MAX_REGION_UNITS] {
        let _rules = rule(rule_units);
        assert_eq!(config_bitmap::region_units_limit(), rule_units);
    }
}
