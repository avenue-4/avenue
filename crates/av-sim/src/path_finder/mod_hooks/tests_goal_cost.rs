//! The `TripGoalCost` site inside the real path search: `find_path` on a small fake city (a road row from the west
//! edge to the east one), with and without a native traffic mod on the site. The answer must become the trip length
//! the search keeps (`max_trip_length`, what the trip planner then compares and stores).

use std::sync::{Mutex, MutexGuard};

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{
    API, CellXZ, Date, Hook, Hooks, Money, NativeMod, ObjRef, Registrar, SimView, TripGoalCostEvent, ZoneType,
};
// The path finder's own names, which `unused_sim_methods!` writes its signatures in.
use crate::path_finder::*;
use crate::thread_state::THREAD_STATE;

/// The city: 6 by 5 cells, one road along row z = 2.
const CX: i32 = 6;
const CZ: i32 = 5;
const ROW: i32 = 2;

/// What the mod adds to the game's trip cost.
const MOD_EXTRA: f32 = 40.0;

/// The trips the mod was asked about: (origin, destination, route length, the game's cost).
static ASKED: Mutex<Vec<(CellXZ, CellXZ, usize, f32)>> = Mutex::new(Vec::new());
/// The site's session is per thread but whether a hook is wanted is process-wide: one test at a time.
static TURN: Mutex<()> = Mutex::new(());

fn asked() -> MutexGuard<'static, Vec<(CellXZ, CellXZ, usize, f32)>> {
    ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A traffic mod that prices every found trip at the game's cost plus [`MOD_EXTRA`].
#[derive(Default)]
struct Tolls;

impl Hooks for Tolls {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::TripGoalCost);
    }
    fn trip_goal_cost(&self, _view: &dyn SimView, e: &TripGoalCostEvent) -> Option<f32> {
        asked().push((e.origin, e.destination, e.route.len(), e.cost));
        Some(e.cost + MOD_EXTRA)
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
        (CX.cast_unsigned(), CZ.cast_unsigned())
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// The traffic simulator the search reads: road records on row [`ROW`], car speeds, no transit or ferry.
struct Sim;
impl PathFinderTrafficSim for Sim {
    unused_sim_methods!(
        get_max_trip_capacity get_used_trip_capacity get_neighbor_pool_property_holder
        get_traffic_neighbor_connection set_destination_flags set_destination_count neighbor_connections
        add_transit_switch_traffic network_traffic_enabled set_network_traffic with_edge_density
        travel_type_cost trip_cost_total set_trip_cost_total transit_switch_entry_cost
        get_neighbor_connection_inner_cell rail_prior_word destination_count destination_flags
        trip_scale_for_display
    );
    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        let z = (cell & 0xff).trunc::<i32>();
        // Word 1: the road network present; words 10 and 18..22: every edge open.
        if z == ROW && (word == 1 || word == 10 || (18..22).contains(&word)) { 0xffff } else { 0 }
    }
    fn cell_flags(&self, _cell: usize) -> u8 {
        0
    }
    fn get_network_info(&self, net: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        (net == 1 && (0..CX).contains(&x) && z == ROW).then_some(PathFinderNetworkInfo {
            congestion_scale: 1.0,
            kind: 0,
            extra_step_cost: 0.25,
        })
    }
    fn default_starting_costs(&self) -> [f32; 9] {
        [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 0.75, 4.0, 4.5]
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

/// One car trip from west of the map along the road to its east end: `find_path`'s result and the trip length it
/// keeps.
fn search() -> (i32, f32) {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    THREAD_STATE.with(|tls| {
        let mut m = tls.inverse_maximum_speed.borrow_mut();
        m[0][..2].copy_from_slice(&[1.25, 1.25]);
        m[1][..2].copy_from_slice(&[2.0, 3.5]);
    });
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(&sim));
    s.init_tables(CX, CZ);
    s.travel_types = 3;
    s.travel_types_2 = 2;
    s.trip_destination_filter = PathFinder_TripDestinationFilter(3);
    s.start_rect = GridRect { x1: -1, y1: ROW, x2: -1, y2: ROW };
    s.end_rect = GridRect { x1: CX - 1, y1: ROW, x2: CX - 1, y2: ROW };
    s.max_trip_length = 100.0;
    let result = s.find_path();
    (result, s.max_trip_length)
}

/// Runs `body` with [`Tolls`] loaded, enabled and trusted on this thread's site.
fn with_tolls(body: impl FnOnce()) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("tolls").expect("a valid id"), true);
    choices.set_trusted("tolls@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let manifest = "id = \"tolls\"\nname = \"tolls\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n\
                    capabilities = [\"traffic\"]\n[native]\nbuild = \"test\"\n";
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Tolls) } };
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { manifest, entry, locales: &[] }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    assert!(mods.is_running("tolls"), "{:?}", mods.problems());
    av_mods::site::install(av_mods::site::Session { mods, world: Box::new(World) });
    body();
    av_mods::site::uninstall();
}

/// Behaviour: with no mod the search finds the trip and keeps the game's cost as the trip length; with a mod pricing
/// the trip, the same search keeps the mod's answer (the game's cost plus [`MOD_EXTRA`]), and the mod was asked once
/// with the trip's origin and destination cells, its route and the game's cost.
/// Why: `TripGoalCost` is supported only if the mod's answer is the trip length the game's own path search keeps.
#[test]
fn a_goal_cost_answer_is_the_trip_length_the_search_keeps() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    av_mods::site::uninstall();
    let (result, plain) = search();
    assert_eq!(result, 1, "the trip is found");
    assert!(plain > 0.0, "the game's trip has a cost: {plain}");
    asked().clear();
    let mut priced = (0, 0.0);
    with_tolls(|| priced = search());
    assert_eq!(priced, (1, plain + MOD_EXTRA), "the mod's cost is the trip length");
    let asked = asked();
    assert_eq!(asked.len(), 1, "one found trip, one question");
    let (origin, destination, route, cost) = asked[0];
    assert_eq!((origin.z, destination.z), (ROW, ROW), "the trip runs along the road row");
    assert!(route >= 2, "the route runs along the road: {route} cells");
    assert_eq!(cost.to_bits(), plain.to_bits(), "the mod is asked with the game's cost");
}
