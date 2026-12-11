use super::*;

/// The three original size classes keep the cell counts of the original (`256 >> (2 - size)`), and the giant tile is 512.
#[test]
fn cells_per_side_of_each_size_class() {
    assert_eq!([0u8, 1, 2].map(city_cells_for_size), [64, 128, 256]);
    assert_eq!(city_cells_for_size(3), 512);
}

/// The giant tile uses the large city's default art; the others keep their own, and the index stays inside the six
/// default snapshot pairs even on the second terrain set (`size + 3`).
#[test]
fn giant_tile_borrows_the_large_default_snapshot() {
    assert_eq!([0u8, 1, 2, 3].map(default_snapshot_size), [0, 1, 2, 2]);
    assert!(default_snapshot_size(3) + 3 < DEFAULT_SNAP_INSTANCES.len());
}

/// The size shown for each class.
#[test]
fn size_labels() {
    assert_eq!(city_size_label(2), "Large (256\u{d7}256)");
    assert_eq!(city_size_label(3), "Giant (512\u{d7}512)");
}

/// The tile span of a city: the original's square of `1 << size` with the mod off or for a vanilla location, and the
/// true rectangle of a giant location with it on (12x12, 10x6, a whole region).
#[test]
fn city_extent_follows_the_giant_rectangle_only_when_the_mod_is_on() {
    let loc = |size: i32| Region_cLocation { x: 3, y: 4, size };
    assert_eq!(city_extent_units(&loc(2), true, || None), (4, 4));
    assert_eq!(city_extent_units(&loc(1), false, || Some((10, 6))), (2, 2), "mod off: vanilla square");
    for rect in [(12, 12), (10, 6), (6, 10), (64, 32)] {
        assert_eq!(city_extent_units(&loc(3), true, || Some(rect)), rect);
    }
    assert_eq!(city_extent_units(&loc(0), true, || None), (1, 1));
}

thread_local! {
    /// The giant locations the test provider reports: (x, y, width, height) in region units.
    static GIANT_RECTS: std::cell::RefCell<Vec<(i32, i32, i32, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn test_giant_extent(_: &dyn RegionInterface, x: i32, y: i32) -> Option<(i32, i32)> {
    GIANT_RECTS.with(|r| r.borrow().iter().find(|g| (g.0, g.1) == (x, y)).map(|g| (g.2, g.3)))
}

/// A new city founded on a giant location of `config.bmp` (a 10x6 rectangle, or a whole 16x16 region) takes the
/// location's true rectangle: sizing it from the size class alone made an 8x8-unit city that did not match its tile.
/// Every other location, and every location with the default rules, keeps the original's square.
#[test]
fn a_new_city_on_a_giant_location_takes_its_true_rectangle() {
    set_giant_extent_provider(test_giant_extent);
    GIANT_RECTS.with(|r| *r.borrow_mut() = vec![(3, 4, 10, 6), (0, 0, 16, 16)]);
    let region = ::av_networks::fakes::FakeRegionInterface::new("region");
    {
        let _rules = crate::test_support::publish_rules(framework::extension::RuleSet {
            max_region_units: framework::city_limits::ENGINE_MAX_REGION_UNITS,
            ..framework::extension::RuleSet::default()
        });
        assert_eq!(city_extent_at(&*region, 3, 4, 3), (10, 6));
        assert_eq!(city_extent_at(&*region, 0, 0, 3), (16, 16));
        assert_eq!(city_extent_at(&*region, 5, 5, 2), (4, 4));
    }
    let _rules = crate::test_support::publish_rules(framework::extension::RuleSet::default());
    assert_eq!(city_extent_at(&*region, 3, 4, 3), (8, 8));
    assert_eq!(city_extent_at(&*region, 5, 5, 1), (2, 2));
    GIANT_RECTS.with(|r| r.borrow_mut().clear());
}

/// Behaviour: a published `max_region_units` past the original's 4 keeps a giant location's true rectangle; the
/// default rule keeps the original's square.
/// Why: a mod raises the city size limit through the rule values, and with no
/// mod the region screen sizes every city as the original does.
#[test]
fn the_region_units_rule_keeps_the_true_rectangle() {
    use framework::city_limits::{ENGINE_MAX_REGION_UNITS, ORIGINAL_MAX_REGION_UNITS};
    set_giant_extent_provider(test_giant_extent);
    GIANT_RECTS.with(|r| *r.borrow_mut() = vec![(3, 4, 10, 6)]);
    let region = ::av_networks::fakes::FakeRegionInterface::new("region");
    for (units, want) in [
        (ORIGINAL_MAX_REGION_UNITS, (8, 8)),
        (ORIGINAL_MAX_REGION_UNITS + 1, (10, 6)),
        (ENGINE_MAX_REGION_UNITS, (10, 6)),
    ] {
        let _rules = crate::test_support::publish_rules(framework::extension::RuleSet {
            max_region_units: units,
            ..framework::extension::RuleSet::default()
        });
        assert_eq!(true_extents_on(), want != (8, 8), "rule {units}");
        assert_eq!(city_extent_at(&*region, 3, 4, 3), want, "rule {units}");
    }
    GIANT_RECTS.with(|r| r.borrow_mut().clear());
}

/// The skirt of the game's default city images: the ground's top is drawn this many pixels above the image's bottom
/// row, and the front sides of the ground block fill the rows below it.
const SKIRT: i32 = 23;

/// Whether point (`px`, `py`) lies inside the convex quadrilateral `q` (corners in drawing order).
fn inside_quad(q: &[(f32, f32); 4], px: f32, py: f32) -> bool {
    let side = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
    let s: Vec<f32> = (0..4).map(|k| side(q[k], q[(k + 1) % 4])).collect();
    s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
}

/// The distance from point `p` to the segment `a`-`b`.
fn distance_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// A buffer of `w` x `h` pixels of format {9, 32} filled by `f(x, y)`.
fn buffer_of(w: i32, h: i32, f: impl Fn(i32, i32) -> u32) -> Rc<dyn BufferInterface> {
    let b = new_graphic_buffer().expect("buffer");
    assert!(b.init(w.cast_unsigned(), h.cast_unsigned(), graphic::color_type::BufferColorType::new(9, 32)));
    assert!(b.lock(0x8001));
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x.cast_unsigned(), y.cast_unsigned(), f(x, y));
        }
    }
    b.unlock(0x8001);
    b
}

/// A default pair shaped like the game's for a city `side` region units across (128 x 87 for one unit): a flat
/// colour image, and a span source whose low byte covers the ground's top diamond and the skirt below it, byte 1
/// the selection outline and byte 2 the grid along the diamond's edges.
fn synthetic_default_pair(side: i32) -> [Option<Rc<dyn BufferInterface>>; 2] {
    let n = side.to_f32_lossy();
    let ground = 64.0 * n;
    let diamond = [
        (0.0, ground - PLACE_Y_PER_X * n),
        (PLACE_X_PER_X * n, ground),
        (128.0 * n, ground - PLACE_Y_PER_Y * n),
        (-PLACE_X_PER_Y * n, 0.0),
    ];
    let (w, h) = (128 * side, 64 * side + SKIRT);
    let mask = move |x: i32, y: i32| {
        let (px, py) = (x.to_f32_lossy() + 0.5, y.to_f32_lossy() + 0.5);
        if inside_quad(&diamond, px, py) {
            let edge = (0..4)
                .map(|k| distance_to_segment((px, py), diamond[k], diamond[(k + 1) % 4]))
                .fold(f32::MAX, f32::min);
            let line = if edge < 1.5 { 0xff } else { 0 };
            0xff00_00ff | line << 8 | line << 16
        } else if (1..=SKIRT).any(|k| inside_quad(&diamond, px, py - k.to_f32_lossy())) {
            0xff00_00ff
        } else {
            0
        }
    };
    [Some(buffer_of(w, h, |_, _| 0xff40_8020)), Some(buffer_of(w, h, mask))]
}

/// The defaults of the first terrain set shaped like the game's: one, two and four region units across.
fn synthetic_defaults() -> DefaultSnapshots {
    let mut d: DefaultSnapshots = Default::default();
    for (class, side) in [(0, 1), (1, 2), (2, 4)] {
        d[class] = synthetic_default_pair(side);
    }
    d
}

/// The region-view city of a giant city whose top-left region unit is (0, 0) and which spans `extent` units, with its
/// default images placed and recalculated as the region screen does.
fn giant_region_view_city(extent: (i32, i32)) -> crate::region_view::RegionViewCity {
    let (x, y) = region_city_anchor(0, 0, extent);
    let [image, span_source] = default_snapshot_pair(&synthetic_defaults(), 0, 3, extent);
    let mut img = CitySnapshotImages { x, y, image, span_source, ..Default::default() };
    recalculate_images_from_city_snapshots_with(&mut img, &new_graphic_buffer);
    let far = |a: i32, b: i32| u64::from(a.cast_unsigned()) | u64::from(b.cast_unsigned()) << 32;
    let mut city = new_region_view_city();
    (city.x, city.y, city.byte_18) = (x, y, 3);
    city.f0 = far(extent.0 - 1, extent.1 - 1);
    WinRegionScreen::store_images(&mut city, img);
    city
}

/// The screen position of region point (`ux`, `uy`) on flat ground, before the skirt lifts the ground's top.
fn region_point_on_screen(ux: f32, uy: f32) -> (f32, f32) {
    (ux * PLACE_X_PER_X + uy * PLACE_X_PER_Y, ux * PLACE_Y_PER_X + uy * PLACE_Y_PER_Y)
}

/// A giant city that spans a 10x6 rectangle or a whole 16x16 region shows one image over its whole isometric
/// rectangle: from the left corner to the right corner, and from the back corner's lifted ground down to the front
/// corner, as a one-unit city's image covers its own unit. Every region unit of the city answers a click, and points
/// just past its corners do not. Giving it the four-unit default image drew only the city's bottom-left corner.
#[test]
fn a_large_city_image_covers_its_whole_rectangle_and_answers_clicks_on_every_unit() {
    for extent in [(10, 6), (16, 16)] {
        let (w, h) = (extent.0.to_f32_lossy(), extent.1.to_f32_lossy());
        let city = giant_region_view_city(extent);
        let view = RegionView::new();
        let r = view.get_region_playfield_rect(&city);
        let left = region_point_on_screen(0.0, h).0;
        let right = region_point_on_screen(w, 0.0).0;
        let front = region_point_on_screen(w, h).1;
        let back = -SKIRT.to_f32_lossy();
        assert!((left.floor() - 1.0..=left.floor()).contains(&r.l.to_f32_lossy()), "{extent:?}: left {r:?}");
        assert!((right.ceil()..=right.ceil() + 3.0).contains(&r.r.to_f32_lossy()), "{extent:?}: right {r:?}");
        assert!((back - 3.0..=back).contains(&r.t.to_f32_lossy()), "{extent:?}: top {r:?}");
        assert_eq!(r.b.to_f32_lossy(), front.floor(), "{extent:?}: bottom {r:?}");
        view.cities.borrow_mut().push(Rc::new(city));
        let lifted = |(x, y): (f32, f32)| (cvttss2si(x), cvttss2si(y) - SKIRT);
        for j in 0..extent.1 {
            for i in 0..extent.0 {
                let (x, y) = lifted(region_point_on_screen(i.to_f32_lossy() + 0.5, j.to_f32_lossy() + 0.5));
                assert!(view.get_city_at_point(x, y).is_some(), "{extent:?}: unit ({i}, {j}) at ({x}, {y})");
            }
        }
        let outside = [
            (left.floor() as i32 - 4, lifted(region_point_on_screen(0.0, h)).1),
            (right.ceil() as i32 + 4, lifted(region_point_on_screen(w, 0.0)).1),
            (0, back as i32 - 4),
            (lifted(region_point_on_screen(w, h)).0, front.ceil() as i32 + 4),
        ];
        for (x, y) in outside {
            assert!(view.get_city_at_point(x, y).is_none(), "{extent:?}: ({x}, {y}) is past the city's corners");
        }
    }
}

/// Clamps a scroll position into the base limits, as the region screen does every frame.
fn clamp_scroll((x, y): (i32, i32), l: [i32; 4]) -> (i32, i32) {
    (x.clamp(l[0], l[2]), y.clamp(l[1], l[3]))
}

/// The base limits of a region made of one giant city (10x6, or a whole 16x16 region; bounding rectangle from its
/// top-left unit to its far corner unit, the default 150-pixel margins, a 1024x768 window) let the view centre on the
/// city and bring each of its four corners on screen: a scroll aimed at any of them stays on it once clamped.
#[test]
fn the_region_scroll_reaches_the_centre_and_every_corner_of_a_large_city() {
    let (sw, sh) = (1024, 768);
    for extent in [(10, 6), (16, 16)] {
        let (limits, _) = compute_base_limits_math([0, 0, extent.0 - 1, extent.1 - 1], [150, 150], sw, sh);
        let (w, h) = (extent.0.to_f32_lossy(), extent.1.to_f32_lossy());
        let lift = |(x, y): (f32, f32)| (cvttss2si(x), cvttss2si(y) - SKIRT);
        let points = [
            lift(region_point_on_screen(w * 0.5, h * 0.5)),
            lift(region_point_on_screen(0.0, 0.0)),
            lift(region_point_on_screen(w, 0.0)),
            lift(region_point_on_screen(0.0, h)),
            (cvttss2si(region_point_on_screen(w, h).0), cvttss2si(region_point_on_screen(w, h).1) - 1),
        ];
        for (px, py) in points {
            let (x, y) = clamp_scroll((px - sw / 2, py - sh / 2), limits);
            assert!(
                (x..x + sw).contains(&px) && (y..y + sh).contains(&py),
                "{extent:?}: ({px}, {py}) is off screen at scroll ({x}, {y}), limits {limits:?}"
            );
        }
    }
}

/// The layout of a giant city's default image keeps the convention of every city image: its bottom-left corner is
/// the city's anchor, and it is as wide and tall as the city's isometric rectangle plus one unit image's skirt. Each
/// unit sits exactly where a one-unit city on that unit would be drawn, and the units come back to front: the back
/// corner unit first, the front corner unit last, in the order their bottoms go down the screen.
#[test]
fn giant_layout_places_every_unit_like_a_one_unit_city() {
    let unit = (128, 64 + SKIRT);
    for (extent, size) in [((10, 6), (1131, 482)), ((16, 16), (2048, 1047))] {
        let layout = giant_snapshot_layout(extent, unit);
        assert_eq!(layout.size, size, "{extent:?}");
        assert_eq!(layout.units.len(), (extent.0 * extent.1).cast_unsigned() as usize);
        assert_eq!(layout.units.first().map(|u| u.unit), Some((0, 0)), "{extent:?}: back corner first");
        assert_eq!(layout.units.last().map(|u| u.unit), Some((extent.0 - 1, extent.1 - 1)), "{extent:?}");
        let (gx, gy) = region_city_anchor(0, 0, extent);
        let mut last_bottom = f32::MIN;
        for u in &layout.units {
            let (ax, ay) = region_city_anchor(u.unit.0, u.unit.1, (1, 1));
            let left = u.at.0.to_f32_lossy() + u.shift.0;
            let bottom = (u.at.1 + unit.1).to_f32_lossy() + u.shift.1 - size.1.to_f32_lossy();
            assert!((left - (ax - gx)).abs() < 1e-3, "{extent:?}: unit {:?} at x {left}", u.unit);
            assert!((bottom - (ay - gy)).abs() < 1e-3, "{extent:?}: unit {:?} bottom at {bottom}", u.unit);
            assert!((0.0..1.0).contains(&u.shift.0) && (0.0..1.0).contains(&u.shift.1));
            assert!(u.at.0 >= 0 && u.at.1 >= 0 && u.at.0 + unit.0 <= size.0 && u.at.1 + unit.1 <= size.1);
            assert!(bottom >= last_bottom, "{extent:?}: unit {:?} is drawn before a unit in front of it", u.unit);
            last_bottom = bottom;
        }
    }
}

/// Composed over a 3x2 city, the one-unit defaults close into one ground: the seam between two units is fully
/// covered and carries neither outline nor grid, while the city's outer edges keep both.
#[test]
fn composed_giant_default_is_one_ground_outlined_only_on_its_outer_edges() {
    let [Some(image), Some(mask)] = synthetic_default_pair(1) else { panic!("synthetic pair") };
    let (unit, image) = buffer_pixels(&*image).expect("image pixels");
    let (_, mask) = buffer_pixels(&*mask).expect("mask pixels");
    let extent = (3, 2);
    let ((w, h), _, composed) = compose_giant_default_snapshot(&image, &mask, unit, extent);
    let (ax, _) = region_point_on_screen(0.0, 2.0);
    let (_, ay) = region_point_on_screen(3.0, 2.0);
    // The composed pixels within two rows of the lifted ground point (`ux`, `uy`).
    let around = |ux: f32, uy: f32| {
        let (sx, sy) = region_point_on_screen(ux, uy);
        let x = cvttss2si((sx - ax).floor());
        let y = h - SKIRT + cvttss2si((sy - ay).floor());
        (y - 2..=y + 2).map(move |y| (x, y)).filter(|&(x, y)| x >= 0 && x < w && y >= 0 && y < h)
    };
    let at = |(x, y): (i32, i32)| composed[(y * w + x).cast_unsigned() as usize];
    for (ux, uy) in [(1.0, 0.5), (2.0, 1.5), (1.5, 1.0), (0.5, 1.0)] {
        for p in around(ux, uy) {
            assert!(at(p) & 0xff >= 250, "inner seam at ({ux}, {uy}) not covered: {:08x} at {p:?}", at(p));
            assert_eq!(at(p) & 0x00ff_ff00, 0, "inner seam at ({ux}, {uy}) is outlined at {p:?}");
        }
    }
    for (ux, uy) in [(0.0, 0.5), (3.0, 1.5), (1.5, 0.0), (2.5, 2.0)] {
        let lines = around(ux, uy).map(|p| (at(p) >> 16) & 0xff).max().unwrap_or(0);
        assert!(lines > 0, "outer edge at ({ux}, {uy}) has no grid");
    }
}
