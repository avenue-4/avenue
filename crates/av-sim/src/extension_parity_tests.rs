//! The generic extension points `av-sim` reads ([`crate::extension`]).
//!
//! For every `av-sim` rule and decision site, the tests show:
//! - with the original rules and no decision handler, the site is the original game;
//! - a rule a mod sets drives its resolver, for each value it may take (a value off the original's, and a second
//!   one), and a subscribed handler drives its decision site.
//!
//! The resolvers are tested here; some sites are tested end to end next to their own fixtures, in a nested
//! `extension_parity_tests` module (so `cargo test extension_parity_tests` runs them all). The rules and the handler
//! those tests use are held by the test's own thread ([`crate::extension::test_support`]); the tests of the real
//! published snapshot and installed handler publish only values no `av-sim` site reads, under a lock, and put the
//! original back when they end.

use std::sync::{Mutex, MutexGuard, PoisonError};

use framework::cast::ToFloat;
use framework::extension::decide::{self, Site};
use framework::extension::rules::{
    self, LotFacingNetworks, OrdinanceCarVolumeCut, OrdinanceTravelFallback, PropertyReadOverride, RuleSet, StyleCheck,
    TravelTypeFlags,
};

use crate::extension::{self, test_support};
use crate::residential_simulator::PROP_SCHOOL_CAPACITY;
use crate::traffic_simulator::prior_groups::PriorPolicy;
use crate::traffic_simulator::{K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE, ORDINANCE_CARPOOL_INCENTIVE};

// --- Values a mod may hand the rules (test data: the engine holds none of them) ---

/// A travel strategy adjustment a mod may give an ordinance that ships none: Shuttle Service's own 0x8a612fee
/// (`SimCity_1.dat` 0xa2bf1de5), 5 points of every wealth's trips moved from the car-bound strategy to transit.
pub(crate) const FALLBACK_TRAVEL_STRATEGY: [i32; 9] = [5, -5, 0, 5, 0, -5, 5, -5, 0];

/// The Opera House reward's building type, the school capacity its exemplar ships with, and a capacity a mod may
/// read it as.
pub(crate) const OPERA_HOUSE_BUILDING_TYPE: u32 = 0x032b_0000;
pub(crate) const OPERA_HOUSE_SHIPPED_CAPACITY: u32 = 1200;
const OPERA_HOUSE_READ_AS: u32 = 25_000;

/// The viewport of the original's era (2003), which a mod may normalise accident probabilities to.
const CLASSIC_VIEWPORT_PIXELS: f32 = 1024.0 * 768.0;

/// How many 1024x768 screens the viewport holds (at least 1). Invalid sizes (<= 0) give 1.
fn viewport_accident_scale(viewport_w: i32, viewport_h: i32) -> f32 {
    if viewport_w <= 0 || viewport_h <= 0 {
        return 1.0;
    }
    ((viewport_w.to_f32_lossy() * viewport_h.to_f32_lossy()) / CLASSIC_VIEWPORT_PIXELS).max(1.0)
}

/// The per-intersection probability that keeps the chance of an accident per check what it was on a 1024x768 screen
/// when `area_scale` times as many intersections are visible: `p' = 1 - (1 - p)^(1 / scale)`; `p` unchanged for
/// `area_scale <= 1`, `p <= 0` and `p >= 1`. The power is the `x86_64` libm's `powf`, so the bits are the same on
/// every host.
fn scale_accident_probability(p: f32, area_scale: f32) -> f32 {
    if area_scale <= 1.0 || p <= 0.0 || p >= 1.0 {
        return p;
    }
    1.0 - framework::x86_libm::powf(1.0 - p, 1.0 / area_scale)
}

// --- The rules and the handler a mod may use ---

/// West and east starts end west or east, north and south starts end north or south.
pub(crate) fn split_edge_rules() -> RuleSet {
    RuleSet { neighbor_commute_edges: [0b0101, 0b1010, 0b0101, 0b1010], ..RuleSet::default() }
}

/// The road types plus train, freight train, light rail and monorail are checked against previous connections.
pub(crate) fn rail_prior_rules() -> RuleSet {
    RuleSet { path_prior_check_travel_types: 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8, ..RuleSet::default() }
}

/// Each wealth reads its own trip capacity.
pub(crate) fn own_wealth_rules() -> RuleSet {
    RuleSet { trip_capacity_wealth_source: [0, 1, 2], ..RuleSet::default() }
}

/// Carpool Incentive falls back to [`FALLBACK_TRAVEL_STRATEGY`] and cuts no car volume.
pub(crate) fn carpool_fallback_rules() -> RuleSet {
    RuleSet {
        ordinance_travel_strategy_fallback: vec![OrdinanceTravelFallback {
            ordinance: ORDINANCE_CARPOOL_INCENTIVE,
            strategy: FALLBACK_TRAVEL_STRATEGY,
        }],
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut {
            ordinance: ORDINANCE_CARPOOL_INCENTIVE,
            applies: false,
        }),
        ..RuleSet::default()
    }
}

/// The Opera House's shipped school capacity reads as [`OPERA_HOUSE_READ_AS`].
pub(crate) fn opera_capacity_rules() -> RuleSet {
    RuleSet {
        property_read_overrides: vec![PropertyReadOverride {
            building_type: OPERA_HOUSE_BUILDING_TYPE,
            property: PROP_SCHOOL_CAPACITY,
            when_value: OPERA_HOUSE_SHIPPED_CAPACITY,
            read_as: OPERA_HOUSE_READ_AS,
        }],
        ..RuleSet::default()
    }
}

/// The seaport trip factors swapped.
pub(crate) fn swapped_seaport_rules() -> RuleSet {
    RuleSet { seaport_trip_factor_order: [1, 0], ..RuleSet::default() }
}

/// Every active style.
pub(crate) fn active_styles_rules() -> RuleSet {
    RuleSet { building_style_check: StyleCheck::ActiveStyles, ..RuleSet::default() }
}

/// No stub connects on its own.
pub(crate) fn no_stub_rules() -> RuleSet {
    RuleSet { auto_connect_stub_networks: 0, ..RuleSet::default() }
}

/// The original's tunnel networks followed by Dirt Road, Street and Light Rail.
pub(crate) fn extra_tunnel_rules() -> RuleSet {
    RuleSet { tunnel_routed_network_types: vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8], ..RuleSet::default() }
}

/// Dirt Road gives lot access and may be faced.
pub(crate) fn dirt_road_lot_rules() -> RuleSet {
    RuleSet {
        lot_road_access_networks: 0x449 | 1 << 11,
        lot_facing_networks: LotFacingNetworks { mask: 0x449 | 1 << 11, low_priority: 0x408 | 1 << 11 },
        ..RuleSet::default()
    }
}

/// Light Rail on Road, Street and Avenue, Monorail on Rail.
pub(crate) fn dual_transit_rules() -> RuleSet {
    RuleSet {
        transit_network_types: [3 | 16, 4 | 32, 2, 3 | 16, 0, 0, 3 | 16, 8, 16, 32, 3, 3, 2],
        ..RuleSet::default()
    }
}

/// The `av-sim` decision sites [`test_rule_decider`] answers.
pub(crate) const RULE_TEST_SITES: u64 = Site::PortStageSwap.bit()
    | Site::GrowthSideBonus.bit()
    | Site::PriorRebuildCell.bit()
    | Site::AccidentFirstCheck.bit()
    | Site::AccidentProbability.bit()
    | Site::GrowthReplaceOccupied.bit();

/// A decision handler that moves every `av-sim` site off the original's answer, from the arguments and the
/// original's answer only: a stage swap retires, any side weight gives the side bonus, a tunnel cell is not rebuilt,
/// a lot is not replaced by a configuration that drops an occupant's wealth, the first accident check only arms,
/// and accident probabilities are normalised to a 1024x768 viewport.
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
            let scaled = scale_accident_probability(float(args[0]), viewport_accident_scale(width, height));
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

// --- The resolvers: the original, and the rule a mod sets ---

/// Behaviour: with the original rules every resolver answers the original game, and every unsubscribed decision
/// site the original's answer. Why: no mod running must be the original game, bit for bit.
#[test]
fn original_rules_are_the_original_game() {
    let r = RuleSet::default();
    assert_eq!(extension::neighbor_commute_edges(&r), [0b1111; 4]);
    assert_eq!(PriorPolicy::resolve(&r), PriorPolicy::ORIGINAL);
    assert_eq!(extension::ordinance_travel_fallback(&r, ORDINANCE_CARPOOL_INCENTIVE), None);
    assert!(extension::carpool_cuts_car_volume(&r));
    assert_eq!(extension::trip_capacity_wealth_source(&r), [0, 0, 0]);
    let opera = (OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY);
    assert_eq!(extension::read_property(&r, opera.0, opera.1, opera.2), 1200);
    assert!(!extension::property_reads_overridden(&r));
    assert_eq!(extension::seaport_trip_factor_order(&r), [0, 1]);
    assert_eq!(extension::building_style_check(&r), StyleCheck::CurrentStyle);
    assert_eq!(extension::auto_connect_stub_networks(&r), 0xc09);
    assert_eq!(extension::tunnel_routed_network_types(&r), [2, 6, 0, 1, 10, 12, 9]);
    assert_eq!(extension::lot_road_access_networks(&r), 0x449);
    assert_eq!(extension::lot_facing_networks(&r), LotFacingNetworks { mask: 0x449, low_priority: 0x408 });
    assert_eq!(extension::transit_network_types(&r), K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE);
    // Unsubscribed decision sites: the original's answers.
    assert!(!extension::port_stage_swap_retires(1, 2, 3));
    assert!(!extension::growth_side_bonus(2, 0.0, 1.0, 1.0));
    assert!(extension::growth_side_bonus(1, 1.0, 0.0, 0.0));
    assert!(extension::growth_replace_occupied(0b0010, || 0b0100));
    assert!(extension::prior_rebuild_tunnel_cell(5, 5, 7));
    assert!(!extension::accident_first_check_arms(|| panic!("the viewport is read only when a mod answers")));
    assert_eq!(extension::accident_probability(0.5, 0, 0).to_bits(), 0.5f32.to_bits());
}

/// Behaviour: each rule drives its resolver: a rule moved off the original gives exactly its own value (pinned),
/// and a second value of the same rule gives that one. Why: rules are parameters; the engine holds no preset of
/// any of them.
#[test]
fn each_rule_drives_its_resolver() {
    let original = RuleSet::default();
    let rows: [(RuleSet, fn(&RuleSet) -> String, &str); 11] = [
        (
            carpool_fallback_rules(),
            |r| {
                let fallback = extension::ordinance_travel_fallback(r, ORDINANCE_CARPOOL_INCENTIVE);
                let other = extension::ordinance_travel_fallback(r, 0xa2bf_1de6);
                format!("{fallback:?} {other:?} {}", extension::carpool_cuts_car_volume(r))
            },
            "Some([5, -5, 0, 5, 0, -5, 5, -5, 0]) None false",
        ),
        (own_wealth_rules(), |r| format!("{:?}", extension::trip_capacity_wealth_source(r)), "[0, 1, 2]"),
        (
            opera_capacity_rules(),
            |r| {
                let read = |ty, prop, value| extension::read_property(r, ty, prop, value);
                format!(
                    "{} {} {} {} {}",
                    read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY),
                    read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, 1300),
                    read(OPERA_HOUSE_BUILDING_TYPE + 1, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY),
                    read(OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY + 1, OPERA_HOUSE_SHIPPED_CAPACITY),
                    extension::property_reads_overridden(r),
                )
            },
            "25000 1300 1200 1200 true",
        ),
        (swapped_seaport_rules(), |r| format!("{:?}", extension::seaport_trip_factor_order(r)), "[1, 0]"),
        (active_styles_rules(), |r| format!("{:?}", extension::building_style_check(r)), "ActiveStyles"),
        (no_stub_rules(), |r| format!("{}", extension::auto_connect_stub_networks(r)), "0"),
        (
            extra_tunnel_rules(),
            |r| format!("{:?}", extension::tunnel_routed_network_types(r)),
            "[2, 6, 0, 1, 10, 12, 9, 11, 3, 8]",
        ),
        (dirt_road_lot_rules(), |r| format!("{}", extension::lot_road_access_networks(r)), "3145"),
        (
            dirt_road_lot_rules(),
            |r| format!("{:?}", extension::lot_facing_networks(r)),
            "LotFacingNetworks { mask: 3145, low_priority: 3080 }",
        ),
        (
            dual_transit_rules(),
            |r| format!("{:?}", extension::transit_network_types(r)),
            "[19, 36, 2, 19, 0, 0, 19, 8, 16, 32, 3, 3, 2]",
        ),
        (
            dual_transit_rules(),
            |r| {
                let transit = extension::transit_network_types(r);
                format!("{:?}", (0..6).map(|m| extension::transit_mode_networks(r, &transit, m)).collect::<Vec<_>>())
            },
            "[3145, 7245, 2, 128, 329, 514]",
        ),
    ];
    for (index, (rule, answer, pinned)) in rows.iter().enumerate() {
        assert_ne!(answer(&original), *pinned, "row {index}: the rule moves the answer off the original");
        assert_eq!(answer(rule), *pinned, "row {index}: the rule's own value");
    }

    // A second value of each rule.
    let edges = RuleSet { neighbor_commute_edges: [0b0001, 0b1111, 0b1111, 0b1111], ..RuleSet::default() };
    assert_eq!(extension::neighbor_commute_edges(&edges), [0b0001, 0b1111, 0b1111, 0b1111]);
    let prior = RuleSet { path_prior_check_travel_types: 0x1e, ..RuleSet::default() };
    assert_eq!(PriorPolicy::resolve(&prior).checked, 0x1e);
    let cut = RuleSet {
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut { ordinance: ORDINANCE_CARPOOL_INCENTIVE, applies: true }),
        ..RuleSet::default()
    };
    assert!(extension::carpool_cuts_car_volume(&cut));
    let other_cut = RuleSet {
        ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut { ordinance: 0xa2bf_1de6, applies: false }),
        ..RuleSet::default()
    };
    assert!(extension::carpool_cuts_car_volume(&other_cut), "another ordinance: the original's cut");
    let fallback = RuleSet {
        ordinance_travel_strategy_fallback: vec![OrdinanceTravelFallback { ordinance: 7, strategy: [1; 9] }],
        ..RuleSet::default()
    };
    assert_eq!(extension::ordinance_travel_fallback(&fallback, 7), Some([1; 9]));
    assert_eq!(extension::ordinance_travel_fallback(&fallback, ORDINANCE_CARPOOL_INCENTIVE), None);
    let wealth = RuleSet { trip_capacity_wealth_source: [2, 2, 2], ..RuleSet::default() };
    assert_eq!(extension::trip_capacity_wealth_source(&wealth), [2, 2, 2]);
    let order = RuleSet { seaport_trip_factor_order: [1, 1], ..RuleSet::default() };
    assert_eq!(extension::seaport_trip_factor_order(&order), [1, 1]);
    let stubs = RuleSet { auto_connect_stub_networks: 1 << 3, ..RuleSet::default() };
    assert_eq!(extension::auto_connect_stub_networks(&stubs), 1 << 3);
    let tunnels = RuleSet { tunnel_routed_network_types: vec![9], ..RuleSet::default() };
    assert_eq!(extension::tunnel_routed_network_types(&tunnels), [9]);
    let access = RuleSet { lot_road_access_networks: 0x1, ..RuleSet::default() };
    assert_eq!(extension::lot_road_access_networks(&access), 0x1);
    let facing = RuleSet { lot_facing_networks: LotFacingNetworks { mask: 1, low_priority: 0 }, ..RuleSet::default() };
    assert_eq!(extension::lot_facing_networks(&facing), LotFacingNetworks { mask: 1, low_priority: 0 });
    let transit = RuleSet { transit_network_types: [1; 13], ..RuleSet::default() };
    assert_eq!(extension::transit_network_types(&transit), [1; 13]);
    let reads = RuleSet {
        property_read_overrides: vec![PropertyReadOverride {
            building_type: 1,
            property: 2,
            when_value: 3,
            read_as: 4,
        }],
        ..RuleSet::default()
    };
    assert!(extension::property_reads_overridden(&reads));
    assert_eq!(extension::read_property(&reads, 1, 2, 3), 4);
    let opera = (OPERA_HOUSE_BUILDING_TYPE, PROP_SCHOOL_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY);
    assert_eq!(extension::read_property(&reads, opera.0, opera.1, opera.2), 1200, "only the mod's own entries");
}

/// Behaviour: a travel type whose networks a rule replaces moves its transit mode's networks; with no such rule
/// the mode's networks are those of the transit table. Why: the rule `travel_type_network_flags`.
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
    let dual = dual_transit_rules().transit_network_types;
    assert_eq!(extension::transit_mode_networks(&original, &dual, 4), 1 << 0 | 1 << 3 | 1 << 6 | 1 << 8);
}

/// The answers of the `av-sim` decision sites over a fixed set of arguments: the yes/no sites as 0/1, then for each
/// viewport the accident probabilities as bits.
fn decision_answers() -> (Vec<u32>, Vec<[u32; 5]>) {
    let weights = [(1, 1.0, 0.5, 0.5), (2, 0.0, 0.5, 1.0), (3, 0.0, 0.0, 0.0), (2, 0.0, 0.0, 2.0)];
    let wealth_cases = [(0b0010u32, 0b0010u32), (0b0010, 0b0100), (0b0110, 0b0110), (0b0110, 0b0010), (0, 0)];
    let viewports = [(1024, 768), (2560, 1440), (5120, 2880), (800, 600)];
    let probabilities = [0.0f32, 0.001, 0.05, 0.5, 1.0];
    let mut flags = vec![u32::from(extension::port_stage_swap_retires(0x1234, 0x5678, 2))];
    flags.extend(weights.map(|(t, a, b, c)| u32::from(extension::growth_side_bonus(t, a, b, c))));
    flags.extend(
        wealth_cases.map(|(occupied, taken)| u32::from(extension::growth_replace_occupied(occupied, || taken))),
    );
    flags.push(u32::from(extension::accident_first_check_arms(|| (1920, 1080))));
    let chances = viewports.map(|(w, h)| probabilities.map(|p| extension::accident_probability(p, w, h).to_bits()));
    (flags, chances.to_vec())
}

/// The yes/no answers of [`decision_answers`] with no mod, and with every site answered by [`original_decider`].
const ORIGINAL_FLAGS: [u32; 11] = [0, 1, 0, 0, 0, 1, 1, 1, 1, 1, 0];
/// The yes/no answers of [`decision_answers`] with every site answered by [`test_rule_decider`].
const DECIDER_FLAGS: [u32; 11] = [1, 1, 1, 0, 1, 1, 0, 1, 0, 1, 1];
/// The probabilities 0, 0.001, 0.05, 0.5 and 1 as bits: every viewport's with no mod.
const ORIGINAL_CHANCES: [u32; 5] = [0, 981_668_463, 1_028_443_341, 1_056_964_608, 1_065_353_216];
/// The probabilities [`test_rule_decider`] gives per viewport (1024x768 and 800x600 keep the original's).
const DECIDER_CHANCES: [[u32; 5]; 4] = [
    ORIGINAL_CHANCES,
    [0, 962_580_480, 1_009_929_792, 1_041_023_432, 1_065_353_216],
    [0, 945_799_168, 993_200_640, 1_024_763_872, 1_065_353_216],
    ORIGINAL_CHANCES,
];

/// Behaviour: each decision site follows its handler: a handler moving every site gives its pinned answers, a
/// handler that leaves every answer gives the original's, and with no handler the sites answer the original's.
/// Why: the decision sites have no fallback of their own; only a subscribed mod moves them.
#[test]
fn each_decision_site_follows_its_handler() {
    let original = (ORIGINAL_FLAGS.to_vec(), vec![ORIGINAL_CHANCES; 4]);
    assert_eq!(decision_answers(), original, "unsubscribed: the original game");
    assert!(extension::prior_rebuild_tunnel_cell(5, 5, 7), "unsubscribed: rebuilt");
    {
        let _mod = test_support::decider(test_rule_decider, RULE_TEST_SITES);
        assert_eq!(decision_answers(), (DECIDER_FLAGS.to_vec(), DECIDER_CHANCES.to_vec()), "a mod moving every site");
        assert!(!extension::prior_rebuild_tunnel_cell(5, 5, 7), "a mod keeps the tunnel cell");
    }
    let _leave = test_support::decider(original_decider, RULE_TEST_SITES);
    assert_eq!(decision_answers(), original, "a mod that leaves every answer");
    assert!(extension::prior_rebuild_tunnel_cell(5, 5, 7), "a mod that leaves the answer: rebuilt");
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
    let _ = extension::port_stage_swap_retires(0x1234, 0x5678, 2);
    let _ = extension::growth_side_bonus(2, 0.0, 0.5, 1.0);
    let _ = extension::growth_replace_occupied(0b0110, || 0b0010);
    let _ = extension::growth_replace_occupied(0, || unreachable!("no occupant, no question"));
    let _ = extension::prior_rebuild_tunnel_cell(-3, 9, 8);
    let _ = extension::accident_first_check_arms(|| (800, 600));
    let _ = extension::accident_probability(0.25, 800, 600);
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
    let resolve = |rules: &RuleSet| TrafficRules::resolve(rules, PriorPolicy::resolve(rules));
    let original = resolve(&RuleSet::default());
    assert_eq!(original, TrafficRules::default());
    assert_eq!(
        original,
        TrafficRules {
            neighbor_commute_edges: [0b1111; 4],
            prior: PriorPolicy::ORIGINAL,
            carpool_cuts_car_volume: true
        }
    );
    let mut rules = split_edge_rules();
    rules.path_prior_check_travel_types = rail_prior_rules().path_prior_check_travel_types;
    rules.ordinance_car_volume_cut = carpool_fallback_rules().ordinance_car_volume_cut;
    assert_ne!(resolve(&rules), original);
    for one in [split_edge_rules(), rail_prior_rules(), carpool_fallback_rules()] {
        assert_ne!(resolve(&one), original, "each rule alone moves its value");
    }
}

/// Behaviour: the split edge matrix blocks exactly the corner pairs (a west or east start ending north or south of
/// the map, and the other way round), for every start edge and every cell around a small map; the original matrix
/// blocks none. Why: `edge_pair_allowed` reads the matrix per start edge and destination edge.
#[test]
fn split_edge_matrix_blocks_the_corner_pairs() {
    const CX: i32 = 6;
    const CZ: i32 = 5;
    let starts = [(-1, 1, -1, 1), (CX, 1, CX, 1), (2, -1, 2, -1), (2, CZ, 2, CZ), (2, 2, 3, 3), (-1, -1, -1, -1)];
    let matrix = extension::neighbor_commute_edges(&split_edge_rules());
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

// --- The accident normalisation fixture of [`test_rule_decider`] ---

/// Behaviour: the scale is the viewport's pixel count over 1024x768, never below 1. Why: at a given zoom a pixel
/// covers the same ground, so the intersections an accident check sees grow with it.
#[test]
fn viewport_scale_counts_classic_screens() {
    assert_eq!(viewport_accident_scale(1024, 768), 1.0);
    assert!((viewport_accident_scale(2056, 1329) - 3.474_457).abs() < 1e-4);
    assert_eq!(viewport_accident_scale(3840, 2160), 10.546_875);
    assert_eq!(viewport_accident_scale(800, 600), 1.0, "a smaller screen keeps the original's rate");
    assert_eq!(viewport_accident_scale(0, 768), 1.0);
    assert_eq!(viewport_accident_scale(1024, -1), 1.0);
}

/// Behaviour: the scaled probability keeps `1 - (1 - p)^N`, the chance of an accident among the N intersections of
/// a 1024x768 screen, for the `scale * N` intersections of a larger one; probabilities the scale cannot change come
/// back as they are.
#[test]
fn scaled_probability_keeps_the_classic_aggregate_frequency() {
    const CLASSIC_N: f64 = 40.0;
    for (w, h) in [(1024, 768), (2056, 1329), (3840, 2160)] {
        let scale = viewport_accident_scale(w, h);
        for p in [0.001f32, 0.01, 0.05, 0.2, 0.5] {
            let scaled = scale_accident_probability(p, scale);
            let classic = 1.0 - (1.0 - f64::from(p)).powf(CLASSIC_N);
            let modern = 1.0 - (1.0 - f64::from(scaled)).powf(f64::from(scale) * CLASSIC_N);
            assert!((classic - modern).abs() < 1e-4, "{w}x{h} p={p}: classic {classic}, modern {modern}");
            assert!(scaled <= p);
        }
    }
    for (p, scale) in [(0.3, 1.0), (0.3, 0.5), (0.0, 4.0), (-0.5, 4.0), (1.0, 4.0), (1.5, 4.0)] {
        assert_eq!(scale_accident_probability(p, scale).to_bits(), p.to_bits(), "p={p} scale={scale}");
    }
}
