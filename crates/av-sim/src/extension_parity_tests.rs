//! Parity of the generic extension points with the legacy switches they replace ([`crate::extension`]).
//!
//! For every `av-sim` site of the official mods' switches (community fixes B0401, B0402, B0406, B0409, B0414, B0422,
//! B0426, B0427, B0430, B0431, B0576, B0593, No Kick Out; `nam` N5, N6, N13, N14), the tests show:
//! - with the original rules, no decision handler and the legacy switch off, the site is the original game;
//! - a mod that sets the rule (or answers the decision site) as the legacy switch would gets exactly the legacy
//!   switch's result.
//!
//! The resolvers are tested here; each site is tested end to end next to its own fixtures, in a nested
//! `extension_parity_tests` module (so `cargo test extension_parity_tests` runs them all). The rules and the handler
//! those tests use are held by the test's own thread ([`crate::extension::test_support`]); the tests of the real
//! published snapshot and installed handler publish only values no `av-sim` site reads, under a lock, and put the
//! original back when they end.

use std::sync::{Mutex, MutexGuard, PoisonError};

use framework::extension::decide::{self, Site};
use framework::extension::rules::{
    self, LotFacingNetworks, OrdinanceCarVolumeCut, OrdinanceTravelFallback, PropertyReadOverride, RuleSet, StyleCheck,
    TravelTypeFlags,
};

use crate::extension::{self, test_support};
use crate::residential_simulator::{
    OPERA_HOUSE_BUILDING_TYPE, OPERA_HOUSE_FIXED_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY, PROP_SCHOOL_CAPACITY,
};
use crate::traffic_simulator::{
    CARPOOL_INCENTIVE_TRAVEL_STRATEGY, K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE,
    K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE_NAM, ORDINANCE_CARPOOL_INCENTIVE, port_scale_accident_probability,
    port_viewport_accident_scale,
};

// --- The rules and the handler a mod would use to do what the legacy switches do ---

/// B0401's rule: west and east starts end west or east, north and south starts end north or south.
pub(crate) fn b0401_rules() -> RuleSet {
    RuleSet { neighbor_commute_edges: [0b0101, 0b1010, 0b0101, 0b1010], ..RuleSet::default() }
}

/// B0409's rule: the road types plus train, freight train, light rail and monorail.
pub(crate) fn b0409_rules() -> RuleSet {
    RuleSet { path_prior_check_travel_types: 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8, ..RuleSet::default() }
}

/// B0414's rule: each wealth reads its own trip capacity.
pub(crate) fn b0414_rules() -> RuleSet {
    RuleSet { trip_capacity_wealth_source: [0, 1, 2], ..RuleSet::default() }
}

/// B0422's rules: Carpool Incentive falls back to Shuttle Service's strategy and cuts no car volume.
pub(crate) fn b0422_rules() -> RuleSet {
    RuleSet {
        ordinance_travel_strategy_fallback: vec![OrdinanceTravelFallback {
            ordinance: ORDINANCE_CARPOOL_INCENTIVE,
            strategy: CARPOOL_INCENTIVE_TRAVEL_STRATEGY,
        }],
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut {
            ordinance: ORDINANCE_CARPOOL_INCENTIVE,
            applies: false,
        }),
        ..RuleSet::default()
    }
}

/// B0426's rule: the Opera House's shipped school capacity reads as the fixed one.
pub(crate) fn b0426_rules() -> RuleSet {
    RuleSet {
        property_read_overrides: vec![PropertyReadOverride {
            building_type: OPERA_HOUSE_BUILDING_TYPE,
            property: PROP_SCHOOL_CAPACITY,
            when_value: OPERA_HOUSE_SHIPPED_CAPACITY,
            read_as: OPERA_HOUSE_FIXED_CAPACITY,
        }],
        ..RuleSet::default()
    }
}

/// B0430's rule: the seaport trip factors swapped.
pub(crate) fn b0430_rules() -> RuleSet {
    RuleSet { seaport_trip_factor_order: [1, 0], ..RuleSet::default() }
}

/// B0431's rule: every active style.
pub(crate) fn b0431_rules() -> RuleSet {
    RuleSet { building_style_check: StyleCheck::ActiveStyles, ..RuleSet::default() }
}

/// N5's rule: no stub connects on its own.
pub(crate) fn n5_rules() -> RuleSet {
    RuleSet { auto_connect_stub_networks: 0, ..RuleSet::default() }
}

/// N6's rule: the original's tunnel networks followed by Dirt Road, Street and Light Rail.
pub(crate) fn n6_rules() -> RuleSet {
    RuleSet { tunnel_routed_network_types: vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8], ..RuleSet::default() }
}

/// N13's rules: Dirt Road gives lot access and may be faced.
pub(crate) fn n13_rules() -> RuleSet {
    RuleSet {
        lot_road_access_networks: 0x449 | 1 << 11,
        lot_facing_networks: LotFacingNetworks { mask: 0x449 | 1 << 11, low_priority: 0x408 | 1 << 11 },
        ..RuleSet::default()
    }
}

/// N14's rule: Light Rail on Road, Street and Avenue, Monorail on Rail.
pub(crate) fn n14_rules() -> RuleSet {
    RuleSet {
        transit_network_types: [3 | 16, 4 | 32, 2, 3 | 16, 0, 0, 3 | 16, 8, 16, 32, 3, 3, 2],
        ..RuleSet::default()
    }
}

/// The `av-sim` decision sites a community fixes mod answers.
pub(crate) const RULE_TEST_SITES: u64 = Site::PortStageSwap.bit()
    | Site::GrowthSideBonus.bit()
    | Site::PriorRebuildCell.bit()
    | Site::AccidentFirstCheck.bit()
    | Site::AccidentProbability.bit()
    | Site::GrowthReplaceOccupied.bit();

/// A decision handler that answers the `av-sim` sites as the legacy community fixes do (B0402, B0406, B0576, B0593,
/// No Kick Out), from the arguments and the original's answer only.
pub(crate) fn test_rule_decider(site: Site, args: [i64; 4], current: i64) -> i64 {
    let float = |arg: i64| u32::try_from(arg).map_or(f32::NAN, f32::from_bits);
    match site {
        Site::PortStageSwap | Site::AccidentFirstCheck => 1,
        Site::GrowthSideBonus => i64::from(current != 0 || float(args[2]) != 0.0 || float(args[3]) != 0.0),
        Site::PriorRebuildCell => 0,
        Site::GrowthReplaceOccupied => i64::from(current != 0 && args[0] & !args[1] == 0),
        Site::AccidentProbability => {
            let width = i32::try_from(args[1]).unwrap_or(0);
            let height = i32::try_from(args[2]).unwrap_or(0);
            let scaled = port_scale_accident_probability(float(args[0]), port_viewport_accident_scale(width, height));
            i64::from(scaled.to_bits())
        }
        _ => current,
    }
}

/// A handler that leaves every answer as the original's.
pub(crate) fn original_decider(_site: Site, _args: [i64; 4], current: i64) -> i64 {
    current
}

// --- The real published snapshot and installed handler ---

/// Serialises the tests that publish rules or install a handler (one per process), and puts the original back when
/// dropped.
struct GlobalGuard {
    _lock: MutexGuard<'static, ()>,
}

impl Drop for GlobalGuard {
    fn drop(&mut self) {
        rules::reset();
        decide::uninstall();
    }
}

fn global() -> GlobalGuard {
    static LOCK: Mutex<()> = Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    rules::reset();
    decide::uninstall();
    GlobalGuard { _lock: lock }
}

/// Behaviour: with no rule held by the thread, the sites read the published snapshot; a thread's own rules win over
/// it while held. Why: the sites must follow what the host publishes; the published set here changes only a rule no
/// `av-sim` site reads, so the tests running beside it see nothing.
#[test]
fn the_sites_read_the_published_rules() {
    let _global = global();
    assert!(!extension::with_rules(|r| r.seam_apron));
    rules::publish(RuleSet { seam_apron: true, ..RuleSet::default() });
    assert!(extension::with_rules(|r| r.seam_apron), "the published snapshot");
    {
        let _own = test_support::rules(RuleSet::default());
        assert!(!extension::with_rules(|r| r.seam_apron), "the thread's own rules");
    }
    assert!(extension::with_rules(|r| r.seam_apron));
}

/// Behaviour: with no handler held by the thread, the sites ask the installed handler, only for the sites it
/// subscribed to. Why: the host installs one handler for every mod; the site asked here (the cursor type) is no
/// `av-sim` site, so the tests running beside it see nothing.
#[test]
fn the_sites_ask_the_installed_handler() {
    fn doubled(_site: Site, _args: [i64; 4], current: i64) -> i64 {
        current * 2
    }
    let _global = global();
    assert!(!extension::subscribed(Site::CursorType));
    assert_eq!(extension::decide(Site::CursorType, [0; 4], 4), 4);
    decide::install(doubled, Site::CursorType.bit(), 0);
    assert!(extension::subscribed(Site::CursorType));
    assert!(!extension::subscribed(Site::ThumbnailRowEnd));
    assert_eq!(extension::decide(Site::CursorType, [-1, 0, 0, 0], 4), 8);
    assert_eq!(extension::decide(Site::ThumbnailRowEnd, [0; 4], 4), 4, "a site nobody subscribed to");
    {
        let _own = test_support::decider(original_decider, Site::CursorType.bit());
        assert_eq!(extension::decide(Site::CursorType, [0; 4], 4), 4, "the thread's own handler");
    }
    decide::uninstall();
    assert!(!extension::subscribed(Site::CursorType));
    assert_eq!(extension::decide(Site::CursorType, [0; 4], 4), 4);
}

/// Behaviour: the yes/no and float forms carry the original's answer as 0/1 and as its bits; an answer that is no
/// float's bits leaves the original. Why: the sites pass booleans and probabilities through the same `i64` fold.
#[test]
fn decide_bool_and_f32_carry_the_original() {
    fn answer(site: Site, args: [i64; 4], current: i64) -> i64 {
        match site {
            Site::GrowthSideBonus => args[0],
            Site::AccidentProbability if args[0] == 1 => -1,
            Site::AccidentProbability => i64::from(0.25f32.to_bits()),
            _ => current,
        }
    }
    let _own = test_support::decider(answer, Site::GrowthSideBonus.bit() | Site::AccidentProbability.bit());
    assert!(!extension::decide_bool(Site::GrowthSideBonus, [0, 0, 0, 0], true));
    assert!(extension::decide_bool(Site::GrowthSideBonus, [7, 0, 0, 0], false));
    assert_eq!(extension::decide_f32(Site::AccidentProbability, [0; 4], 0.5).to_bits(), 0.25f32.to_bits());
    assert_eq!(extension::decide_f32(Site::AccidentProbability, [1, 0, 0, 0], 0.5).to_bits(), 0.5f32.to_bits());
    let _none = test_support::decider(answer, 0);
    assert!(extension::decide_bool(Site::GrowthSideBonus, [0, 0, 0, 0], true), "unsubscribed: the original");
}

// --- The resolvers: original, legacy, and the rule a mod sets ---

/// Behaviour: with the original rules and every legacy switch off, every resolver answers the original game.
/// Why: no mod running must be the original game, bit for bit.
#[test]
fn original_rules_and_no_switch_are_the_original_game() {
    let r = RuleSet::default();
    assert_eq!(extension::neighbor_commute_edges(&r, false), [0b1111; 4]);
    assert_eq!(extension::path_prior_check_travel_types(&r, false), 0x16);
    assert_eq!(extension::ordinance_travel_fallback(&r, ORDINANCE_CARPOOL_INCENTIVE, false), None);
    assert!(extension::carpool_cuts_car_volume(&r, false));
    assert_eq!(extension::trip_capacity_wealth_source(&r, false), [0, 0, 0]);
    let opera = (OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY);
    assert_eq!(extension::read_property(&r, false, opera.0, opera.1, opera.2), OPERA_HOUSE_SHIPPED_CAPACITY);
    assert!(!extension::property_reads_overridden(&r, false));
    assert_eq!(extension::seaport_trip_factor_order(&r, false), [0, 1]);
    assert_eq!(extension::building_style_check(&r, false), StyleCheck::CurrentStyle);
    assert_eq!(extension::auto_connect_stub_networks(&r, false), 0xc09);
    assert_eq!(extension::tunnel_routed_network_types(&r, false), [2, 6, 0, 1, 10, 12, 9]);
    assert_eq!(extension::lot_road_access_networks(&r, false), 0x449);
    assert_eq!(extension::lot_facing_networks(&r, false), LotFacingNetworks { mask: 0x449, low_priority: 0x408 });
    assert_eq!(extension::transit_network_types(&r, false), K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE);
    // Unsubscribed decision sites: the original's answers.
    assert!(!extension::port_stage_swap_retires(1, 2, 3, false));
    assert!(!extension::growth_side_bonus(2, 0.0, 1.0, 1.0, false));
    assert!(extension::growth_side_bonus(1, 1.0, 0.0, 0.0, false));
    assert!(extension::growth_replace_occupied(0b0010, || 0b0100, false));
    assert!(extension::prior_rebuild_tunnel_cell(5, 5, 7, false));
    assert!(!extension::accident_first_check_arms(false, || panic!("the viewport is read only when a mod answers")));
    assert_eq!(extension::accident_probability(0.5, 0, 0, || 0.5).to_bits(), 0.5f32.to_bits());
}

/// Behaviour: each rule a mod sets as the legacy switch would gives the legacy switch's answer, with the switch off.
/// Why: the generic path must drive exactly the legacy behaviour so the switches can be deleted.
#[test]
fn each_rule_gives_its_legacy_switchs_answer() {
    let original = RuleSet::default();
    let pairs: [(RuleSet, fn(&RuleSet, bool) -> String); 13] = [
        (b0401_rules(), |r, l| format!("{:?}", extension::neighbor_commute_edges(r, l))),
        (b0409_rules(), |r, l| format!("{:?}", extension::path_prior_check_travel_types(r, l))),
        (b0422_rules(), |r, l| {
            let fallback = extension::ordinance_travel_fallback(r, ORDINANCE_CARPOOL_INCENTIVE, l);
            let other = extension::ordinance_travel_fallback(r, 0xa2bf_1de6, l);
            format!("{fallback:?} {other:?} {}", extension::carpool_cuts_car_volume(r, l))
        }),
        (b0414_rules(), |r, l| format!("{:?}", extension::trip_capacity_wealth_source(r, l))),
        (b0426_rules(), |r, l| {
            let read = |ty, prop, value| extension::read_property(r, l, ty, prop, value);
            format!(
                "{} {} {} {} {}",
                read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY),
                read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, 1300),
                read(OPERA_HOUSE_BUILDING_TYPE + 1, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY),
                read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY + 1, OPERA_HOUSE_SHIPPED_CAPACITY),
                extension::property_reads_overridden(r, l),
            )
        }),
        (b0430_rules(), |r, l| format!("{:?}", extension::seaport_trip_factor_order(r, l))),
        (b0431_rules(), |r, l| format!("{:?}", extension::building_style_check(r, l))),
        (n5_rules(), |r, l| format!("{}", extension::auto_connect_stub_networks(r, l))),
        (n6_rules(), |r, l| format!("{:?}", extension::tunnel_routed_network_types(r, l))),
        (n13_rules(), |r, l| format!("{}", extension::lot_road_access_networks(r, l))),
        (n13_rules(), |r, l| format!("{:?}", extension::lot_facing_networks(r, l))),
        (n14_rules(), |r, l| format!("{:?}", extension::transit_network_types(r, l))),
        (n14_rules(), |r, l| {
            let transit = extension::transit_network_types(r, l);
            format!("{:?}", (0..6).map(|m| extension::transit_mode_networks(r, &transit, m)).collect::<Vec<_>>())
        }),
    ];
    for (index, (rule, answer)) in pairs.iter().enumerate() {
        let legacy = answer(&original, true);
        assert_ne!(legacy, answer(&original, false), "item {index}: the legacy switch changes the answer");
        assert_eq!(answer(rule, false), legacy, "item {index}: the rule gives the legacy answer");
        assert_eq!(answer(rule, true), legacy, "item {index}: the rule with the switch on too");
    }
}

/// Behaviour: a rule a mod moved off the original wins over the legacy switch, and drives values the switch cannot.
/// Why: rules are parameters; the legacy switch is only the fallback while no mod sets the rule.
#[test]
fn a_rule_wins_over_the_legacy_switch() {
    let edges = RuleSet { neighbor_commute_edges: [0b0001, 0b1111, 0b1111, 0b1111], ..RuleSet::default() };
    assert_eq!(extension::neighbor_commute_edges(&edges, true), [0b0001, 0b1111, 0b1111, 0b1111]);
    let prior = RuleSet { path_prior_check_travel_types: 0x1e, ..RuleSet::default() };
    assert_eq!(extension::path_prior_check_travel_types(&prior, true), 0x1e);
    let cut = RuleSet {
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut { ordinance: ORDINANCE_CARPOOL_INCENTIVE, applies: true }),
        ..RuleSet::default()
    };
    assert!(extension::carpool_cuts_car_volume(&cut, true));
    let other_cut = RuleSet {
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut { ordinance: 0xa2bf_1de6, applies: false }),
        ..RuleSet::default()
    };
    assert!(extension::carpool_cuts_car_volume(&other_cut, true), "another ordinance: the original's cut");
    let fallback = RuleSet {
        ordinance_travel_strategy_fallback: vec![OrdinanceTravelFallback { ordinance: 7, strategy: [1; 9] }],
        ..RuleSet::default()
    };
    assert_eq!(extension::ordinance_travel_fallback(&fallback, 7, true), Some([1; 9]));
    assert_eq!(extension::ordinance_travel_fallback(&fallback, ORDINANCE_CARPOOL_INCENTIVE, true), None);
    let wealth = RuleSet { trip_capacity_wealth_source: [2, 2, 2], ..RuleSet::default() };
    assert_eq!(extension::trip_capacity_wealth_source(&wealth, true), [2, 2, 2]);
    let order = RuleSet { seaport_trip_factor_order: [1, 1], ..RuleSet::default() };
    assert_eq!(extension::seaport_trip_factor_order(&order, true), [1, 1]);
    let stubs = RuleSet { auto_connect_stub_networks: 1 << 3, ..RuleSet::default() };
    assert_eq!(extension::auto_connect_stub_networks(&stubs, true), 1 << 3);
    let tunnels = RuleSet { tunnel_routed_network_types: vec![9], ..RuleSet::default() };
    assert_eq!(extension::tunnel_routed_network_types(&tunnels, true), [9]);
    let access = RuleSet { lot_road_access_networks: 0x1, ..RuleSet::default() };
    assert_eq!(extension::lot_road_access_networks(&access, true), 0x1);
    let facing = RuleSet { lot_facing_networks: LotFacingNetworks { mask: 1, low_priority: 0 }, ..RuleSet::default() };
    assert_eq!(extension::lot_facing_networks(&facing, true), LotFacingNetworks { mask: 1, low_priority: 0 });
    let transit = RuleSet { transit_network_types: [1; 13], ..RuleSet::default() };
    assert_eq!(extension::transit_network_types(&transit, true), [1; 13]);
    let reads = RuleSet {
        property_read_overrides: vec![PropertyReadOverride {
            building_type: 1,
            property: 2,
            when_value: 3,
            read_as: 4,
        }],
        ..RuleSet::default()
    };
    let opera = (OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY);
    assert_eq!(extension::read_property(&reads, true, 1, 2, 3), 4);
    assert_eq!(
        extension::read_property(&reads, true, opera.0, opera.1, opera.2),
        OPERA_HOUSE_SHIPPED_CAPACITY,
        "the mod's table replaces the fix's"
    );
}

/// Behaviour: a travel type whose networks a rule replaces moves its transit mode's networks; with no such rule
/// the mode's networks are those of the transit table. Why: N14's travel type network flags.
#[test]
fn travel_type_network_flags_replace_a_modes_networks() {
    let original = RuleSet::default();
    let table = K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE;
    // Mode 4 (light rail, travel type 7): network type 8 only in the original table.
    assert_eq!(extension::transit_mode_networks(&original, &table, 4), 1 << 8);
    let rules = RuleSet {
        travel_type_network_flags: vec![TravelTypeFlags { travel_type: 7, networks: 1 << 8 | 1 << 0 }],
        ..RuleSet::default()
    };
    assert_eq!(extension::transit_mode_networks(&rules, &table, 4), 1 << 8 | 1 << 0);
    assert_eq!(extension::transit_mode_networks(&rules, &table, 5), 1 << 9, "another mode keeps the table's");
    assert_eq!(extension::transit_mode_networks(&rules, &table, 31), 0, "no travel type runs on mode 31");
    assert_eq!(extension::transit_mode_networks(&rules, &table, 40), 0, "a mode past the bits");
    let nam = K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE_NAM;
    assert_eq!(extension::transit_mode_networks(&original, &nam, 4), 1 << 0 | 1 << 3 | 1 << 6 | 1 << 8);
}

/// Behaviour: the decision sites, answered by a handler that does what the legacy fixes do, give the legacy answers;
/// subscribed, the legacy switch is not read. Why: B0402, B0406, B0576, B0593 and No Kick Out move to decision sites.
#[test]
fn each_decision_site_gives_its_legacy_switchs_answer() {
    let weights = [(1, 1.0, 0.5, 0.5), (2, 0.0, 0.5, 1.0), (3, 0.0, 0.0, 0.0), (2, 0.0, 0.0, 2.0)];
    let wealth_cases = [(0b0010u32, 0b0010u32), (0b0010, 0b0100), (0b0110, 0b0110), (0b0110, 0b0010), (0, 0)];
    let viewports = [(1024, 768), (2560, 1440), (5120, 2880), (800, 600)];
    let probabilities = [0.0f32, 0.001, 0.05, 0.5, 1.0];
    let answers = |legacy: bool| {
        let mut out = vec![u32::from(extension::port_stage_swap_retires(0x1234, 0x5678, 2, legacy))];
        out.extend(weights.map(|(t, a, b, c)| u32::from(extension::growth_side_bonus(t, a, b, c, legacy))));
        let no_kick_out = |(occupied, taken)| extension::growth_replace_occupied(occupied, move || taken, legacy);
        out.extend(wealth_cases.map(|c| u32::from(no_kick_out(c))));
        out.push(u32::from(extension::prior_rebuild_tunnel_cell(5, 5, 7, legacy)));
        out.push(u32::from(extension::accident_first_check_arms(legacy, || (1920, 1080))));
        for (w, h) in viewports {
            for p in probabilities {
                let scale = if legacy { port_viewport_accident_scale(w, h) } else { 1.0 };
                let chance = extension::accident_probability(p, w, h, || port_scale_accident_probability(p, scale));
                out.push(chance.to_bits());
            }
        }
        out
    };
    let original = answers(false);
    let legacy = answers(true);
    assert_ne!(original, legacy, "the legacy switches change the answers");
    let _mod = test_support::decider(test_rule_decider, RULE_TEST_SITES);
    assert_eq!(answers(false), legacy, "a mod answering as the fixes do");
    assert_eq!(answers(true), legacy, "the switch is not read while a mod answers");
    let _leave = test_support::decider(original_decider, RULE_TEST_SITES);
    assert_eq!(answers(true), original, "a mod that leaves every answer: the original game, switch on or off");
}

/// Behaviour: a subscribed handler is asked with the documented arguments. Why: the mod-api contract of each site.
#[test]
fn decision_sites_pass_their_arguments() {
    thread_local! {
        static SEEN: std::cell::RefCell<Vec<(Site, [i64; 4], i64)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn record(site: Site, args: [i64; 4], current: i64) -> i64 {
        SEEN.with(|s| s.borrow_mut().push((site, args, current)));
        current
    }
    let _mod = test_support::decider(record, RULE_TEST_SITES);
    let _ = extension::port_stage_swap_retires(0x1234, 0x5678, 2, true);
    let _ = extension::growth_side_bonus(2, 0.0, 0.5, 1.0, true);
    let _ = extension::growth_replace_occupied(0b0110, || 0b0010, true);
    let _ = extension::growth_replace_occupied(0, || unreachable!("no occupant, no question"), true);
    let _ = extension::prior_rebuild_tunnel_cell(-3, 9, 8, true);
    let _ = extension::accident_first_check_arms(true, || (800, 600));
    let _ = extension::accident_probability(0.25, 800, 600, || unreachable!("a mod answers"));
    let bits = |v: f32| i64::from(v.to_bits());
    let want = vec![
        (Site::PortStageSwap, [0x1234, 0x5678, 2, 0], 0),
        (Site::GrowthSideBonus, [2, bits(0.0), bits(0.5), bits(1.0)], 0),
        (Site::GrowthReplaceOccupied, [0b0110, 0b0010, 0, 0], 1),
        (Site::PriorRebuildCell, [-3, 9, 8, 1], 1),
        (Site::AccidentFirstCheck, [0, 800, 600, 0], 0),
        (Site::AccidentProbability, [bits(0.25), 800, 600, 0], bits(0.25)),
    ];
    assert_eq!(SEEN.with(|s| s.borrow().clone()), want);
}

/// Behaviour: the gathered traffic rules are the original's with no mod, and a published rule moves each value.
/// Why: the traffic worker reads only the gathered tables.
#[test]
fn gathered_traffic_rules_follow_the_rules() {
    use crate::traffic_simulator::snapshot::TrafficRules;
    let original = TrafficRules::resolve(&RuleSet::default());
    assert_eq!(original, TrafficRules::default());
    assert_eq!(
        original,
        TrafficRules {
            neighbor_commute_edges: [0b1111; 4],
            path_prior_check_travel_types: 0x16,
            carpool_cuts_car_volume: true
        }
    );
    let mut rules = b0401_rules();
    rules.path_prior_check_travel_types = b0409_rules().path_prior_check_travel_types;
    rules.ordinance_car_volume_cut = b0422_rules().ordinance_car_volume_cut;
    assert_ne!(TrafficRules::resolve(&rules), original);
    for one in [b0401_rules(), b0409_rules(), b0422_rules()] {
        assert_ne!(TrafficRules::resolve(&one), original, "each rule alone moves its value");
    }
}

/// Behaviour: the edge matrix of B0401 blocks exactly the pairs the legacy corner test blocks, for every start edge
/// and every cell around a small map; the original matrix blocks none. Why: `edge_pair_allowed` replaces
/// `b0401_corner_blocked`.
#[test]
fn b0401_edge_matrix_matches_the_corner_rule() {
    const CX: i32 = 6;
    const CZ: i32 = 5;
    let starts = [(-1, 1, -1, 1), (CX, 1, CX, 1), (2, -1, 2, -1), (2, CZ, 2, CZ), (2, 2, 3, 3), (-1, -1, -1, -1)];
    let matrix = extension::neighbor_commute_edges(&b0401_rules(), false);
    for (x1, y1, x2, y2) in starts {
        let from = extension::start_edges(x1, y1, x2, y2, CX, CZ);
        for x in -1..=CX {
            for z in -1..=CZ {
                let dest = extension::cell_edges(x, z, CX, CZ);
                let west_east = x1 < 0 || x2 == CX;
                let north_south = y1 < 0 || y2 == CZ;
                let corner = (west_east && (z < 0 || z >= CZ)) || (north_south && (x < 0 || x >= CX));
                assert_eq!(!extension::edge_pair_allowed(&matrix, from, dest), corner, "start {x1},{y1} cell {x},{z}");
                assert!(extension::edge_pair_allowed(&[0b1111; 4], from, dest));
            }
        }
    }
}
