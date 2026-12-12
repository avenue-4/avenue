//! The previous-connection policy ([`super::prior_groups::PriorPolicy`]): the old mask's mapping, the group table's
//! checks, and the one revision the live reads, the connection rebuild and the gathered batches share.

use std::cell::Cell;

use av_testkit::{FakeCity, World};
use framework::clock::{ThreadDeterministic, deterministic_on_this_thread};
use framework::extension::decide::Site;
use framework::extension::rules::{PriorGroupRow, RuleSet};

use super::prior_groups::{MAX_PRIOR_GROUPS, PriorPolicy, PriorPolicyError};
use super::*;
use crate::aura_simulator::tests_support::grid;
use crate::extension::test_support;
use crate::path_finder::PathFinderTrafficSim;

/// A checked mask a mod may publish: the road types plus train, freight train, light rail and monorail.
pub(super) const RAIL_PRIOR_MASK: u64 = 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8;
/// Cells per side of the test city.
pub(super) const SIDE: i32 = 8;

fn row(travel_type: u8, group: u8, rebuild_source: bool) -> PriorGroupRow {
    PriorGroupRow { travel_type, group, rebuild_source }
}

/// The legacy grouping written out as a table.
pub(super) fn legacy_table() -> Vec<PriorGroupRow> {
    vec![row(3, 0, true), row(5, 0, false), row(7, 1, true), row(8, 2, true)]
}

/// An alternate grouping: monorail shares light rail's words, which light rail rebuilds.
pub(super) fn alternate_table() -> Vec<PriorGroupRow> {
    vec![row(7, 0, true), row(8, 0, false)]
}

pub(super) fn rules(mask: u64, table: Option<Vec<PriorGroupRow>>) -> RuleSet {
    RuleSet { path_prior_check_travel_types: mask, path_prior_groups: table, ..RuleSet::default() }
}

/// An 8 x 8 city with its cell records, rail words and transit switch grid, the policy taken from the rules in
/// force on this thread.
pub(super) struct City {
    pub(super) sim: Rc<TrafficSimulator>,
    _mode: ThreadDeterministic,
    _world: World,
}

fn city() -> City {
    city_in(World::builder().city(FakeCity::new().with_size(128.0, 128.0).rc()).build())
}

/// [`city`] over the services of `world`.
pub(super) fn city_in(world: World) -> City {
    let mode = deterministic_on_this_thread(false);
    let sim = TrafficSimulator::new();
    let last = SIDE - 1;
    sim.put_cell_count_x(SIDE);
    sim.put_cell_count_z(SIDE);
    sim.max_cell_x_2f0.set(last);
    sim.max_cell_z_2f4.set(last);
    sim.put_max_cell_x(last);
    sim.put_max_cell_z(last);
    sim.alloc_cell_records();
    let side = SIDE.wrap::<usize>();
    *sim.network_info_grid.borrow_mut() = vec![vec![None; side]; side];
    *sim.transit_switch_key_grid.borrow_mut() = Some(grid::<u32>(1, SIDE, 0));
    City { sim, _mode: mode, _world: world }
}

/// The rail words of group `group` at `(x, z)`.
pub(super) fn words(sim: &TrafficSimulator, x: i32, z: i32, group: usize) -> [u16; 4] {
    sim.rail_prior_bits.borrow().as_ref().expect("rail words")[sim.cell_idx(x, z).wrap::<usize>()][group]
}

/// The record's road word of entry side `edge` at `(x, z)`.
fn road_word(sim: &TrafficSimulator, x: i32, z: i32, edge: usize) -> u16 {
    PathFinderTrafficSim::cell_word(sim, sim.cell_idx(x, z).wrap::<usize>(), 18 + edge)
}

/// Behaviour: the old mask alone maps to the grouping the engine always applied (train and freight train share
/// group 0, light rail 1, monorail 2; train, light rail and monorail rebuild), only for the checked types; the
/// original mask has no group; the subway stays on the record's words even when checked.
/// Why: a mod built before the group table must keep its behaviour, and the subway's exclusion is NAM's choice,
/// not something to derive.
#[test]
fn the_old_mask_maps_to_the_existing_groups() {
    let legacy = PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK);
    let groups: Vec<_> = (0..9).map(|t| legacy.group_of(t)).collect();
    assert_eq!(groups, [None, None, None, Some(0), None, Some(0), None, Some(1), Some(2)]);
    let sources: Vec<_> = (0..9).filter(|&t| legacy.rebuilds(t)).collect();
    assert_eq!(sources, [3, 7, 8]);
    assert_eq!(legacy.checked, RAIL_PRIOR_MASK);
    assert_eq!(PriorPolicy::from_table(RAIL_PRIOR_MASK, &legacy_table()), Ok(legacy), "the table equal to the mapping");

    let original = PriorPolicy::from_legacy_mask(0x16);
    assert_eq!(original, PriorPolicy::ORIGINAL);
    assert!(!original.any_rebuild());
    assert!((0..9).all(|t| original.group_of(t).is_none()));

    let with_subway = PriorPolicy::from_legacy_mask(0x16 | 1 << 6);
    assert_eq!(with_subway.group_of(6), None, "the subway reads the record's words");
    assert!(with_subway.checks(6));
}

/// Behaviour: each malformed table is refused whole, and resolving it gives the original policy, not the
/// mask's legacy mapping.
/// Why: a refused table must never be reinterpreted as something the mod did not ask for.
#[test]
fn invalid_tables_are_refused_whole() {
    let cap = u8::try_from(MAX_PRIOR_GROUPS).expect("small");
    let cases = [
        (vec![row(9, 0, true)], PriorPolicyError::TravelType(9)),
        (vec![row(3, 0, true), row(3, 1, true)], PriorPolicyError::Duplicate(3)),
        (vec![row(3, cap, true)], PriorPolicyError::Group { travel_type: 3, group: cap }),
        (vec![row(5, 0, false)], PriorPolicyError::Sources { group: 0, count: 0 }),
        (vec![row(3, 0, true), row(7, 0, true)], PriorPolicyError::Sources { group: 0, count: 2 }),
        (vec![row(6, 1, true)], PriorPolicyError::SourceNotChecked(6)),
        (vec![row(1, 0, true)], PriorPolicyError::RecordWordsOnly(1)),
        (vec![row(0, 0, true)], PriorPolicyError::RecordWordsOnly(0)),
    ];
    for (table, why) in cases {
        assert_eq!(PriorPolicy::from_table(RAIL_PRIOR_MASK, &table), Err(why), "{table:?}");
        assert_eq!(PriorPolicy::resolve(&rules(RAIL_PRIOR_MASK, Some(table))), PriorPolicy::ORIGINAL, "{why}");
    }
    let mixed = PriorPolicy::from_table(RAIL_PRIOR_MASK, &[row(3, 0, true), row(8, 0, false)]).expect("modes may mix");
    assert_eq!(mixed.group_of(8), Some(0));
}

/// Behaviour: a freight train reads the group-0 word a train connection wrote, under the legacy mapping and under
/// the explicit table equal to it.
/// Why: trains and freight trains run on the same track and must see the same previous connections.
#[test]
fn train_and_freight_share_the_train_built_words() {
    for table in [None, Some(legacy_table())] {
        let _rules = test_support::rules(rules(RAIL_PRIOR_MASK, table.clone()));
        let c = city();
        c.sim.full_set_path_node_connection(3, 3, 0, 2, 3);
        let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
        let train = PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 3, 0);
        assert_eq!(PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 5, 0), train, "{table:?}");
        assert_eq!(words(&c.sim, 4, 3, 0), [0xffff; 4], "words start all allowed; the bit lands in group 0");
    }
    // A cleared group-0 word is what both read.
    let _rules = test_support::rules(rules(RAIL_PRIOR_MASK, Some(legacy_table())));
    let c = city();
    let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
    c.sim.rail_prior_bits.borrow_mut().as_mut().expect("rail words")[cell][0][0] = 0x0010;
    assert_eq!(PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 5, 0), 0x0010);
    assert_eq!(PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 3, 0), 0x0010);
}

/// Behaviour: under the table `{7: 0 (source), 8: 0}` a monorail connection writes and reads group 0, the light
/// rail's words, and never group 2.
/// Why: the package chooses which modes share a group; a hardcoded grouping would ignore it.
#[test]
fn an_alternate_grouping_moves_the_monorail_words() {
    let _rules = test_support::rules(rules(RAIL_PRIOR_MASK, Some(alternate_table())));
    let c = city();
    let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
    {
        let mut rail = c.sim.rail_prior_bits.borrow_mut();
        let rail = rail.as_mut().expect("rail words");
        rail[cell][0] = [0; 4];
        rail[cell][2] = [0; 4];
    }
    c.sim.full_set_path_node_connection(3, 3, 1, 2, 8);
    assert_ne!(words(&c.sim, 4, 3, 0), [0; 4], "the monorail wrote the shared group");
    assert_eq!(words(&c.sim, 4, 3, 2), [0; 4], "group 2 is nobody's under this table");
    let monorail = PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 8, 0);
    assert_eq!(monorail, PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 7, 0));
}

/// Behaviour: a road connection and a train connection through the same cell write the record's road word and the
/// train's group word, each leaving the other alone.
/// Why: an elevated rail over a road must not take the road's previous connections, nor give its own.
#[test]
fn stacked_tracks_keep_road_and_rail_words_apart() {
    let _rules = test_support::rules(rules(RAIL_PRIOR_MASK, None));
    let c = city();
    let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
    c.sim.rec_mut(c.sim.cell_idx(4, 3), |r| r.prior_bits = [0; 8]);
    c.sim.rail_prior_bits.borrow_mut().as_mut().expect("rail words")[cell][0] = [0; 4];
    c.sim.full_set_path_node_connection(3, 3, 1, 2, 1);
    let road = road_word(&c.sim, 4, 3, 0);
    assert_ne!(road, 0, "the road wrote its record word");
    assert_eq!(words(&c.sim, 4, 3, 0), [0; 4], "and not the rail's");
    c.sim.full_set_path_node_connection(3, 3, 2, 2, 3);
    assert_eq!(road_word(&c.sim, 4, 3, 0), road, "the train left the road word alone");
    assert_ne!(words(&c.sim, 4, 3, 0)[0], 0, "and wrote its group");
}

thread_local! {
    static ASKED: Cell<u32> = const { Cell::new(0) };
    static ANSWER: Cell<i64> = const { Cell::new(1) };
}

fn tunnel_decider(_site: Site, _args: [i64; 4], _current: i64) -> i64 {
    ASKED.with(|a| a.set(a.get() + 1));
    ANSWER.with(Cell::get)
}

/// Behaviour: at a tunnel cell a mod answering `PriorRebuildCell` with 0 keeps the rail groups from being rebuilt
/// there, with 1 lets them rebuild; off tunnels, or with no group rebuilt at all, the site is never asked.
/// Why: the rebuild would clear the rail's words at a tunnel's edge and block the tunnel,
/// and the original game must never pay for the question.
#[test]
fn tunnel_cells_follow_the_rebuild_decision() {
    let _decider = test_support::decider(tunnel_decider, Site::PriorRebuildCell.bit());
    let legacy = PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK);
    ASKED.with(|a| a.set(0));
    ANSWER.with(|a| a.set(0));
    let refused = rebuilt_rail_types(&legacy, true, 4, 4);
    assert_eq!(refused, [false; 9], "a refused tunnel cell rebuilds nothing");
    assert_eq!(ASKED.with(Cell::get), 3, "asked once per rebuild source");
    ANSWER.with(|a| a.set(1));
    let allowed: Vec<_> = (0..9).filter(|&t| rebuilt_rail_types(&legacy, true, 4, 4)[t]).collect();
    assert_eq!(allowed, [3, 7, 8]);
    ASKED.with(|a| a.set(0));
    let open: Vec<_> = (0..9).filter(|&t| rebuilt_rail_types(&legacy, false, 4, 4)[t]).collect();
    assert_eq!(open, [3, 7, 8], "off a tunnel every source rebuilds");
    assert_eq!(rebuilt_rail_types(&PriorPolicy::ORIGINAL, true, 4, 4), [false; 9]);
    assert_eq!(ASKED.with(Cell::get), 0, "never asked off a tunnel or with no rebuild");
}

/// Behaviour: a policy published after the records exist is taken by `refresh_prior_policy`: it returns true,
/// moves the policy revision and the world epoch, and rebuilds the connections (the rail words go back to all
/// allowed). Publishing the same policy again returns false and moves nothing.
/// Why: before, enabling the fix mid-session did nothing for rail until a reload, and a worker batch gathered under
/// the old policy was applied as exact.
#[test]
fn a_policy_change_rebuilds_and_bumps_the_epoch() {
    let c = city();
    assert_eq!(c.sim.prior_policy(), PriorPolicy::ORIGINAL);
    let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
    c.sim.rail_prior_bits.borrow_mut().as_mut().expect("rail words")[cell][0] = [0x1234; 4];
    let (epoch, rev) = (c.sim.world_epoch(), c.sim.prior_policy_rev());
    let _rules = test_support::rules(rules(RAIL_PRIOR_MASK, None));
    assert!(c.sim.refresh_prior_policy());
    assert_eq!(c.sim.prior_policy(), PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK));
    assert_ne!(c.sim.prior_policy_rev(), rev);
    assert_ne!(c.sim.world_epoch(), epoch);
    assert_eq!(words(&c.sim, 4, 3, 0), [0xffff; 4], "the connections were rebuilt under the new policy");

    let (epoch, rev) = (c.sim.world_epoch(), c.sim.prior_policy_rev());
    let _same = test_support::rules(rules(RAIL_PRIOR_MASK, None));
    assert!(!c.sim.refresh_prior_policy(), "the same policy again");
    assert_eq!((c.sim.world_epoch(), c.sim.prior_policy_rev()), (epoch, rev));
}

/// Behaviour: with the original rules republished (the generation moved), `refresh_prior_policy` returns false and
/// neither the revision, the epoch nor the rail words move.
/// Why: the original game must stay bit for bit what it was: no rebuild, no epoch bump.
#[test]
fn vanilla_policy_never_rebuilds_or_bumps() {
    let c = city();
    let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
    c.sim.rail_prior_bits.borrow_mut().as_mut().expect("rail words")[cell][0] = [0x1234; 4];
    let (epoch, rev) = (c.sim.world_epoch(), c.sim.prior_policy_rev());
    let _rules = test_support::rules(RuleSet::default());
    assert!(!c.sim.refresh_prior_policy());
    assert!(!c.sim.refresh_prior_policy(), "nothing moved since");
    assert_eq!((c.sim.world_epoch(), c.sim.prior_policy_rev()), (epoch, rev));
    assert_eq!(words(&c.sim, 4, 3, 0), [0x1234; 4]);
}

/// Behaviour: the original, the legacy mapping and the alternate table give three different policies, and the
/// gathered batch carries the one in force.
/// Why: changing only the package's data must change what the searches read.
#[test]
fn changing_only_guest_policy_changes_the_policy_the_searches_read() {
    let policies = [
        PriorPolicy::resolve(&RuleSet::default()),
        PriorPolicy::resolve(&rules(RAIL_PRIOR_MASK, None)),
        PriorPolicy::resolve(&rules(RAIL_PRIOR_MASK, Some(alternate_table()))),
    ];
    assert_ne!(policies[0], policies[1]);
    assert_ne!(policies[1], policies[2]);
    assert_ne!(policies[0], policies[2]);
    for (policy, table) in policies.iter().zip([None, Some(None), Some(Some(alternate_table()))]) {
        let _rules = table.map(|t| test_support::rules(rules(RAIL_PRIOR_MASK, t)));
        let c = city();
        assert_eq!(c.sim.prior_policy(), *policy, "the records take the policy in force");
        assert_eq!(gather::gather_tables(&c.sim).rules.prior, *policy, "and the gathered batch carries it");
    }
}

/// Monorail, its travel type and its transit network.
pub(super) const MONORAIL: usize = 8;
const MONORAIL_NETWORK: i32 = 5;
/// The cell beside which the searches end (they stop on its West neighbour).
const END: (i32, i32) = (7, 2);

/// The monorail tracks of the route fixture as `(x, z, entry edge, exit edge)` (edges W 0, N 1, E 2, S 3): a
/// straight line along row 2 entered from the West map edge, detour A over row 1 from (2,2) back to (4,2), and
/// detour B over row 3 from (4,2) back to (6,2).
const MONORAIL_TRACKS: &[(i32, i32, i32, i32)] = &[
    (0, 2, 0, 2),
    (1, 2, 0, 2),
    (2, 2, 0, 2),
    (3, 2, 0, 2),
    (4, 2, 0, 2),
    (5, 2, 0, 2),
    (6, 2, 0, 2),
    (7, 2, 0, 2),
    // Detour A.
    (2, 2, 0, 1),
    (2, 1, 3, 2),
    (3, 1, 0, 2),
    (4, 1, 0, 3),
    (4, 2, 1, 2),
    // Detour B.
    (4, 2, 0, 3),
    (4, 2, 1, 3),
    (4, 3, 1, 2),
    (5, 3, 0, 2),
    (6, 3, 0, 1),
    (6, 2, 3, 2),
];

/// The route fixture: the monorail tracks of [`MONORAIL_TRACKS`], laid through the connection writer under the
/// policy in force, then the previous-connection words a connection rebuild left at two junctions: group 0 has no
/// continuation out of (3,2), group 2 none out of (5,2). Every other word allows every turn.
fn monorail_city() -> City {
    let c = city();
    THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow_mut()[MONORAIL][0] = 2.0);
    *c.sim.initial_costs_ee0.borrow_mut() = [0.5; 9];
    *c.sim.travel_mode_costs.borrow_mut() = [1.0; 9];
    *c.sim.travel_type_flags_e95.borrow_mut() = [true; 9];
    c.sim.put_value_ea8(1);
    c.sim.put_value_f60(1.0);
    let mut laid = std::collections::BTreeSet::new();
    for &(x, z, from, to) in MONORAIL_TRACKS {
        if laid.insert((x, z)) {
            let info = c.sim.add_network_info(MONORAIL_NETWORK, x, z);
            let mut n = info.borrow_mut();
            (n.network_type, n.capacity_inverse, n.damage_penalty) = (0, 1.0, 1.0);
        }
        c.sim.full_set_path_node_connection(x, z, from, to, MONORAIL.wrap::<i32>());
    }
    {
        let mut rail = c.sim.rail_prior_bits.borrow_mut();
        let rail = rail.as_mut().expect("rail words");
        rail[c.sim.cell_idx(3, 2).wrap::<usize>()][0] = [0; 4];
        rail[c.sim.cell_idx(5, 2).wrap::<usize>()][2] = [0; 4];
    }
    c
}

/// A monorail search from the West map edge on row 2 to [`END`] in `s`: the result and the cells of the route.
pub(super) fn monorail_search<W: crate::path_finder::PathWorld>(
    mut s: crate::path_finder::PathFinderState<W>,
) -> (i32, Vec<(u16, u16)>) {
    s.init_tables(SIDE, SIDE);
    s.travel_types = 1 << MONORAIL;
    s.travel_types_2 = 1 << MONORAIL;
    s.trip_destination_filter = av_iface::PathFinder_TripDestinationFilter(3);
    s.start_rect = GridRect { x1: -1, y1: 2, x2: -1, y2: 2 };
    s.end_rect = GridRect { x1: END.0, y1: END.1, x2: END.0, y2: END.1 };
    s.max_trip_length = 1000.0;
    s.traffic_density = 1;
    s.route = Some(std::collections::VecDeque::new());
    let result = s.find_path();
    let route = s.route.as_ref().expect("a route").iter().map(|d| (d.x, d.z)).collect();
    (result, route)
}

/// The monorail search over the live simulator, as the main thread runs it.
pub(super) fn monorail_route(c: &City) -> (i32, Vec<(u16, u16)>) {
    let sim: Rc<dyn PathFinderTrafficSim> = c.sim.clone();
    let mut s = crate::path_finder::PathFinderState::new();
    s.world.set_sim(Rc::downgrade(&sim));
    monorail_search(s)
}

/// The monorail search over a batch gathered from the simulator, as the trip worker runs it.
fn worker_monorail_route(c: &City) -> (i32, Vec<(u16, u16)>) {
    let sim = &*c.sim;
    let mut cursor = gather::GatherACursor { phase: Some(TripPhase::Full), ..gather::GatherACursor::default() };
    let mut pending = gather::PendingBatch {
        epoch: sim.world_epoch(),
        prior_rev: sim.prior_policy_rev(),
        ..gather::PendingBatch::default()
    };
    let batch = loop {
        if let Some(batch) = gather::gather_a_slice(sim, &mut cursor, &mut pending, &mut || false) {
            break batch;
        }
    };
    assert_eq!(batch.mirror.tables.rules.prior, sim.prior_policy(), "the batch carries the policy in force");
    monorail_search(crate::path_finder::PathFinderState::with_world(snapshot::SnapshotWorld::new(batch)))
}

/// Behaviour: over the same tracks and the same previous-connection words, the policy alone picks the monorail's
/// route: the original policy does not check monorail, so it runs straight along row 2; the legacy mapping reads
/// group 2, blocked out of (5,2), so it leaves the line at (4,2) for detour B; the alternate table `{7: 0 (source),
/// 8: 0}` reads group 0, blocked out of (3,2), so it takes detour A and rejoins the line at (4,2).
/// Why: the package's group table must change where trips go, not only which words are written.
#[test]
fn an_alternate_grouping_changes_the_monorail_route() {
    let straight: Vec<(u16, u16)> = (0..=6).map(|x| (x, 2)).collect();
    let detour_b = vec![(0, 2), (1, 2), (2, 2), (3, 2), (4, 2), (4, 3), (5, 3), (6, 3), (6, 2)];
    let detour_a = vec![(0, 2), (1, 2), (2, 2), (2, 1), (3, 1), (4, 1), (4, 2), (5, 2), (6, 2)];
    let cases = [
        (RuleSet::default(), PriorPolicy::ORIGINAL, straight),
        (rules(RAIL_PRIOR_MASK, None), PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK), detour_b.clone()),
        (rules(RAIL_PRIOR_MASK, Some(legacy_table())), PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK), detour_b),
        (
            rules(RAIL_PRIOR_MASK, Some(alternate_table())),
            PriorPolicy::from_table(RAIL_PRIOR_MASK, &alternate_table()).expect("valid"),
            detour_a,
        ),
    ];
    for (rule_set, policy, expected) in cases {
        let _rules = test_support::rules(rule_set);
        let c = monorail_city();
        assert_eq!(c.sim.prior_policy(), policy);
        assert_eq!(monorail_route(&c), (1, expected), "{policy:?}");
    }
}

/// Behaviour: under each policy (original, legacy mapping, the table equal to it, the alternate table) the trip
/// worker's search over a gathered batch takes the same monorail route as the main thread's search over the live
/// simulator, and the routes of the three distinct policies differ.
/// Why: the worker must read the policy and the words the batch was gathered under, so moving a pass to the worker
/// never changes where a trip goes, whatever the package's table says.
#[test]
fn the_worker_routes_each_policy_as_the_main_thread_does() {
    let tables = [
        RuleSet::default(),
        rules(RAIL_PRIOR_MASK, None),
        rules(RAIL_PRIOR_MASK, Some(legacy_table())),
        rules(RAIL_PRIOR_MASK, Some(alternate_table())),
    ];
    let mut routes = Vec::new();
    for rule_set in tables {
        let _rules = test_support::rules(rule_set);
        let c = monorail_city();
        let inline = monorail_route(&c);
        assert_eq!(inline.0, 1, "{:?}", c.sim.prior_policy());
        assert_eq!(worker_monorail_route(&c), inline, "{:?}", c.sim.prior_policy());
        routes.push(inline);
    }
    assert_eq!(routes[1], routes[2], "the legacy table routes as the old mask alone");
    assert!(routes[0] != routes[1] && routes[1] != routes[3] && routes[0] != routes[3], "{routes:?}");
}
