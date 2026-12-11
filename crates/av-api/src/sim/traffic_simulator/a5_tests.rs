//! The records that `GetTrafficEdgeDensity` and `GetTrafficStats` return.
use super::*;

#[test]
fn edge_density_alias_is_the_record() {
    let mut d = TrafficEdgeDensity::default();
    d.grid[2][3] = 9;
    d.total = 17;
    let r: Rc<TrafficSimulator_TrafficEdgeDensity> = Rc::new(d.clone());
    assert_eq!(r.total, 17);
    assert_eq!(r.grid[2][3], 9);
    assert_eq!(*r, d);
}

#[test]
fn traffic_stats_zeroed_and_indexed_rows() {
    let mut s = TrafficStats::zeroed();
    assert_eq!(s.network_rows, [TrafficStatsRow::default(); 13]);
    assert_eq!((s.bridge_tiles, s.potholes, s.transit_strike, s.freight_trip_length, s.value_23c), (0, 0, 0, 0, 0.0));
    assert_eq!(s.road_funding.0, 0.0);
    s.network_rows[1].mean_congestion = 0.5;
    s.bridge_row.congested_tiles = 77;
    s.tile_counts[12] = 0xfff0;
    s.bridge_tiles = 3;
    // Rows 0..12 are at 0x0 + 0x14 * i, and row 13 is at a separate fixed location.
    assert_eq!(s.network(1).mean_congestion, 0.5);
    assert_eq!(s.network(13).congested_tiles, 77);
    assert_eq!(s.tile_count(12), 0xfff0);
    assert_eq!(s.tile_count(13), 3);
    let r: Rc<TrafficSimulator_TrafficStats> = Rc::new(s);
    assert_eq!(r.network(13).congested_tiles, 77);
}
