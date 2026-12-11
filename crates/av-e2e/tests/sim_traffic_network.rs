//! Traffic and the road network: lots without a road do not develop, lots on one road are
//! connected, a cut or a missing link separates them, a joining road connects them, and with no
//! road left there is no traffic.
//!
//! Each test boots its own game in a child process and skips without game data. Assertions are
//! relations the original keeps, not exact numbers.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::LotState;
use av_e2e::templates::lots;
use av_e2e::{Game, Menu, Net, e2e_test, original};

/// The tool class the bulldozer button makes current.
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// Lets the monthly traffic simulation run once (read mid-month, after the month message).
fn settle(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// Whether the lot whose min corner is (ax, az) and the lot at (bx, bz) are connected by roads
/// according to the traffic simulator.
fn connected(g: &Game, a: (i32, i32), b: (i32, i32)) -> Result<bool, String> {
    let lm = g.city().get("lot manager", |c| c.get_lot_manager())?;
    let t = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?;
    let la = lm.get_lot(a.0, a.1, false).ok_or(format!("no lot at {a:?}"))?;
    let lb = lm.get_lot(b.0, b.1, false).ok_or(format!("no lot at {b:?}"))?;
    Ok(t.are_lots_connected(Some(&la), Some(&lb)))
}

/// The subnetwork ids the traffic simulator lists for the lot at `at`.
fn subnetworks(g: &Game, at: (i32, i32)) -> Result<Vec<u32>, String> {
    let lm = g.city().get("lot manager", |c| c.get_lot_manager())?;
    let t = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?;
    let l = lm.get_lot(at.0, at.1, false).ok_or(format!("no lot at {at:?}"))?;
    let mut ids = Vec::new();
    t.get_subnetworks_for_lot(Some(&l), &mut ids);
    Ok(ids)
}

/// A cell (x, z).
type CellXz = (i32, i32);

/// Two developed residential lots of the Basic city, far apart along its road: (top, bottom,
/// the road row between them).
fn two_homes(g: &Game) -> Result<(CellXz, CellXz, i32), String> {
    let mut homes: Vec<_> = g
        .city()
        .lots_in(Area::new(12, 6, 15, 40))?
        .into_iter()
        .filter(|l| l.zone == Zone::ResLow && l.state == LotState::OCCUPIED)
        .collect();
    homes.sort_by_key(|l| l.z);
    let (top, bottom) = match (homes.first(), homes.last()) {
        (Some(t), Some(b)) => (t.clone(), b.clone()),
        _ => return Err("the Basic city has no developed residential lot".to_string()),
    };
    if bottom.z - (top.z + top.d) < 4 {
        return Err(format!("the Basic city's homes are too close to cut between: {} and {}", top.z, bottom.z));
    }
    Ok(((top.x, top.z), (bottom.x, bottom.z), (top.z + top.d + bottom.z) / 2))
}

e2e_test!(
    /// Behaviour: two homes on the Basic city's single road are connected by road.
    /// Why: both touch the same road network, so they belong to one subnetwork and the traffic
    /// simulator can route a trip between them.
    fn lots_on_one_road_are_connected(g) {
        let o = original!("cSC4TrafficSimulator::AreLotsConnected", "two lots are connected when their road subnetworks overlap");
        g.basic_city()?;
        settle(g)?;
        let (top, bottom, _) = two_homes(g)?;
        let c = connected(g, top, bottom)?;
        g.ensure(c, format!("{o}: the homes at {top:?} and {bottom:?} are not connected by the road"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: bulldozing one road cell between two homes of the Basic city makes them
    /// unconnected after the simulator rebuilds its subnetworks.
    /// Why: the road is the only link; with a gap the two halves are different subnetworks, so no
    /// trip can be routed from one home to the other.
    fn cutting_the_only_road_disconnects_the_homes(g) {
        let o = original!("cSC4TrafficSimulator::UpdateSubnetworks", "a change to the road connections rebuilds the subnetwork ids, so a cut road splits one subnetwork into two");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g)?;
        let (top, bottom, cut) = two_homes(g)?;
        g.ensure(connected(g, top, bottom)?, format!("{o}: the homes {top:?} and {bottom:?} start unconnected"))?;
        g.show_cells(6, cut - 4, 18, cut + 4)?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(11, cut), (11, cut)])?;
        g.cancel()?;
        g.ensure(g.net_cells_of(Net::Road, Area::new(11, cut, 11, cut))?.is_empty(), format!("the road at (11, {cut}) is still there"))?;
        settle(g)?;
        let c = connected(g, top, bottom)?;
        g.ensure(!c, format!("{o}: the homes {top:?} and {bottom:?} are still connected after a cut at z={cut}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a plant with a road in front of it lists a subnetwork, a plant away from every
    /// road shares none with it, and the two are not connected.
    /// Why: subnetwork ids come from the road tiles a lot touches; a lot with no road touches none.
    fn a_lot_off_the_road_has_no_shared_subnetwork(g) {
        let o = original!("cSC4TrafficSimulator::GetSubnetworksForLot", "the subnetworks of a lot are those of the road tiles around it");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.setup().place_lot(lots::COAL_POWER, 8, 4, 0)?;
        g.setup().place_network(Net::Road, 6, 6, 14, 6)?;
        g.setup().place_lot(lots::COAL_POWER, 40, 40, 0)?;
        settle(g)?;
        let on = subnetworks(g, (8, 4))?;
        let off = subnetworks(g, (40, 40))?;
        g.ensure(!on.is_empty(), format!("{o}: the plant on the road lists no subnetwork"))?;
        g.ensure(off.iter().all(|s| !on.contains(s)), format!("{o}: the roadless plant shares subnetworks: on {on:?}, off {off:?}"))?;
        let c = connected(g, (8, 4), (40, 40))?;
        g.ensure(!c, format!("{o}: a plant on a road is connected to one with none"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: two plants on two separate roads are unconnected, and after the player draws a
    /// road across the gap they are connected.
    /// Why: the new road joins the two subnetworks into one when the simulator updates its
    /// connections, which is what makes trips between the two sides possible.
    fn a_road_across_the_gap_connects_two_lots(g) {
        let o = original!("cSC4TrafficSimulator::DoConnectionsChanged", "a new road piece that links two road networks merges their subnetworks");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.setup().place_lot(lots::COAL_POWER, 8, 4, 0)?;
        g.setup().place_network(Net::Road, 6, 6, 14, 6)?;
        g.setup().place_lot(lots::COAL_POWER, 30, 4, 0)?;
        g.setup().place_network(Net::Road, 28, 6, 36, 6)?;
        settle(g)?;
        let before = connected(g, (8, 4), (30, 4))?;
        g.ensure(!before, format!("{o}: the plants are connected before the gap is closed"))?;
        g.show_cells(10, 2, 32, 10)?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(14, 6), (28, 6)])?;
        g.cancel()?;
        settle(g)?;
        let after = connected(g, (8, 4), (30, 4))?;
        g.ensure(after, format!("{o}: the plants are still unconnected after the road across the gap"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: bulldozing the Basic city's main road lowers the congestion map within two months.
    /// Why: the maps are rebuilt from the routed trips, and the trips that used the road can no
    /// longer be routed over it.
    fn removing_the_main_road_lowers_congestion(g) {
        let o = original!("cSC4TrafficSimulator::WorkOnCreateMaps", "the maps are rebuilt from the routed trips; with no road no trip is routed");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g)?;
        let before = g.city().congestion()?;
        g.ensure(before.sum > 0, format!("{o}: no congestion in the Basic city to start with: {before:?}"))?;
        g.show_cells(6, 4, 20, 42)?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(11, 6), (11, 40)])?;
        g.cancel()?;
        let left = g.net_cells_of(Net::Road, Area::new(11, 6, 11, 40))?.len();
        g.ensure(left == 0, format!("{left} road pieces are left after the bulldozer drag"))?;
        g.run_months(2)?;
        g.run_days(14)?;
        let after = g.city().congestion()?;
        // The Basic city keeps its zoning streets, so only the main road's share goes.
        g.ensure(after.sum < before.sum, format!("{o}: congestion without the main road: {before:?} -> {after:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the network statistics count more road tiles after the player lays a road in an
    /// empty city, and zero before.
    /// Why: the simulator registers network information for each new road tile, which the
    /// statistics rows then count.
    fn laying_a_road_adds_network_tiles(g) {
        let o = original!("cSC4TrafficSimulator::AddNetworkInfo", "each new road tile gets its network information, which the statistics count");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let total = |g: &Game| -> Result<u32, String> {
            let s = g.city().get("traffic simulator", |c| c.get_traffic_simulator())?.get_traffic_stats();
            Ok((0..14usize).map(|i| u32::from(s.tile_count(i))).sum())
        };
        settle(g)?;
        let before = total(g)?;
        g.show_cells(10, 10, 30, 14)?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(12, 12), (28, 12)])?;
        g.cancel()?;
        settle(g)?;
        let after = total(g)?;
        g.ensure(before == 0, format!("{o}: {before} network tiles in an empty city"))?;
        g.ensure(after >= 17, format!("{o}: {after} network tiles after drawing a 17-cell road"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: two plants on one road list at least one subnetwork id in common, and the
    /// simulator calls them connected.
    /// Why: a connection between lots is a shared subnetwork, and one unbroken road is one
    /// subnetwork.
    fn lots_on_one_road_share_a_subnetwork(g) {
        let o = original!("cSC4TrafficSimulator::GetSubnetworksForLot", "lots touching the same unbroken road list the same subnetwork id");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.setup().place_lot(lots::COAL_POWER, 8, 4, 0)?;
        g.setup().place_lot(lots::COAL_POWER, 30, 4, 0)?;
        g.setup().place_network(Net::Road, 6, 6, 36, 6)?;
        settle(g)?;
        let (a, b) = (subnetworks(g, (8, 4))?, subnetworks(g, (30, 4))?);
        g.ensure(a.iter().any(|s| b.contains(s)), format!("{o}: no common subnetwork: {a:?} and {b:?}"))?;
        let c = connected(g, (8, 4), (30, 4))?;
        g.ensure(c, format!("{o}: the plants on one road are not connected"))?;
        g.check_invariants()
    }
);
