use super::*;

/// A bitmap of `w` x `h` black pixels with `paint` squares of the given colour.
fn bitmap(w: i64, h: i64, squares: &[(u32, u32, u32, (u8, u8, u8))]) -> impl Fn(u32, u32) -> Option<(u8, u8, u8)> {
    let squares = squares.to_vec();
    move |x, y| {
        let _ = (w, h);
        for &(sx, sy, side, rgb) in &squares {
            if x >= sx && x < sx + side && y >= sy && y < sy + side {
                return Some(rgb);
            }
        }
        Some((0, 0, 0))
    }
}

const WHITE: (u8, u8, u8) = (255, 255, 255);
const BLUE: (u8, u8, u8) = (0, 0, 255);

/// With a `max_region_units` rule, an 8x8 white square is one giant tile of size 3, and the pixels it covers are not scanned again.
#[test]
fn white_square_is_a_size_3_tile_when_the_rule_raises_the_limit() {
    let _g = crate::test_support::publish_rules(framework::extension::RuleSet {
        max_region_units: framework::city_limits::ENGINE_MAX_REGION_UNITS,
        ..framework::extension::RuleSet::default()
    });
    let r = RegionImpl::new();
    r.parse_city_locations_from(16, 16, &bitmap(16, 16, &[(0, 0, 8, WHITE), (8, 0, 4, BLUE)]));
    let locs = r.locations.borrow().clone();
    assert_eq!(locs, vec![Region_cLocation { x: 0, y: 0, size: 3 }, Region_cLocation { x: 8, y: 0, size: 2 }]);
}

/// With no rule, white is rejected as in the original: no tile at all.
#[test]
fn white_square_is_rejected_when_the_rule_is_default() {
    let _g = crate::test_support::publish_rules(framework::extension::RuleSet::default());
    let r = RegionImpl::new();
    r.parse_city_locations_from(16, 16, &bitmap(16, 16, &[(0, 0, 8, WHITE)]));
    assert!(r.locations.borrow().is_empty());
}

/// A white square that sticks out of the bitmap is not a tile.
#[test]
fn white_square_outside_the_bitmap_is_not_a_tile() {
    let _g = crate::test_support::publish_rules(framework::extension::RuleSet {
        max_region_units: framework::city_limits::ENGINE_MAX_REGION_UNITS,
        ..framework::extension::RuleSet::default()
    });
    let r = RegionImpl::new();
    r.parse_city_locations_from(12, 12, &bitmap(12, 12, &[(8, 8, 8, WHITE)]));
    assert!(r.locations.borrow().is_empty());
}

/// Other colours behave the same with the rule on or off.
#[test]
fn other_tiles_are_unchanged_by_the_rule() {
    let squares = [(0, 0, 4, BLUE), (4, 0, 2, (0, 255, 0)), (6, 0, 1, (255, 0, 0))];
    let scan = |on: bool| {
        let _g = crate::test_support::publish_rules(framework::extension::RuleSet {
            max_region_units: if on {
                framework::city_limits::ENGINE_MAX_REGION_UNITS
            } else {
                framework::city_limits::ORIGINAL_MAX_REGION_UNITS
            },
            ..framework::extension::RuleSet::default()
        });
        let r = RegionImpl::new();
        r.parse_city_locations_from(8, 8, &bitmap(8, 8, &squares));
        let locs = r.locations.borrow().clone();
        locs
    };
    assert_eq!(scan(true), scan(false));
    assert_eq!(scan(false).len(), 3);
}

/// The bounding rect `GetBoundingRect` answers for a region whose city locations are `blocks` (x, y, width, height
/// in region units), each one placed as the config.bmp scan places it.
fn bounding_rect_of(blocks: &[(i32, i32, i32, i32)]) -> (i32, i32, i32, i32) {
    let r = RegionImpl::new();
    for &(x, y, width, height) in blocks {
        let l = CityLocation { x, y, width, height };
        r.locations.borrow_mut().push(Region_cLocation { x, y, size: l.size_class() });
        if !l.is_vanilla() {
            r.giant_locations.borrow_mut().push(l);
        }
    }
    let mut b = GridRect::default();
    r.get_bounding_rect(&mut b);
    (b.x1, b.y1, b.x2, b.y2)
}

/// Behaviour: a region whose only city is a giant block (10x6 units, or the whole 16x16 region) is bounded by the
/// block's far corner; beside cities of original sizes the giant block's far corner still counts. A region of
/// original sizes only keeps the original's rect, built from the cities' corners alone.
/// Why: the region screen's scroll limits, its terrain map and the edge reconcile read this rect. Built from the
/// giant block's corner alone, a region of one giant city collapsed to an empty rect: the view was pinned to unit
/// (0, 0) and a 16x16 city's image, anchored 16 units further down, could not be scrolled onto the screen.
#[test]
fn bounding_rect_reaches_the_far_corner_of_a_giant_location() {
    assert_eq!(bounding_rect_of(&[(0, 0, 10, 6)]), (0, 0, 9, 5));
    assert_eq!(bounding_rect_of(&[(0, 0, 16, 16)]), (0, 0, 15, 15));
    assert_eq!(bounding_rect_of(&[(0, 0, 10, 6), (12, 0, 4, 4), (0, 8, 1, 1)]), (0, 0, 12, 8));
    assert_eq!(bounding_rect_of(&[(2, 3, 10, 6), (0, 0, 1, 1)]), (0, 0, 11, 8));
    assert_eq!(bounding_rect_of(&[(0, 0, 4, 4), (12, 12, 4, 4)]), (0, 0, 12, 12));
    assert_eq!(bounding_rect_of(&[(0, 0, 4, 4)]), (0, 0, 0, 0));
}
