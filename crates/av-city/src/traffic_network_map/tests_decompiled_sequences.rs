//! R-O1-09b: no reference binary is available to compare against, so the sequences and values checked here are those the logic is specified to produce.
use super::*;

/// Computes the floor of `v` for |v| < 2^22 with a round-to-nearest bit trick: `bits(v + -0.5f + 12582912.0f) - 0x4b400000`. Adds 1 when `v` equals that result, but only for ordered (non-NaN) values.
#[test]
fn road_altitude_cell_rounding_is_floor() {
    for v in [0.0f32, 0.25, 0.5, 0.75, 1.0, 1.5, 2.5, 3.0, 63.999, 64.0, -0.25, -0.5, -1.0, -1.5, 1023.5, 4095.9] {
        assert_eq!(magic_floor(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}

/// Only type 2 intersections accumulate time here. Above 0.75 nothing changes and the intersection is not marked dirty, so its properties are not updated.
#[test]
fn tick_single_intersection_counts_signals_only() {
    let map = TrafficNetworkMap::new();
    let mut ia = IntersectionArray::default();
    ia.info[0] =
        IntersectionInfo { edge_type: 2, green: 1, yellow: 0, green_time: 3.0, red_time: 4.0, time_remaining: 2.0 };
    ia.info[1] =
        IntersectionInfo { edge_type: 3, green: 1, yellow: 0, green_time: 3.0, red_time: 4.0, time_remaining: 2.0 };
    map.tick_single_intersection(None, &mut ia, 0.5);
    assert_eq!(ia.info[0].time_remaining, 1.5);
    assert_eq!(ia.info[1].time_remaining, 2.0);
    assert_eq!((ia.info[0].yellow, ia.dirty), (0, 0));
}
