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

/// The checked mask of community fix B0409: the road types plus train, freight train, light rail and monorail.
const B0409_MASK: u64 = 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8;
/// Cells per side of the test city.
const SIDE: i32 = 8;

fn row(travel_type: u8, group: u8, rebuild_source: bool) -> PriorGroupRow {
    PriorGroupRow { travel_type, group, rebuild_source }
}

/// The legacy grouping written out as a table.
fn legacy_table() -> Vec<PriorGroupRow> {
    vec![row(3, 0, true), row(5, 0, false), row(7, 1, true), row(8, 2, true)]
}

/// An alternate grouping: monorail shares light rail's words, which light rail rebuilds.
fn alternate_table() -> Vec<PriorGroupRow> {
    vec![row(7, 0, true), row(8, 0, false)]
}

fn rules(mask: u64, table: Option<Vec<PriorGroupRow>>) -> RuleSet {
    RuleSet { path_prior_check_travel_types: mask, path_prior_groups: table, ..RuleSet::default() }
}

/// An 8 x 8 city with its cell records, rail words and transit switch grid, the policy taken from the rules in
/// force on this thread.
struct City {
    sim: Rc<TrafficSimulator>,
    _mode: ThreadDeterministic,
    _world: World,
}

fn city() -> City {
    let world = World::builder().city(FakeCity::new().with_size(128.0, 128.0).rc()).build();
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
fn words(sim: &TrafficSimulator, x: i32, z: i32, group: usize) -> [u16; 4] {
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
    let legacy = PriorPolicy::from_legacy_mask(B0409_MASK);
    let groups: Vec<_> = (0..9).map(|t| legacy.group_of(t)).collect();
    assert_eq!(groups, [None, None, None, Some(0), None, Some(0), None, Some(1), Some(2)]);
    let sources: Vec<_> = (0..9).filter(|&t| legacy.rebuilds(t)).collect();
    assert_eq!(sources, [3, 7, 8]);
    assert_eq!(legacy.checked, B0409_MASK);
    assert_eq!(PriorPolicy::from_table(B0409_MASK, &legacy_table()), Ok(legacy), "the table equal to the mapping");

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
        assert_eq!(PriorPolicy::from_table(B0409_MASK, &table), Err(why), "{table:?}");
        assert_eq!(PriorPolicy::resolve(&rules(B0409_MASK, Some(table))), PriorPolicy::ORIGINAL, "{why}");
    }
    let mixed = PriorPolicy::from_table(B0409_MASK, &[row(3, 0, true), row(8, 0, false)]).expect("modes may mix");
    assert_eq!(mixed.group_of(8), Some(0));
}

/// Behaviour: a freight train reads the group-0 word a train connection wrote, under the legacy mapping and under
/// the explicit table equal to it.
/// Why: trains and freight trains run on the same track and must see the same previous connections.
#[test]
fn train_and_freight_share_the_train_built_words() {
    for table in [None, Some(legacy_table())] {
        let _rules = test_support::rules(rules(B0409_MASK, table.clone()));
        let c = city();
        c.sim.full_set_path_node_connection(3, 3, 0, 2, 3);
        let cell = c.sim.cell_idx(4, 3).wrap::<usize>();
        let train = PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 3, 0);
        assert_eq!(PathFinderTrafficSim::rail_prior_word(&*c.sim, cell, 5, 0), train, "{table:?}");
        assert_eq!(words(&c.sim, 4, 3, 0), [0xffff; 4], "words start all allowed; the bit lands in group 0");
    }
    // A cleared group-0 word is what both read.
    let _rules = test_support::rules(rules(B0409_MASK, Some(legacy_table())));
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
    let _rules = test_support::rules(rules(B0409_MASK, Some(alternate_table())));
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
    let _rules = test_support::rules(rules(B0409_MASK, None));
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
/// Why: the rebuild would clear the rail's words at a tunnel's edge and block the tunnel (community fix B0593),
/// and the original game must never pay for the question.
#[test]
fn tunnel_cells_follow_the_rebuild_decision() {
    let _decider = test_support::decider(tunnel_decider, Site::PriorRebuildCell.bit());
    let legacy = PriorPolicy::from_legacy_mask(B0409_MASK);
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
    let _rules = test_support::rules(rules(B0409_MASK, None));
    assert!(c.sim.refresh_prior_policy());
    assert_eq!(c.sim.prior_policy(), PriorPolicy::from_legacy_mask(B0409_MASK));
    assert_ne!(c.sim.prior_policy_rev(), rev);
    assert_ne!(c.sim.world_epoch(), epoch);
    assert_eq!(words(&c.sim, 4, 3, 0), [0xffff; 4], "the connections were rebuilt under the new policy");

    let (epoch, rev) = (c.sim.world_epoch(), c.sim.prior_policy_rev());
    let _same = test_support::rules(rules(B0409_MASK, None));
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
        PriorPolicy::resolve(&rules(B0409_MASK, None)),
        PriorPolicy::resolve(&rules(B0409_MASK, Some(alternate_table()))),
    ];
    assert_ne!(policies[0], policies[1]);
    assert_ne!(policies[1], policies[2]);
    assert_ne!(policies[0], policies[2]);
    for (policy, table) in policies.iter().zip([None, Some(None), Some(Some(alternate_table()))]) {
        let _rules = table.map(|t| test_support::rules(rules(B0409_MASK, t)));
        let c = city();
        assert_eq!(c.sim.prior_policy(), *policy, "the records take the policy in force");
        assert_eq!(gather::gather_tables(&c.sim).rules.prior, *policy, "and the gathered batch carries it");
    }
}
