//! The hook sites beyond month and spawn: the answering sites hand back the mod's answer, the notice sites carry its
//! commands to the world in order, the draw sites append its cars, `frame` sends `CameraInput` with the world's pause
//! and screen, the city lifecycle sites notify and collect the records, and a command the world refuses lands in the
//! mod's log. The sites share one process-wide flag with `site.rs` and `live.rs`, so these tests hold its lock.

use std::cell::Cell;
use std::rc::Rc;

use av_mods::site::{self, Session};
use av_mods::{Disabled, Linked, ModStatus, Mods, Order, RunState, Timing, record_key};
use avenue_mod_api::{
    AnyAttachment, CarInstance, CellRect, CellXZ, Command, CommuteTripEvent, DrawHost, Edge, EdgeDensityEvent, Flow,
    Holder, Hook, Hooks, Money, MonthEvent, Registrar, ReleaseReason, Scope, SimHost, SimView, StorageCommand,
    TickEvent, TrafficDrawEvent, TrafficFrameEvent, TrafficNetworkEvent, TripGoalCostEvent, VehicleDespawnEvent,
    VehicleId, VehiclePathEvent, VehicleReleaseEvent,
};

use super::site::ONE_AT_A_TIME;
use super::support::{ALL_CAPABILITIES, Bare, Recorder, deposit, entry, load, native, note, take_journal};

/// The record type the probe keeps on the city.
struct Note;

impl AnyAttachment for Note {
    fn mod_id(&self) -> &'static str {
        "probe"
    }
    fn name(&self) -> &'static str {
        "note"
    }
}

static NOTE: Note = Note;

/// Answers every answering site with a fixed value, deposits a distinct amount on each notice, adds one car on each
/// draw, journals the camera input and the city lifecycle, and keeps a record on the city when it is saved.
#[derive(Default)]
struct Probe;

fn car(id: u32) -> CarInstance {
    CarInstance { id, x: 1.0, z: 2.0, lift: 0.0, heading: [1.0, 0.0], style: 0, parked: false, tint: 0 }
}

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [
            Hook::Tick,
            Hook::Month,
            Hook::VehiclePath,
            Hook::VehicleKeepAlive,
            Hook::VehicleDespawn,
            Hook::CommuteTrip,
            Hook::TripGoalCost,
            Hook::EdgeDensity,
            Hook::TrafficNetwork,
            Hook::TrafficFrame,
            Hook::TrafficDraw,
            Hook::CameraInput,
            Hook::CityOpened,
            Hook::CitySaving,
            Hook::CityClosed,
        ] {
            r.subscribe(hook);
        }
        r.attachment(&NOTE);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        host.command(deposit(1));
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(deposit(5));
    }
    fn vehicle_path(&self, _view: &dyn SimView, e: &VehiclePathEvent) -> Option<u32> {
        Some(e.path_type + 6)
    }
    fn vehicle_keep_alive(&self, _host: &mut dyn SimHost, e: &mut VehicleReleaseEvent) -> Flow {
        if e.reason == ReleaseReason::Recall { Flow::Cancel } else { Flow::Continue }
    }
    fn vehicle_despawn(&self, host: &mut dyn SimHost, _e: &mut VehicleDespawnEvent) {
        host.command(deposit(2));
    }
    fn commute_trip(&self, host: &mut dyn SimHost, _e: &mut CommuteTripEvent) {
        host.command(deposit(3));
    }
    fn trip_goal_cost(&self, _view: &dyn SimView, e: &TripGoalCostEvent) -> Option<f32> {
        Some(e.cost * 2.0)
    }
    fn edge_density(&self, _view: &dyn SimView, e: &EdgeDensityEvent) -> Option<f32> {
        (e.from != e.to).then_some(0.25)
    }
    fn traffic_network(&self, host: &mut dyn SimHost, _e: &mut TrafficNetworkEvent) {
        host.command(deposit(4));
    }
    fn traffic_frame(&self, host: &mut dyn DrawHost, _e: &TrafficFrameEvent) {
        host.car(&car(10));
    }
    fn traffic_draw(&self, host: &mut dyn DrawHost, _e: &TrafficDrawEvent) {
        host.car(&car(20));
    }
    fn camera_input(&self, _host: &mut dyn SimHost, e: &mut avenue_mod_api::CameraInputEvent) {
        note(format!("camera {} {} {}", e.seconds, e.paused, e.scope.name()));
    }
    fn city_opened(&self, _host: &mut dyn SimHost) {
        note("opened");
    }
    fn city_saving(&self, host: &mut dyn SimHost) {
        note("saving");
        host.command(Command::Storage(StorageCommand::SetAttachment {
            holder: Holder::City,
            name: "note".into(),
            bytes: vec![7, 7],
        }));
    }
    fn city_closed(&self, _host: &mut dyn SimHost) {
        note("closed");
    }
}

/// Panics on every path request.
#[derive(Default)]
struct Faulty;

impl Hooks for Faulty {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::VehiclePath);
    }
    fn vehicle_path(&self, _view: &dyn SimView, _e: &VehiclePathEvent) -> Option<u32> {
        note("faulty called");
        panic!("no path today");
    }
}

/// Listens to `Month` only.
#[derive(Default)]
struct MonthOnly;

impl Hooks for MonthOnly {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(deposit(9));
    }
}

fn probe_mods(dir: &std::path::Path) -> Mods {
    let linked = vec![Linked { locales: &[], manifest: native("probe", ALL_CAPABILITIES, ""), entry: entry::<Probe> }];
    load(dir, linked, &["probe"], Timing::Deterministic)
}

fn install(mods: Mods, world: Recorder) {
    site::install(Session { mods, world: Box::new(world) });
}

fn cell(x: i32, z: i32) -> CellXZ {
    CellXZ { x, z }
}

fn path_event() -> VehiclePathEvent {
    VehiclePathEvent { vehicle: VehicleId(1), cell: cell(3, 3), path_type: 1, entry: Edge::North, key: 0 }
}

fn release_event(reason: ReleaseReason) -> VehicleReleaseEvent {
    VehicleReleaseEvent { vehicle: VehicleId(1), cell: cell(3, 3), layer: 0, path_type: 1, reason }
}

fn despawn_event() -> VehicleDespawnEvent {
    VehicleDespawnEvent { vehicle: VehicleId(1), cell: cell(3, 3), path_type: 1, immediate: false }
}

fn commute_event() -> CommuteTripEvent {
    CommuteTripEvent {
        origin: cell(0, 0),
        destination: cell(4, 4),
        found: true,
        route: vec![cell(0, 0), cell(4, 4)],
        modes: vec![1],
        commuters: 2,
        cost: 3.0,
    }
}

fn goal_event() -> TripGoalCostEvent {
    TripGoalCostEvent {
        origin: cell(0, 0),
        destination: cell(1, 1),
        route: vec![],
        modes: vec![],
        commuters: 1,
        cost: 1.25,
    }
}

fn density_event(from: Edge, to: Edge) -> EdgeDensityEvent {
    EdgeDensityEvent { cell: cell(2, 2), from, to, travel: 1, both: false }
}

fn network_event() -> TrafficNetworkEvent {
    TrafficNetworkEvent { cells: (64, 64), tiles: vec![], connections: vec![] }
}

const VIEW: CellRect = CellRect { x0: 0, z0: 0, x1: 63, z1: 63 };

/// Behaviour: each answering site hands back what the mod answered for this very event (a path, a goal cost, an edge
/// density, a cancelled release), and its default when the mod answers nothing for it.
#[test]
fn the_answering_sites_return_the_mods_answer_for_the_event() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder::default());
    assert_eq!(site::vehicle_path(path_event), Some(7));
    assert_eq!(site::trip_goal_cost(goal_event), Some(2.5));
    assert_eq!(site::edge_density(|| density_event(Edge::West, Edge::East)), Some(0.25));
    assert_eq!(site::edge_density(|| density_event(Edge::West, Edge::West)), None, "no answer is the default");
    assert!(site::vehicle_keep_alive(|| release_event(ReleaseReason::Recall)));
    assert!(!site::vehicle_keep_alive(|| release_event(ReleaseReason::Lifespan)));
    site::uninstall();
}

/// Behaviour: the notice sites (tick, despawn, commute, network) reach the mod, and the commands it queued reach the
/// world in the order the sites ran, each with the mod that sent it.
#[test]
fn the_notice_sites_carry_the_mods_commands_to_the_world_in_order() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = Recorder::default();
    let applied = Rc::clone(&world.applied);
    install(probe_mods(dir.path()), world);
    site::tick(|| TickEvent { date: avenue_mod_api::Date::default(), speed: 1 }, 10.0);
    site::vehicle_despawn(despawn_event);
    site::commute_trip(commute_event);
    site::traffic_network(network_event);
    let seen: Vec<(String, Command)> = applied.borrow().clone();
    let expected: Vec<(String, Command)> = [1, 2, 3, 4].map(|n| ("probe".to_owned(), deposit(n))).into();
    assert_eq!(seen, expected);
    site::uninstall();
}

/// Behaviour: the draw sites append the mod's cars after the ones the caller already holds; the caller's cars stay
/// first and unchanged.
#[test]
fn the_draw_sites_append_the_mods_cars_after_the_callers() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder::default());
    let mut cars = vec![car(1)];
    site::traffic_frame(|| TrafficFrameEvent { seconds: 0.016, view: VIEW }, &mut cars);
    site::traffic_draw(|| TrafficDrawEvent { view: VIEW }, &mut cars);
    assert_eq!(cars.iter().map(|car| car.id).collect::<Vec<_>>(), [1, 10, 20]);
    site::uninstall();
}

/// Behaviour: a site whose hook no loaded mod wants answers its default and never builds the event, so a vanilla
/// path costs one flag test and a branch.
#[test]
fn a_site_whose_hook_no_mod_wants_never_builds_its_event() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked =
        vec![Linked { locales: &[], manifest: native("monthly", ALL_CAPABILITIES, ""), entry: entry::<MonthOnly> }];
    install(load(dir.path(), linked, &["monthly"], Timing::Deterministic), Recorder::default());
    assert!(site::active());
    let built = Cell::new(0);
    let count = || built.set(built.get() + 1);
    assert_eq!(
        site::vehicle_path(|| {
            count();
            path_event()
        }),
        None
    );
    assert!(!site::vehicle_keep_alive(|| {
        count();
        release_event(ReleaseReason::Recall)
    }));
    assert_eq!(
        site::trip_goal_cost(|| {
            count();
            goal_event()
        }),
        None
    );
    assert_eq!(
        site::edge_density(|| {
            count();
            density_event(Edge::West, Edge::East)
        }),
        None
    );
    site::vehicle_despawn(|| {
        count();
        despawn_event()
    });
    site::commute_trip(|| {
        count();
        commute_event()
    });
    site::traffic_network(|| {
        count();
        network_event()
    });
    let mut cars = Vec::new();
    site::traffic_frame(
        || {
            count();
            TrafficFrameEvent { seconds: 0.0, view: VIEW }
        },
        &mut cars,
    );
    site::traffic_draw(
        || {
            count();
            TrafficDrawEvent { view: VIEW }
        },
        &mut cars,
    );
    assert_eq!(built.get(), 0);
    assert!(cars.is_empty());
    site::uninstall();
}

/// Behaviour: `frame` sends `CameraInput` with the frame's seconds and the world's pause and screen, also while the
/// city is paused; when the world says the region screen, a mod that runs in the city view only is not called.
#[test]
fn frame_sends_camera_input_with_the_worlds_pause_and_screen() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder { paused: true, ..Recorder::default() });
    site::frame(0.5);
    assert_eq!(take_journal(), ["camera 0.5 true city"]);
    assert!(site::active());
    let session = site::uninstall().expect("the session");
    install(session.mods, Recorder { scope: Scope::Region, ..Recorder::default() });
    site::frame(0.25);
    assert!(take_journal().is_empty(), "a city-only mod gets no input on the region screen");
    assert_eq!(site::with_mods(|mods| mods.scope()), Some(Scope::Region));
    site::uninstall();
}

/// Behaviour: `enter_scope` moves the installed runtime to the screen; with no session it does nothing.
#[test]
fn enter_scope_moves_the_installed_runtime_and_is_a_no_op_without_one() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(site::uninstall().is_none());
    site::enter_scope(Scope::Region);
    assert!(site::with_mods(|mods| mods.scope()).is_none());
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder::default());
    assert_eq!(site::with_mods(|mods| mods.scope()), Some(Scope::City));
    site::enter_scope(Scope::Region);
    assert_eq!(site::with_mods(|mods| mods.scope()), Some(Scope::Region));
    site::enter_scope(Scope::City);
    assert_eq!(site::with_mods(|mods| mods.scope()), Some(Scope::City));
    site::uninstall();
}

/// Behaviour: the city lifecycle sites notify in the order the game calls them; saving collects the record the mod
/// wrote during `CitySaving` under its key; with no session, saving adds nothing to a vanilla save.
#[test]
fn the_city_lifecycle_sites_notify_in_order_and_saving_collects_the_mods_record() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    take_journal();
    assert!(site::city_saving().is_empty(), "no session: no byte added");
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder::default());
    site::city_opened(Vec::new());
    let records = site::city_saving();
    site::city_closed();
    assert_eq!(take_journal(), ["opened", "saving", "closed"]);
    let mine = records.iter().find(|record| record.key == record_key("probe")).expect("the probe's record");
    assert!(mine.bytes.windows(2).any(|pair| pair == [7, 7]), "the attachment bytes are in the record");
    site::uninstall();
}

/// Behaviour: a command the world refuses is not lost silently: the reason lands in the log of the mod that sent it.
#[test]
fn a_command_the_world_refuses_lands_in_the_mods_log() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder { refuse: Some("the treasury is closed"), ..Recorder::default() });
    site::month(|| MonthEvent { date: avenue_mod_api::Date::default() });
    let log = site::with_mods(|mods| mods.log_lines("probe").join("\n")).expect("a session");
    assert!(log.contains("a command was not carried out: the treasury is closed"), "{log}");
    site::uninstall();
}

/// Behaviour: a world that does not implement `apply_command` refuses every command as unsupported, and the mod's log
/// says so.
#[test]
fn a_world_without_apply_command_refuses_as_unsupported() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    site::install(Session { mods: probe_mods(dir.path()), world: Box::new(Bare) });
    site::month(|| MonthEvent { date: avenue_mod_api::Date::default() });
    let log = site::with_mods(|mods| mods.log_lines("probe").join("\n")).expect("a session");
    assert!(log.contains("a command was not carried out: unsupported"), "{log}");
    site::uninstall();
}

/// Behaviour: `with_session` lends the runtime and the world, and the orders the closure queued reach the world in
/// order once it returns; with no session it is `None` and runs nothing.
#[test]
fn with_session_lends_the_world_and_carries_out_the_queued_orders_in_order() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(site::with_session(|_, _, _| -> u8 { unreachable!("no session") }).is_none());
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = Recorder::default();
    let applied = Rc::clone(&world.applied);
    install(probe_mods(dir.path()), world);
    let funds = site::with_session(|mods, world, out| {
        assert!(mods.is_running("probe"));
        out.push(Order::new("probe", deposit(1)));
        out.push(Order::new("other", deposit(2)));
        assert!(applied.borrow().is_empty(), "nothing is applied while the closure runs");
        world.funds()
    });
    assert_eq!(funds, Some(Money(1_000)));
    let seen: Vec<(String, Command)> = applied.borrow().clone();
    assert_eq!(seen, [("probe".to_owned(), deposit(1)), ("other".to_owned(), deposit(2))]);
    site::uninstall();
}

/// Behaviour: a mod that panics in an answering site is switched off with the panic's message and the site answers
/// its default; the next call does not reach it again, and a mod after it is unaffected.
#[test]
fn a_mod_that_panics_at_a_site_is_switched_off_and_the_site_answers_its_default() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: native("faulty", ALL_CAPABILITIES, ""), entry: entry::<Faulty> },
        Linked { locales: &[], manifest: native("probe", ALL_CAPABILITIES, ""), entry: entry::<Probe> },
    ];
    install(load(dir.path(), linked, &["faulty", "probe"], Timing::Deterministic), Recorder::default());
    assert_eq!(site::vehicle_path(path_event), Some(7), "the probe answers after the faulty mod failed");
    assert_eq!(site::vehicle_path(path_event), Some(7));
    assert_eq!(take_journal(), ["faulty called"], "the switched-off mod is called once");
    let status =
        site::with_mods(|mods| mods.rows().into_iter().find(|row| row.id.as_str() == "faulty").map(|row| row.status));
    assert_eq!(
        status,
        Some(Some(ModStatus::Loaded(RunState::Disabled(Disabled::Panicked("no path today".to_owned())))))
    );
    site::uninstall();
}

/// Behaviour: the session is taken back once; a second `uninstall` finds nothing and the sites stay off.
#[test]
fn the_session_is_taken_back_once() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    install(probe_mods(dir.path()), Recorder::default());
    assert!(site::active());
    let session = site::uninstall().expect("the session");
    assert!(session.mods.is_running("probe"));
    assert!(site::uninstall().is_none());
    assert!(!site::active());
    assert_eq!(site::vehicle_path(path_event), None);
}
