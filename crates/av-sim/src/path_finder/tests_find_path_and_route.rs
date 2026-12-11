//! Runs the path search and compressed-route step on a real path finder through the test script, then runs the same steps on the Rust side to compare results.
//! The simulator is a byte buffer holding only the fields the search reads: cell records, the network-info lists walked by the network lookup, grid stubs whose slot yields a zeroed vector-of-vectors (no switches, no traffic), a few other fields, and empty tunnel and ferry maps.
//! The start is west of the map, taken from the start-node ring with no lot manager; kind 3.
use super::*;
use crate::thread_state::THREAD_STATE;
use std::fmt::Write as _;

const CX: i32 = 6;
const CZ: i32 = 5;

fn road(x: i32, z: i32) -> bool {
    z == 2 || x == 3
}
/// (net, kind, f0, f8) of the cell, at most one.
fn info(x: i32, z: i32, net: u32) -> Option<PathFinderNetworkInfo> {
    if net == 1 && road(x, z) {
        return Some(PathFinderNetworkInfo {
            congestion_scale: 1.0,
            kind: ((x + z) % 2).trunc::<u8>(),
            extra_step_cost: 0.25,
        });
    }
    if net == 0 && (x, z) == (4, 1) {
        return Some(PathFinderNetworkInfo { congestion_scale: 1.0, kind: 0, extra_step_cost: 0.5 });
    }
    None
}
/// The 23 u16 words of a cell record and its flag byte.
fn record(x: i32, z: i32) -> ([u16; 22], u8) {
    let mut w = [0u16; 22];
    if road(x, z) {
        w[1] = 0xffff;
        w[10] = if (x, z) == (3, 1) { 0xf0ff } else { 0xffff };
        for e in 0..4 {
            w[18 + e] = if (x, z) == (3, 2) { 0x7777 } else { 0xffff };
        }
    }
    if (x, z) == (4, 1) {
        w[9] = 0xffff;
    }
    let f = match (x, z) {
        (1, 2) => 1,
        (2, 2) => 2,
        (4, 2) => 4,
        _ => 0,
    };
    (w, f)
}
const COSTS: [f32; 9] = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 0.75, 4.0, 4.5];
const SPEED: [[f32; 2]; 2] = [[1.25, 1.25], [2.0, 3.5]];

struct Sim;
impl PathFinderTrafficSim for Sim {
    unused_sim_methods!(
        get_max_trip_capacity get_used_trip_capacity get_neighbor_pool_property_holder
        get_traffic_neighbor_connection set_destination_flags set_destination_count neighbor_connections
        add_transit_switch_traffic network_traffic_enabled set_network_traffic with_edge_density
        travel_type_cost trip_cost_total set_trip_cost_total transit_switch_entry_cost
        get_neighbor_connection_inner_cell rail_prior_word
    );
    fn destination_count(&self, _kind: usize) -> u32 {
        unreachable!()
    }
    fn destination_flags(&self, _xi: usize, _zi: usize) -> u8 {
        unreachable!()
    }
    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        record((cell >> 8).trunc::<i32>(), (cell & 0xff).trunc::<i32>()).0[word]
    }
    fn cell_flags(&self, cell: usize) -> u8 {
        record((cell >> 8).trunc::<i32>(), (cell & 0xff).trunc::<i32>()).1
    }
    fn trip_scale_for_display(&self) -> f32 {
        unreachable!()
    }
    fn get_network_info(&self, net: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        if x < 0 || z < 0 || x >= CX || z >= CZ {
            return None;
        }
        info(x, z, net)
    }
    fn default_starting_costs(&self) -> [f32; 9] {
        COSTS
    }
    fn start_ring_count(&self) -> u32 {
        1
    }
    fn transit_switch_at(&self, _x: i32, _z: i32) -> u32 {
        0
    }
    fn network_traffic(&self, _n: u32, _x: i32, _z: i32) -> f32 {
        0.0
    }
    fn f96c(&self) -> u32 {
        2
    }
    fn travel_type_ends_in_cell(&self, t: usize) -> bool {
        t == 1
    }
    fn path_heuristic_weight(&self) -> f32 {
        0.75
    }
    fn tunnel_at(&self, _key: u32) -> Option<crate::traffic_simulator::TunnelInfo> {
        None
    }
    fn ferry_terminal_at(&self, _key: u32) -> Option<PathFerryTerminal> {
        None
    }
}

/// (end rect, `TripSettings`, route, trip length) per `FindPath` call.
const CASES: &[([i32; 4], u32, bool, f32)] = &[
    ([5, 2, 5, 2], 0, false, 100.0),
    ([5, 4, 5, 4], 2, true, 100.0),
    ([3, 0, 3, 0], 0, false, 100.0),
    ([5, 2, 5, 2], 0, false, 3.0),
];

fn port() -> String {
    let mut o = String::new();
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    THREAD_STATE.with(|tls| {
        let m = &tls.inverse_maximum_speed;
        let mut m = m.borrow_mut();
        for (t, row) in SPEED.iter().enumerate() {
            m[t][..2].copy_from_slice(row);
        }
    });
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(&sim));
    s.init_tables(CX, CZ);
    s.travel_types = 3;
    s.travel_types_2 = 2;
    s.trip_destination_filter = PathFinder_TripDestinationFilter(3);
    s.start_rect = GridRect { x1: -1, y1: 2, x2: -1, y2: 2 };
    let j = |v: &[String]| v.join(" ");
    for (i, (r, fl, route, len)) in CASES.iter().enumerate() {
        s.end_rect = GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] };
        s.flags = *fl;
        s.max_trip_length = *len;
        s.route = if *route { Some(VecDeque::new()) } else { None };
        let v = s.find_path();
        let _ = write!(
            o,
            "fp{i} {v}\nend {} {}\nlen {}\narr {}\n",
            s.end_cell_x,
            s.end_cell_z,
            s.max_trip_length.to_bits(),
            s.traffic_arrived.cast_unsigned()
        );
        let _ = write!(
            o,
            "f112 {} {}\nf116 {}\nover {}\ndropped {}\nopen {}\n",
            s.transfer_cell_x,
            s.transfer_cell_z,
            s.transfer_edge,
            j(&s.over_length.map(|c| c.to_string())),
            s.dropped_types,
            s.queue.count
        );
        let g = s.goal_rect;
        let e = s.excluded_rect;
        let _ = write!(
            o,
            "weight {}\ngoalrect {} {} {} {}\nexcl {} {} {} {}\nmaxc {}\n",
            s.heuristic_weight.to_bits(),
            g.x1,
            g.y1,
            g.x2,
            g.y2,
            e.x1,
            e.y1,
            e.x2,
            e.y2,
            j(&s.max_costs.map(|c| c.to_bits().to_string()))
        );
        let (mut route_v, mut types) = (Vec::new(), 0u32);
        s.get_compressed_route(&mut route_v, &mut types);
        let mut b = [0u8; 64];
        b[..route_v.len()].copy_from_slice(&route_v);
        let _ = write!(o, "route {}\ntypes {types}\n", j(&b.map(|c| c.to_string())));
    }
    o
}

/// The commute hook (docs/ARCHITECTURE.md, "Mods"): a mod that watches the trips changes nothing
/// of the searches (the same output as without mods), and gets one trip per finished `FindPath`, in
/// order, the found ones with their route from the origin.
#[test]
fn commute_trip_hook_watches_without_changing_the_searches() {
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
    use avenue_mod_api::{
        API, CellXZ, CommuteTripEvent, Date, Hook, Hooks, Money, NativeMod, ObjRef, Registrar, SimHost, ZoneType,
    };
    use std::sync::Mutex;

    type Seen = Mutex<Vec<(bool, usize, Option<CellXZ>)>>;
    static SEEN: Seen = Mutex::new(Vec::new());
    struct Trips;
    impl Hooks for Trips {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CommuteTrip);
        }
        fn commute_trip(&self, _host: &mut dyn SimHost, t: &mut CommuteTripEvent) {
            assert!(!t.found || t.route.first() == Some(&t.origin) && t.route.last() == Some(&t.destination));
            SEEN.lock().unwrap().push((t.found, t.route.len(), t.route.first().copied()));
        }
    }
    struct World;
    impl WorldView for World {
        fn date(&self) -> Date {
            Date::default()
        }
        fn funds(&self) -> Money {
            Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (64, 64)
        }
        fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
            None
        }
        fn saved_id(&self, _object: ObjRef) -> Option<u64> {
            None
        }
    }
    const MANIFEST: &str = "id = \"watch\"\nname = \"watch\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"traffic\"]\n[native]\nbuild = \"test\"\n";
    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Trips) } }
    }

    av_mods::site::uninstall();
    SEEN.lock().unwrap().clear();
    let plain = port();
    let dir = tempfile::tempdir().unwrap();
    let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).unwrap();
    std::fs::create_dir_all(&paths.settings_dir).unwrap();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("watch").unwrap(), true);
    choices.set_trusted("watch@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { manifest: MANIFEST, entry, locales: &[] }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(av_mods::site::Session { mods, world: Box::new(World) });
    let watched = port();
    av_mods::site::uninstall();
    assert_eq!(plain, watched);
    let results: Vec<i32> = plain
        .lines()
        .filter_map(|l| l.strip_prefix("fp"))
        .map(|l| l.split(' ').nth(1).unwrap().parse().unwrap())
        .collect();
    let seen = SEEN.lock().unwrap();
    assert_eq!(seen.len(), results.iter().filter(|r| **r != 2).count(), "{results:?} {seen:?}");
    for ((found, len, _), r) in seen.iter().zip(results.iter().filter(|r| **r != 2)) {
        assert_eq!(*found, *r == 1);
        assert_eq!(*len > 0, *found);
    }
    assert!(seen.iter().any(|t| t.0), "a found trip in the cases");
}

/// Runs the first case's search (end cell (5, 2), no flags, trip length 100) with the given work
/// time, on the virtual clock inside a step so every clock read moves it by `READ_NS`. Returns
/// `FindPath`'s result and the resume flag.
fn search_with_work_time(max_work_time: u32) -> (i32, u8) {
    framework::clock::install_virtual(1000);
    let r = {
        let _step = framework::clock::begin_step();
        let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
        THREAD_STATE.with(|tls| {
            let mut m = tls.inverse_maximum_speed.borrow_mut();
            for (t, row) in SPEED.iter().enumerate() {
                m[t][..2].copy_from_slice(row);
            }
            tls.timer_history_path_finder.set([0x400, 0]);
        });
        let mut s = PathFinderState::new();
        s.world.set_sim(Rc::downgrade(&sim));
        s.init_tables(CX, CZ);
        s.travel_types = 3;
        s.travel_types_2 = 2;
        s.trip_destination_filter = PathFinder_TripDestinationFilter(3);
        s.start_rect = GridRect { x1: -1, y1: 2, x2: -1, y2: 2 };
        s.end_rect = GridRect { x1: 5, y1: 2, x2: 5, y2: 2 };
        s.max_trip_length = 100.0;
        s.max_work_time = max_work_time;
        let v = s.find_path();
        (v, s.resume_search)
    };
    framework::clock::uninstall_virtual();
    r
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), a search with a
/// work time of 4 gets a budget of 4 clock units, so the first timer check (after the first popped
/// node, the history step being 0x400) finds the time up: the search returns 2 and asks to resume.
/// Why: `PathFinder::FindPath` builds its inline dynamic limit timer with a deadline of
/// `mach_absolute_time() + (float)max_work_time * LimitTimer::sMillisecsToCyclesCoeff`, the
/// process-wide coefficient that starts at 1.0f and is only rewritten by the simulator's calibration.
#[test]
fn work_time_budget_uses_the_limit_timer_coefficient() {
    ::av_lib::limit_timer::reset_limit_timer_coeffs();
    assert_eq!(search_with_work_time(4), (2, 1));
    // Without a work time the timer is never checked and the search ends.
    assert_ne!(search_with_work_time(0).0, 2);
}
