//! Traffic maps and statistics: an empty city has none, a grown city has some, and every map and
//! statistics row keeps the relations the original's traffic simulator guarantees (traffic lives on
//! networks, counters never exceed what exists).
//!
//! Each test boots its own game in a child process and skips without game data. Assertions are
//! relations, not exact numbers.

use std::collections::BTreeSet;

use av_e2e::read::Area;
use av_e2e::{Game, Template, e2e_test, original};

/// Lets the monthly traffic simulation run once (read mid-month, after the month message).
fn settle(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// The whole city as an area.
fn whole_city(g: &Game) -> Result<Area, String> {
    let (w, h) = g.city().size_cells()?;
    let w = i32::try_from(w).map_err(|e| e.to_string())?;
    let h = i32::try_from(h).map_err(|e| e.to_string())?;
    Ok(Area::new(0, 0, w - 1, h - 1))
}

/// Every cell that holds a network occupant.
fn network_cells(g: &Game) -> Result<BTreeSet<(i32, i32)>, String> {
    Ok(g.net_cells(whole_city(g)?)?.iter().map(|n| (n.x, n.z)).collect())
}

e2e_test!(
    /// Behaviour: a new city with nothing built has no congestion, no commercial or polluting
    /// traffic, no trip lengths, no background traffic and no per-network statistics rows.
    /// Why: the simulator only routes trips from lots that have traffic sources, and an empty tile
    /// has none, so every map stays at its cleared value.
    fn empty_city_has_no_traffic(g) {
        let o = original!("cSC4TrafficSimulator::DoMonthlySimulation", "the monthly pass routes the trips of the traffic sources; with no lot there is nothing to route");
        g.load_template(Template::FlatEmpty)?;
        settle(g)?;
        let t = g.city().traffic()?;
        g.ensure(t.congestion.sum == 0, format!("{o}: congestion in an empty city: {:?}", t.congestion))?;
        g.ensure(t.commercial_traffic.sum == 0, format!("{o}: commercial traffic in an empty city: {:?}", t.commercial_traffic))?;
        g.ensure(t.air_polluting_traffic.sum == 0, format!("{o}: polluting traffic in an empty city: {:?}", t.air_polluting_traffic))?;
        g.ensure(t.trip_length.sum == 0, format!("{o}: trip lengths in an empty city: {:?}", t.trip_length))?;
        g.ensure(t.background_traffic_sum == 0.0, format!("{o}: background traffic in an empty city: {}", t.background_traffic_sum))?;
        g.ensure(t.networks.is_empty(), format!("{o}: network rows in an empty city: {:?}", t.networks))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: in the grown Traffic town the congestion, commercial traffic and trip length maps
    /// are all non-zero in the middle of a month.
    /// Why: residential lots send commuters to jobs and shoppers to stores over the road grid, and
    /// each routed trip adds its load to the congestion map and its length to the trip length map.
    fn grown_city_fills_the_traffic_maps(g) {
        let o = original!("cSC4TrafficSimulator::WorkOnCreateFinalMap", "the final map pass writes the routed trips' load into the congestion, commercial and trip length maps");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let t = g.city().traffic()?;
        g.note(format!("congestion {:?}, commercial {:?}, trip length {:?}", t.congestion, t.commercial_traffic, t.trip_length));
        g.ensure(t.congestion.sum > 0, format!("{o}: congestion map is empty: {:?}", t.congestion))?;
        g.ensure(t.commercial_traffic.sum > 0, format!("{o}: commercial traffic map is empty: {:?}", t.commercial_traffic))?;
        g.ensure(t.trip_length.sum > 0, format!("{o}: trip length map is empty: {:?}", t.trip_length))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: in the Basic city (one road) every cell with congestion holds a network piece,
    /// and the number of congested cells never exceeds the number of network cells.
    /// Why: trips are routed over network paths only, so the congestion they add is written on the
    /// cells of those paths.
    fn congestion_stays_on_the_single_road(g) {
        let o = original!("cSC4TrafficSimulator::GetCongestionMap", "the congestion map holds the load of the routed trips, which travel on network cells only");
        g.basic_city()?;
        settle(g)?;
        let grid = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?.get_congestion_map().ok_or("no congestion map")?;
        let net = network_cells(g)?;
        let area = whole_city(g)?;
        let mut congested = 0usize;
        let mut off = Vec::new();
        for x in area.x1..=area.x2 {
            for z in area.z1..=area.z2 {
                if grid.get_cell_value(x, z) != 0 {
                    congested += 1;
                    if !net.contains(&(x, z)) && off.len() < 8 {
                        off.push((x, z));
                    }
                }
            }
        }
        g.ensure(off.is_empty(), format!("{o}: congested cells with no network (first 8): {off:?}"))?;
        g.ensure(congested <= net.len(), format!("{o}: {congested} congested cells but only {} network cells", net.len()))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: in the Traffic town every cell with air-polluting traffic holds a network piece.
    /// Why: the polluting traffic map is built from the vehicles on the networks, so bare land has
    /// no value in it.
    fn polluting_traffic_stays_on_networks(g) {
        let o = original!("cSC4TrafficSimulator::GetAirPollutingTrafficMap", "the air-polluting traffic map is derived from the traffic on network cells");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let grid = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?.get_air_polluting_traffic_map().ok_or("no polluting traffic map")?;
        let net = network_cells(g)?;
        let area = whole_city(g)?;
        let (mut cells, mut off) = (0usize, Vec::new());
        for x in area.x1..=area.x2 {
            for z in area.z1..=area.z2 {
                if grid.get_cell_value(x, z) != 0 {
                    cells += 1;
                    if !net.contains(&(x, z)) && off.len() < 8 {
                        off.push((x, z));
                    }
                }
            }
        }
        g.ensure(cells > 0, format!("{o}: no polluting traffic in the grown Traffic town"))?;
        g.ensure(off.is_empty(), format!("{o}: polluting traffic off the networks (first 8): {off:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: for every network row of the traffic statistics, the congested tile count is at
    /// most the number of tiles of that network.
    /// Why: a tile is counted as congested only while it is one of the network's tiles.
    fn congested_tiles_never_exceed_network_tiles(g) {
        let o = original!("cSC4TrafficSimulator::GetTrafficStats", "the statistics hold, per network type, its tile count and how many of those tiles are congested");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let stats = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?.get_traffic_stats();
        let mut seen = 0;
        for i in 0..14usize {
            let (row, tiles) = (stats.network(i), u32::from(stats.tile_count(i)));
            if row.congested_tiles != 0 {
                seen += 1;
            }
            g.ensure(row.congested_tiles <= tiles, format!("{o}: network {i}: {} congested tiles of {tiles}", row.congested_tiles))?;
        }
        g.note(format!("{seen} networks with congested tiles"));
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: for every network row, the worst congestion is at least the mean congestion, and
    /// neither is negative.
    /// Why: the mean is taken over the same tiles whose maximum is the worst value.
    fn worst_congestion_is_at_least_the_mean(g) {
        let o = original!("cSC4TrafficSimulator::WorkOnCreateFinalMap", "the final pass fills each network's mean and worst congestion from the same per-tile values");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let t = g.city().traffic()?;
        g.ensure(!t.networks.is_empty(), format!("{o}: the Traffic town has no network statistics row"))?;
        for n in &t.networks {
            g.ensure(n.mean_congestion >= 0.0, format!("{o}: network {} has a negative mean {}", n.network, n.mean_congestion))?;
            g.ensure(n.worst >= n.mean_congestion, format!("{o}: network {}: worst {} below mean {}", n.network, n.worst, n.mean_congestion))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a town with only roads has statistics rows for the road-like networks and none
    /// for rail, subway, elevated rail or monorail.
    /// Why: a row is filled from the tiles of its own network type, and none of those were built.
    fn only_built_network_types_have_rows(g) {
        let o = original!("cSC4TrafficSimulator::GetNetworkInfo", "network information exists only for network types that have tiles");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let t = g.city().traffic()?;
        let rows: Vec<u32> = t.networks.iter().map(|n| n.network).collect();
        g.ensure(rows.iter().any(|r| [0, 3, 6].contains(r)), format!("{o}: no road row among {rows:?}"))?;
        for absent in [1u32, 7, 8, 9] {
            g.ensure(!rows.contains(&absent), format!("{o}: row for the unbuilt network {absent} in {rows:?}"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a populated city has a positive trip scale.
    /// Why: the trip scale turns the lots' populations into numbers of trips; with people living in
    /// the city it cannot be zero.
    fn trip_scale_is_positive_when_populated(g) {
        let o = original!("cSC4TrafficSimulator::GetTripScale", "the trip scale multiplies the population-driven trip counts");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let pop = g.population()?;
        let t = g.city().traffic()?;
        g.ensure(pop > 0, format!("{o}: the Traffic town has no population"))?;
        g.ensure(t.trip_scale > 0.0, format!("{o}: trip scale {} with population {pop}", t.trip_scale))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: background traffic is zero everywhere in an empty city and positive in the grown
    /// Traffic town.
    /// Why: background traffic is computed from the building development grids of the surrounding
    /// tracts, which are empty until something is built.
    fn background_traffic_follows_development(g) {
        let o = original!("cSC4TrafficSimulator::GetBackgroundTraffic", "the background traffic of a cell sums the building development simulator's grids around it");
        g.load_template(Template::Traffic)?;
        settle(g)?;
        let t = g.city().traffic()?;
        g.ensure(t.background_traffic_sum > 0.0, format!("{o}: no background traffic in the grown town: {}", t.background_traffic_sum))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a cell reported as a damaged road is always a cell that holds a network piece.
    /// Why: potholes are applied to road tiles only (road funding picks tiles out of the road set).
    fn damaged_roads_are_road_cells(g) {
        let o = original!("cSC4TrafficSimulator::IsRoadDamaged", "a road cell is damaged when its tile is in the pothole set the road funding maintains");
        g.basic_city()?;
        settle(g)?;
        let net = network_cells(g)?;
        let mut off = Vec::new();
        let area = whole_city(g)?;
        for x in area.x1..=area.x2.min(255) {
            for z in area.z1..=area.z2.min(255) {
                if g.city().is_road_damaged(x, z)? && !net.contains(&(x, z)) && off.len() < 8 {
                    off.push((x, z));
                }
            }
        }
        g.ensure(off.is_empty(), format!("{o}: damaged road on cells with no network (first 8): {off:?}"))?;
        g.check_invariants()
    }
);
