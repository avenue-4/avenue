use super::*;

/// Checks the bounding-box arithmetic on sample inputs: a lot at altitude 30.25 gives [30.25, 30.35]; flat terrain gives max = min + 0.1; the cells give (min << 4) + 0.1 and (max << 4) + 16 - 0.1.
#[test]
fn lot_texture_bounds_follow_the_original() {
    let specs = [(3u16, 7u16), (4, 9)];
    let (lo, hi) = lot_texture_bounds(&specs, 30.25, |_, _| unreachable!());
    assert_eq!(lo, [48.0 + 0.1f32, 30.25, 112.0 + 0.1f32]);
    assert_eq!(hi, [80.0 + -0.1f32, 0.1f32 + 30.25, 160.0 + -0.1f32]);
    let mut calls = Vec::new();
    let (lo, hi) = lot_texture_bounds(&specs[..1], -1.0, |x, z| {
        calls.push((x, z));
        12.5
    });
    assert_eq!(calls, [(3, 7), (3, 8), (4, 7), (4, 8)]);
    assert_eq!((lo[1], hi[1]), (12.5, 12.5 + 0.1f32));
    assert!(!lot_texture_bounds_changed((lo, hi), (lo, hi)));
    assert!(lot_texture_bounds_changed((lo, hi), ([lo[0], lo[1] + 0.001, lo[2]], hi)));
}

/// Behaviour: cells past 255 (a 512x512 city) get bounds and vertex lookups at their real position, not at the cell
/// folded to its low byte.
#[test]
fn lot_texture_bounds_handles_cells_above_255() {
    let cells = [(400u16, 350u16)];
    let mut calls = Vec::new();
    let (lo, hi) = lot_texture_bounds(&cells, -1.0, |x, z| {
        calls.push((x, z));
        5.0
    });
    assert_eq!(calls, [(400, 350), (400, 351), (401, 350), (401, 351)]);
    assert_eq!(lo[0], 6400.0 + 0.1f32);
    assert_eq!(lo[2], 5600.0 + 0.1f32);
    assert_eq!(hi[0], 6416.0 + -0.1f32);
    assert_eq!(hi[2], 5616.0 + -0.1f32);
}

/// Behaviour: the lot base texture generator is seeded with the local time as seconds counted from Julian day 0
/// (no reference date subtracted), xor its salt: at 2001-09-08 22:46:40 local time that is
/// (2452161 * 86400 + 82000) mod 2^32 xor 0x8c09c2d5 = 0xd8377305.
/// Why: the original builds `LotBaseTextureOccupant::mRandom` in its file's static initializer, which runs before
/// `Time.cpp`'s initializer sets `Time::mRefDate` (the 10th versus the 125th entry of the binary's init list), so
/// the reference Julian day it subtracts is still 0. The seed decides the random texture frames a city load draws
/// before the first takeover reseed, which the original's own load -> save of the big city writes.
#[test]
fn static_seed_counts_from_julian_day_zero() {
    let now = LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };
    assert_eq!(static_random_seed(now, LOT_BASE_TEXTURE_RANDOM_SALT), 0xd837_7305);
}

/// One spec at cell (3, 7) with texture id `texture_id` and flag byte `alpha`, asked about that cell.
fn covered(texture_id: i32, alpha: u8) -> (bool, bool) {
    let occ = LotBaseTextureOccupant::new();
    let mut flags = [0; 4];
    flags[3] = alpha;
    occ.set_specs_raw(&[Spec { texture_id, flag_44: 3, flag_45: 7, field_48: flags, ..Default::default() }]);
    let mut out = true;
    let found = occ.is_cell_covered(3, 7, Some(&mut out));
    (found, out)
}

/// Behaviour: with the legacy B0581 switch off, the published rule `opaque_overlay_marks_covered = false` covers the
/// cells exactly as the legacy fix does (an opaque texture found and not covered, texture id 0 still a hole), and the
/// default rule (`true`) covers them as the original does.
/// Why: port-only (E1 rule `OpaqueOverlayMarksCovered`): a mod picks the coverage policy through the rule values,
/// and with no mod the coverage is the original's.
#[test]
fn the_coverage_rule_keeps_the_terrain_under_an_opaque_overlay() {
    use framework::extension::RuleSet;
    for marks in [true, false] {
        let _rules =
            crate::test_support::publish_rules(RuleSet { opaque_overlay_marks_covered: marks, ..RuleSet::default() });
        assert_eq!(covered(0x5a00_1000, 0xff), (true, marks), "an opaque texture, rule {marks}");
        assert_eq!(covered(0, 0xff), (true, true), "texture id 0, opaque, rule {marks}");
        assert_eq!(covered(0, 0), (true, !marks), "texture id 0, clear, rule {marks}");
        assert_eq!(covered(0x5a00_1000, 0x80), (true, false), "a translucent texture, rule {marks}");
    }
}
