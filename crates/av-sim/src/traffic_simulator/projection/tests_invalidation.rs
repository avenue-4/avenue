//! Each `world_epoch` bump site, called for real on the fixture city: the marks it records must let an incremental
//! projection reach the same digest as a fresh one, with the revision movement its class implies.

use av_testkit::occupants::FakeOccupant;

use super::super::{FerryTerminal, TrafficSimulator};
use super::fixture::{ROW, SWITCH_ID, TUNNEL, city, gather, point};
use super::pages::Projection;

/// How a revision must move after a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moves {
    Yes,
    No,
}

/// One bump site: its name, the change it makes (setup included), and how `(graph, inputs)` must move.
type Row = (&'static str, fn(&TrafficSimulator), Moves, Moves);

const ROWS: &[Row] = &[
    // Topology: the connection rebuild clears the road around cell 10.
    ("do_connections_changed", |sim| sim.do_connections_changed(10, ROW, 10, ROW), Moves::Yes, Moves::No),
    // Topology: the tunnel mouth leaves the tunnel map.
    (
        "do_tunnel_changed",
        |sim| sim.do_tunnel_changed(&*FakeOccupant::at_cell(0, TUNNEL.0, TUNNEL.1).occupant(), false),
        Moves::Yes,
        Moves::No,
    ),
    // Inputs(Costs, rect): the intersection data rewrites the capacities of the road around cell 12.
    ("update_intersection_data", |sim| sim.update_intersection_data(12, ROW, 12, ROW), Moves::No, Moves::Yes),
    // Inputs(Switches): the transit switch entry cost table follows the transit funding curve.
    (
        "update_transit_switch_entry_cost",
        |sim| {
            sim.entry_cost_curve.borrow_mut().data = vec![point(0.0, 5.0)];
            sim.update_transit_switch_entry_cost();
        },
        Moves::No,
        Moves::Yes,
    ),
    // TopologyAll with nothing projected changing.
    (
        "erase_ferry_terminal",
        |sim| {
            sim.ferry_terminals.borrow_mut().push(FerryTerminal::default());
            sim.erase_ferry_terminal(0);
        },
        Moves::No,
        Moves::No,
    ),
    // Topology of a map-edge cell, with no edge entry there: nothing projected changes.
    ("remove_neighbor_connection", |sim| sim.remove_neighbor_connection(1, 0, ROW), Moves::No, Moves::No),
    // No lot: the lot sites change nothing.
    ("do_lot_activated(None)", |sim| sim.do_lot_activated(None), Moves::No, Moves::No),
    ("do_lot_deactivated(None)", |sim| sim.do_lot_deactivated(None), Moves::No, Moves::No),
];

/// Behaviour: for each row, after the real simulator function runs, the marks the next gather drains bring an
/// incremental projection to a fresh projection's digest, and the graph and inputs revisions move as the row's class
/// says (a topology site moves the graph only; an inputs site the inputs only; a site with no projected change
/// neither).
/// Why: a missing or misclassified mark would leave the provider searching an old tile; the digest comparison
/// catches it without trusting the classification.
#[test]
fn incremental_and_fresh_projection_digests_match_after_each_invalidation() {
    for &(name, site, graph, inputs) in ROWS {
        let (sim, _) = city();
        let (world, _) = gather(&sim);
        let (mut projection, _) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
        let before = projection.revision();
        site(&sim);
        let (world, marks) = gather(&sim);
        assert!(!marks.is_empty(), "{name}: the site recorded no mark");
        projection.advance(&world, &marks).expect("advance");
        let (fresh, _) = Projection::fresh(sim.projection_city(), &world).expect("fresh");
        assert_eq!(projection.digest(), fresh.digest(), "{name}: incremental and fresh digests");
        let after = projection.revision();
        let moved = |a: u64, b: u64| if a == b { Moves::No } else { Moves::Yes };
        assert_eq!((moved(before.0, after.0), moved(before.1, after.1)), (graph, inputs), "{name}: revisions");
    }
}

/// Behaviour: a projected column written without any bump site (here a switch's entry factor set directly) leaves
/// no mark, so the incremental projection does not move although a fresh one differs.
/// Why: the contrast for the table above: the digest comparison does detect a missing mark, so every writer of a
/// projected column needs one (see the report's list of unmarked writers).
#[test]
fn a_switch_entry_change_without_a_mark_is_not_published() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let (mut projection, _) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
    sim.transit_switches.borrow_mut().get_mut(&SWITCH_ID).expect("the switch").entry_cost_factor = 7.0;
    let (world, marks) = gather(&sim);
    assert!(marks.is_empty());
    assert_eq!(projection.advance(&world, &marks), Ok(None));
    let (fresh, _) = Projection::fresh(sim.projection_city(), &world).expect("fresh");
    assert_ne!(projection.digest(), fresh.digest());
}
