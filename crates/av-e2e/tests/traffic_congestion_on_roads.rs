//! Traffic: after a simulated month the traffic simulator's congestion map is non-zero, and only
//! on cells that carry a network (roads, rails...), never on bare land.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional
//! (non-zero, subset): the original's behaviour, not the port's numbers.

use std::collections::BTreeSet;

use av_e2e::read::Area;
use av_e2e::{Template, e2e_test, original};

e2e_test!(
    /// One month on the Traffic town: the congestion summary is non-zero and every cell with a
    /// non-zero congestion value holds a network occupant. Traffic is routed over network cells
    /// only, so the map it fills has no value on bare land.
    fn congestion_is_non_zero_and_only_on_network_cells(g) {
        let map = original!("cSC4TrafficSimulator::GetCongestionMap", "the congestion map is the grid the traffic simulator fills with the load of the routed trips");
        let monthly = original!("cSC4TrafficSimulator::DoMonthlySimulation", "the monthly pass routes the trips over the networks and refreshes the congestion map");
        g.load_template(Template::Traffic)?;
        g.run_months(1)?;
        let cong = g.city().congestion()?;
        g.ensure(cong.nonzero > 0 && cong.sum > 0, format!("{monthly}: no congestion after a month: {cong:?}"))?;

        let (w, h) = g.city().size_cells()?;
        let grid = g
            .city()
            .get("traffic simulator", |c| c.get_traffic_simulator())?
            .get_congestion_map()
            .ok_or("no congestion map")?;
        let net: BTreeSet<(i32, i32)> = g
            .net_cells(Area::new(0, 0, w as i32 - 1, h as i32 - 1))?
            .iter()
            .map(|n| (n.x, n.z))
            .collect();
        g.ensure(!net.is_empty(), "the Traffic town has no network cell")?;
        let mut congested = 0u32;
        let mut bare = Vec::new();
        for x in 0..w as i32 {
            for z in 0..h as i32 {
                if grid.get_cell_value(x, z) != 0 {
                    congested += 1;
                    if !net.contains(&(x, z)) && bare.len() < 8 {
                        bare.push((x, z));
                    }
                }
            }
        }
        g.ensure(congested > 0, format!("{map}: no cell has congestion"))?;
        g.ensure(bare.is_empty(), format!("{map}: congested cells without a network (first 8): {bare:?}"))?;
        g.check_invariants()
    }
);
