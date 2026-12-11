//! Tests the pure lookup rules of the building development simulator: which zones a building or growth stage fits, the developer type and wealth tables, and the conversion of a world rectangle to city cells.
use super::*;

type Sim = BuildingDevelopmentSimulator;

fn dev(purpose: u32, wealth: u32) -> u32 {
    Sim::get_developer_type_static(BuildingOccupant_PurposeType(purpose), BuildingOccupant_WealthType(wealth)).0
}

/// Behaviour: zones 3 and 6 to 9 accept any growth stage. Why: the original tests a bit mask of those zones first and answers yes without looking at the stage.
#[test]
fn growth_stage_any_stage_in_open_zones() {
    let s = Sim::new();
    for zone in [3u32, 6, 7, 8, 9] {
        for stage in [-5, 0, 3, 4, 7, 100] {
            assert!(s.growth_stage_fits_in_zone(stage, zone), "zone {zone} stage {stage}");
        }
    }
}

/// Behaviour: low-density zones 1 and 4 accept stages below 4 only. Why: the original compares the stage with 4 as a signed number.
#[test]
fn growth_stage_low_density_zones_limit_stage_to_below_four() {
    let s = Sim::new();
    for zone in [1u32, 4] {
        assert!(s.growth_stage_fits_in_zone(3, zone));
        assert!(!s.growth_stage_fits_in_zone(4, zone));
        assert!(!s.growth_stage_fits_in_zone(9, zone));
    }
}

/// Behaviour: zones 2 and 5 accept stages below 7 only. Why: the original compares the stage with 7 as a signed number.
#[test]
fn growth_stage_medium_zones_limit_stage_to_below_seven() {
    let s = Sim::new();
    for zone in [2u32, 5] {
        assert!(s.growth_stage_fits_in_zone(6, zone));
        assert!(!s.growth_stage_fits_in_zone(7, zone));
    }
}

/// Behaviour: a negative stage counts as small. Why: the original compare is signed, so -1 is below 4 and below 7.
#[test]
fn growth_stage_negative_stage_is_below_limits() {
    let s = Sim::new();
    assert!(s.growth_stage_fits_in_zone(-1, 1));
    assert!(s.growth_stage_fits_in_zone(i32::MIN, 2));
}

/// Behaviour: zone 0 and zones above 9 accept no stage. Why: the original returns false when the zone is above 9 or in none of the masks.
#[test]
fn growth_stage_unknown_zones_accept_nothing() {
    let s = Sim::new();
    assert!(!s.growth_stage_fits_in_zone(0, 0));
    assert!(!s.growth_stage_fits_in_zone(0, 10));
    assert!(!s.growth_stage_fits_in_zone(0, u32::MAX));
}

/// Behaviour: a building fits the zone it is made for. Why: the original answers yes first when both numbers are equal, for any value.
#[test]
fn building_zone_equal_always_fits() {
    for z in [0u32, 1, 4, 7, 10, 13, 99] {
        assert!(Sim::building_fits_in_zone_static(z, z));
    }
}

/// Behaviour: zones 11, 12 and 15 take buildings of zone 0 only. Why: the original compares the building zone with 0 for those three zones.
#[test]
fn building_zone_special_zones_take_zone_zero() {
    for zone in [11u32, 12, 15] {
        assert!(Sim::building_fits_in_zone_static(0, zone));
        assert!(!Sim::building_fits_in_zone_static(1, zone));
    }
    assert!(!Sim::building_fits_in_zone_static(0, 13));
}

/// Behaviour: a medium-density zone takes the low-density building of the same wealth. Why: the original maps zone 2 to building zone 1, zone 5 to 4 and zone 9 to 8.
#[test]
fn building_zone_medium_zones_take_the_low_density_building() {
    assert!(Sim::building_fits_in_zone_static(1, 2));
    assert!(Sim::building_fits_in_zone_static(4, 5));
    assert!(Sim::building_fits_in_zone_static(8, 9));
    assert!(!Sim::building_fits_in_zone_static(2, 1));
    assert!(!Sim::building_fits_in_zone_static(5, 4));
}

/// Behaviour: the high-density residential zone 3 takes building zones 1 and 2 only. Why: the original tests that the building zone minus one is below 2.
#[test]
fn building_zone_three_takes_one_and_two() {
    assert!(Sim::building_fits_in_zone_static(1, 3));
    assert!(Sim::building_fits_in_zone_static(2, 3));
    assert!(!Sim::building_fits_in_zone_static(0, 3));
    assert!(!Sim::building_fits_in_zone_static(4, 3));
}

/// Behaviour: zone 6 takes building zones 4 and 5. Why: the original ORs the building zone with 1 and compares with 5.
#[test]
fn building_zone_six_takes_four_and_five() {
    assert!(Sim::building_fits_in_zone_static(4, 6));
    assert!(Sim::building_fits_in_zone_static(5, 6));
    assert!(!Sim::building_fits_in_zone_static(3, 6));
    assert!(!Sim::building_fits_in_zone_static(6, 5));
}

/// Behaviour: the instance form gives the same answer as the static form. Why: the original instance function ignores the simulator.
#[test]
fn building_zone_instance_form_matches_static() {
    let s = Sim::new();
    for b in 0..16u32 {
        for z in 0..16u32 {
            assert_eq!(s.building_fits_in_zone(b, z), Sim::building_fits_in_zone_static(b, z));
        }
    }
}

/// Behaviour: residential purpose 1 gives 0x1010, 0x1020, 0x1030 for wealth 1 to 3. Why: the original returns 4112 plus 16 times (wealth - 1).
#[test]
fn developer_type_residential_by_wealth() {
    assert_eq!(dev(1, 1), 0x1010);
    assert_eq!(dev(1, 2), 0x1020);
    assert_eq!(dev(1, 3), 0x1030);
}

/// Behaviour: commercial services purpose 2 gives 0x3110, 0x3120, 0x3130. Why: the original returns 12560 plus 16 times (wealth - 1).
#[test]
fn developer_type_commercial_by_wealth() {
    assert_eq!(dev(2, 1), 0x3110);
    assert_eq!(dev(2, 2), 0x3120);
    assert_eq!(dev(2, 3), 0x3130);
}

/// Behaviour: wealth 0 and wealth 4 or more give no developer type for purposes 1 and 2. Why: the original accepts only wealth minus one below 3.
#[test]
fn developer_type_out_of_range_wealth_is_zero() {
    for p in [1u32, 2] {
        assert_eq!(dev(p, 0), 0);
        assert_eq!(dev(p, 4), 0);
        assert_eq!(dev(p, u32::MAX), 0);
    }
}

/// Behaviour: commercial offices (purpose 3) exist for wealth 2 and 3 only. Why: the original returns 13088 for wealth 2, 13104 for wealth 3, and 0 otherwise.
#[test]
fn developer_type_offices_wealth_two_and_three() {
    assert_eq!(dev(3, 1), 0);
    assert_eq!(dev(3, 2), 0x3320);
    assert_eq!(dev(3, 3), 0x3330);
}

/// Behaviour: industrial purposes 5 to 8 ignore wealth. Why: the original returns 16640, 16896, 17152 and 17408 for them.
#[test]
fn developer_type_industrial_ignores_wealth() {
    for w in 0..5u32 {
        assert_eq!(dev(5, w), 0x4100);
        assert_eq!(dev(6, w), 0x4200);
        assert_eq!(dev(7, w), 0x4300);
        assert_eq!(dev(8, w), 0x4400);
    }
}

/// Behaviour: purposes 0, 4 and 9 and above have no developer. Why: the original falls to the default and returns 0.
#[test]
fn developer_type_unknown_purpose_is_zero() {
    for p in [0u32, 4, 9, 10, 1000] {
        assert_eq!(dev(p, 2), 0);
    }
}

/// Behaviour: wealth of each developer type. Why: the original switch gives low wealth to the 0x..10 types and 0x4100, middle to 0x..20, 0x3320, 0x4200 and 0x4300, high to 0x..30 and 0x4400.
#[test]
fn wealth_of_each_developer_type() {
    let w = |t: u32| Sim::get_wealth_static(BuildingDevelopmentSimulator_DeveloperType(t)).0;
    assert_eq!([w(0x1010), w(0x3110), w(0x4100)], [1, 1, 1]);
    assert_eq!([w(0x1020), w(0x3120), w(0x3320), w(0x4200), w(0x4300)], [2, 2, 2, 2, 2]);
    assert_eq!([w(0x1030), w(0x3130), w(0x3330), w(0x4400)], [3, 3, 3, 3]);
}

/// Behaviour: an unknown developer type has wealth 0. Why: the original switch falls to the default and returns 0.
#[test]
fn wealth_of_unknown_developer_type_is_zero() {
    for t in [0u32, 0x1000, 0x1040, 0x3100, 0x4000, 0x4500, u32::MAX] {
        assert_eq!(Sim::get_wealth_static(BuildingDevelopmentSimulator_DeveloperType(t)).0, 0);
    }
}

/// Behaviour: wealth and developer type are inverse for every wealth-bearing purpose. Why: both original tables list the same developer types per wealth.
#[test]
fn wealth_inverts_developer_type() {
    for (p, w) in [(1u32, 1u32), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3), (3, 2), (3, 3), (5, 1), (6, 2), (7, 2), (8, 3)]
    {
        let t = Sim::get_developer_type_static(BuildingOccupant_PurposeType(p), BuildingOccupant_WealthType(w));
        assert_eq!(Sim::get_wealth_static(t).0, w, "purpose {p} wealth {w}");
    }
}

fn area(s: &Sim, r: GridRect<f32>) -> GridRect<i32> {
    let mut out = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
    s.get_standard_city_cell_area(&r, &mut out);
    out
}

fn sim_with_cells(x: i32, z: i32) -> Rc<Sim> {
    let s = Sim::new();
    s.set_cell_count_x(x);
    s.set_cell_count_z(z);
    s
}

/// Behaviour: each world coordinate is divided by 16 and truncated. Why: the original multiplies by 0.0625 and converts with truncation (a cell is 16 metres).
#[test]
fn cell_area_divides_by_sixteen() {
    let s = sim_with_cells(64, 64);
    let a = area(&s, GridRect { x1: 16.0, y1: 31.9, x2: 80.0, y2: 100.0 });
    assert_eq!((a.x1, a.y1, a.x2, a.y2), (1, 1, 5, 6));
}

/// Behaviour: negative minimums clamp to 0. Why: the original sets a coordinate below 0 to 0.
#[test]
fn cell_area_negative_minimum_clamps_to_zero() {
    let s = sim_with_cells(64, 64);
    let a = area(&s, GridRect { x1: -100.0, y1: -1.0, x2: 32.0, y2: 32.0 });
    assert_eq!((a.x1, a.y1), (0, 0));
}

/// Behaviour: maximums clamp to the last cell. Why: the original replaces a maximum at or past the cell count by count - 1.
#[test]
fn cell_area_maximum_clamps_to_last_cell() {
    let s = sim_with_cells(116, 120);
    let a = area(&s, GridRect { x1: 0.0, y1: 0.0, x2: 5000.0, y2: 5000.0 });
    assert_eq!((a.x2, a.y2), (115, 119));
}

/// Behaviour: a maximum exactly at the cell count is clamped, one below is kept. Why: the original test is "count <= value".
#[test]
fn cell_area_clamp_boundary() {
    let s = sim_with_cells(116, 120);
    let a = area(&s, GridRect { x1: 0.0, y1: 0.0, x2: 116.0 * 16.0, y2: 119.0 * 16.0 });
    assert_eq!((a.x2, a.y2), (115, 119));
    let b = area(&s, GridRect { x1: 0.0, y1: 0.0, x2: 115.0 * 16.0, y2: 118.0 * 16.0 });
    assert_eq!((b.x2, b.y2), (115, 118));
}

/// Behaviour: a point inside one cell gives a one-cell rectangle. Why: the original converts both corners the same way.
#[test]
fn cell_area_point_gives_single_cell() {
    let s = sim_with_cells(64, 64);
    let a = area(&s, GridRect { x1: 40.0, y1: 40.0, x2: 40.0, y2: 40.0 });
    assert_eq!((a.x1, a.y1, a.x2, a.y2), (2, 2, 2, 2));
}
