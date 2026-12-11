//! B0444: the per-tick budget of the model background loader after a zoom change.
//! The retail tunables give `ThreadFunction` a window of 15000 µs up to progress 1.0 and 1000 µs from progress 1.5. `ProcessLoadedCells` gets 3000000 µs and 100 cells at progress 0. The renewal budget is 1, and a cell with occupants costs 1. Both run on the main thread in each animation tick, so a tick held the prefetch window plus the models of every cell it gathered. This port caps both with `PORT_THREAD_WINDOW_US` and `PORT_PROCESS_WINDOW_US`.
use super::*;
use crate::timer::set_fake_ticks;
use std::cell::Cell;

/// What an occupant manager stub does when asked for the occupants of a cell range: it may add
/// occupants to the out list and answers whether it found any.
type CellQuery = Box<dyn Fn(&mut Vec<Rc<dyn OccupantInterface>>) -> bool>;

/// An occupant manager whose two cell queries (plain and filtered) run the same `query`; with
/// no query they find nothing.
struct StubOccupantManager {
    query: Option<CellQuery>,
    /// How many cell queries were made.
    queries: Cell<u32>,
}
impl StubOccupantManager {
    fn none() -> Rc<Self> {
        Rc::new(Self { query: None, queries: Cell::new(0) })
    }
    fn with(query: impl Fn(&mut Vec<Rc<dyn OccupantInterface>>) -> bool + 'static) -> Rc<Self> {
        Rc::new(Self { query: Some(Box::new(query)), queries: Cell::new(0) })
    }
    fn run(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> bool {
        self.queries.set(self.queries.get() + 1);
        self.query.as_ref().is_some_and(|q| q(out))
    }
}
impl Object for StubOccupantManager {}
impl FakeOccupantManagerInterface for StubOccupantManager {
    fn get_occupants_by_standard_city_cells(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        _min: Option<&[i32; 2]>,
        _max: Option<&[i32; 2]>,
        _flags: u32,
        _types: u32,
    ) -> bool {
        self.run(out)
    }
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        _min: Option<&[i32; 2]>,
        _max: Option<&[i32; 2]>,
        _filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _flags: u32,
    ) -> bool {
        self.run(out)
    }
}

/// An occupant that is only an identity: the tests never ask it anything.
struct StubOccupant;
impl Object for StubOccupant {}
impl FakeOccupantInterface for StubOccupant {}

/// An occupant that answers `AsPropertyHolder`, has no flag set and no placeable object.
struct HolderOccupant(Rc<dyn PropertyHolderInterface>);
impl Object for HolderOccupant {}
impl FakeOccupantInterface for HolderOccupant {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.0.clone())
    }
    fn is_flag_set(&self, _flag: u32) -> bool {
        false
    }
    fn get_type(&self) -> u32 {
        0
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        None
    }
}

/// The retail time curve, stored in the tunables for mode 1 (property 0x0b579c21).
const RETAIL_TIME_CURVE: [(f32, f32); 6] =
    [(0.0, 15000.0), (0.5, 15000.0), (0.75, 15000.0), (1.0, 15000.0), (1.5, 1000.0), (2.0, 1000.0)];
/// The retail time curve for `ProcessLoadedCells` (property 0x0b579c23).
const RETAIL_PROCESS_TIME_CURVE: [(f32, f32); 6] =
    [(0.0, 3e6), (0.5, 3e6), (0.75, 3e6), (1.0, 3e6), (1.5, 50000.0), (2.0, 50000.0)];
/// The retail cell curve for `ProcessLoadedCells` (property 0x0b579c24).
const RETAIL_PROCESS_CELL_CURVE: [(f32, f32); 6] =
    [(0.0, 100.0), (0.5, 100.0), (0.75, 60.0), (1.0, 40.0), (1.5, 30.0), (2.0, 30.0)];

fn curve(points: &[(f32, f32)]) -> Vec<GridPoint<f32>> {
    points.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

fn retail_loader() -> ModelBackgroundLoader {
    let mut l = ModelBackgroundLoader::new();
    l.set_default_tunables();
    l.curves[0].set_response_curve_data(&curve(&RETAIL_TIME_CURVE));
    l.curves[2].set_response_curve_data(&curve(&RETAIL_PROCESS_TIME_CURVE));
    l.curves[3].set_response_curve_data(&curve(&RETAIL_PROCESS_CELL_CURVE));
    l.curves[4].set_response_curve_data(&curve(&[(0.0, 1.0), (2.0, 1.0)]));
    // Every cell costs what an occupied one does (the fake returns no occupant, so the empty-cell
    // curve takes the occupied cost 1): one time check per cell, as in a built-up city.
    l.curves[5].set_response_curve_data(&curve(&[(0.0, 1.0), (2.0, 1.0)]));
    l.curves[6].set_response_curve_data(&curve(&[(0.0, 1.0), (2.0, 1.0)]));
    l
}

fn with_port_budget(l: &mut ModelBackgroundLoader) {
    l.port_thread_window_us = PORT_THREAD_WINDOW_US;
    l.port_process_window_us = PORT_PROCESS_WINDOW_US;
}

/// An occupant manager whose cell queries each take 1 ms of the fake clock (`now`, in ms).
fn slow_occupant_manager(now: &Rc<Cell<u32>>) -> Rc<dyn OccupantManagerInterface> {
    let n = now.clone();
    StubOccupantManager::with(move |_| {
        n.set(n.get() + 1);
        set_fake_ticks(Some(n.get()));
        false
    })
}

/// A loader over a large view (the visible rings, progress below 1.0) with one load task.
fn loading_view(port: bool, now: &Rc<Cell<u32>>) -> ModelBackgroundLoader {
    let mut l = retail_loader();
    if port {
        with_port_budget(&mut l);
    }
    l.max_loaded_cells = 100_000;
    l.view_radius_cells = 1000;
    l.tasks.push(Task {
        rect: GridRect { x1: -100, y1: -100, x2: 100, y2: 100 },
        center: GridPoint { x: 0, y: 0 },
        ..Default::default()
    });
    l.occupant_manager = Some(slow_occupant_manager(now));
    l
}

/// Behaviour: with the windows at 0 (the constructor, the tests, the deterministic mode) the time
/// limit is the original's curve; with the game's budget it is never above the port window, and
/// the far rings keep their cheaper retail value.
/// Why: B0444; the budget only lowers the retail windows, it never lengthens a tick.
#[test]
fn the_port_window_only_lowers_the_retail_curve() {
    let mut l = retail_loader();
    assert_eq!((l.port_thread_window_us, l.port_process_window_us), (0, 0), "the constructor keeps the original");
    for p in [0.0f32, 0.5, 0.99, 1.0, 1.5, 2.0] {
        assert_eq!(l.thread_time_limit(p), curve_output(&l.curves[0], p), "original at {p}");
    }
    with_port_budget(&mut l);
    assert_eq!(l.thread_time_limit(0.0), 1_000.0);
    assert_eq!(l.thread_time_limit(1.0), 1_000.0);
    assert_eq!(l.thread_time_limit(1.5), 1_000.0, "never above the curve");
    assert_eq!(PORT_THREAD_WINDOW_US + PORT_PROCESS_WINDOW_US, PORT_PAN_FRAME_BUDGET_US);
}

/// Runs one animation tick of the loader: `ThreadFunction`, then the queued `ProcessLoadedCells`, where each cell query takes 1 ms. Returns (the tick's time in ms, cells built, cells left for the next tick).
fn one_tick(port: bool) -> (u32, u32, usize) {
    let now = Rc::new(Cell::new(1000u32));
    let mut l = loading_view(port, &now);
    set_fake_ticks(Some(now.get()));
    let start = now.get();
    l.process_background_thread_to_main_thread_communications();
    set_fake_ticks(None);
    let total = now.get() - start;
    // Each cell is queried once by the prefetch and once more when its models are built.
    let gathered = u32::try_from(l.loaded_cells.len()).unwrap();
    let built = (total - gathered) / 2;
    (total, built, l.loaded_cells.len())
}

/// Behaviour: in the original a tick of the visible rings runs the whole 15 ms prefetch window and
/// then builds the models of every gathered cell (the 3 s `ProcessLoadedCells` window never ends
/// it), so its time grows with the city; with the game's budget a tick stays within the two port
/// windows ([`PORT_PAN_FRAME_BUDGET_US`], well inside a 120 Hz frame) and the rest of the view waits
/// for the next ticks.
/// Why: B0444; a zoom change must not hold the main thread for tens of ms on every tick while the
/// view loads (the 40 ms floor of the first fix made frames drop below 25 fps).
#[test]
fn a_loading_tick_stays_inside_the_port_budget() {
    let (original, original_built, original_left) = one_tick(false);
    assert_eq!((original, original_built, original_left), (30, 15, 0), "15 ms prefetch + the models of its 15 cells");
    let (port, built, left) = one_tick(true);
    let budget_ms = (PORT_THREAD_WINDOW_US + PORT_PROCESS_WINDOW_US) / 1000;
    assert!(port <= budget_ms + 1, "port tick: {port} ms, budget {budget_ms} ms");
    assert!(built > 0 && left == 0, "the port tick still builds what it gathered: {built} built, {left} left");
}

/// Behaviour: `ProcessLoadedCells` with the retail curves builds every queued cell of the visible rings in one call (more than 100 cells and more than 3 s are both needed to stop). With the port's window it stops once the call has run past it, leaving the current and later cells queued in spiral order; the current cell is kept too when it stops.
/// Why: B0444; the model building is what grows with the city's density, so it gets its own window.
#[test]
fn process_loaded_cells_stops_at_the_port_window_and_keeps_the_rest() {
    for port in [false, true] {
        let now = Rc::new(Cell::new(5000u32));
        let mut l = retail_loader();
        if port {
            with_port_budget(&mut l);
        }
        l.occupant_manager = Some(slow_occupant_manager(&now));
        l.loaded_cells = (0..50).map(|i| GridPoint { x: i, y: 0 }).collect();
        set_fake_ticks(Some(now.get()));
        l.timer_60.restart();
        let done = l.process_loaded_cells();
        set_fake_ticks(None);
        if port {
            // Past 1.5 ms after the 2nd cell: the 2nd (current) and the 48 after it stay queued.
            assert!(!done);
            assert_eq!(l.loaded_cells.len(), 49);
            assert_eq!(l.loaded_cells[0], GridPoint { x: 1, y: 0 }, "spiral order kept");
        } else {
            assert!(done, "the original builds all 50 in one call");
            assert!(l.loaded_cells.is_empty());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// B0444, the cells on screen.
// ---------------------------------------------------------------------------------------------

/// Behaviour: `ThreadFunction` marks the cells queued until its progress first passes [`PORT_VISIBLE_PROGRESS`] as the screen's, and `ProcessLoadedCells` counts the cells it drains as built (the cell it stops on stays queued). Cancelling the loads (`CancelAllLoadTasks`, as a new load or a refocus does) starts the count over.
/// Why: the staging must end exactly when the screen is done, not at the end of the city.
#[test]
fn the_screen_is_the_cells_queued_before_the_spiral_leaves_it() {
    let now = Rc::new(Cell::new(1000u32));
    let mut l = loading_view(true, &now);
    l.view_radius_cells = 4;
    set_fake_ticks(Some(now.get()));
    let mut ticks = 0;
    while l.port_visible_loading() {
        l.process_background_thread_to_main_thread_communications();
        ticks += 1;
        assert!(ticks < 1000, "the screen never finished");
    }
    set_fake_ticks(None);
    let screen = l.port_visible_cells.expect("the spiral left the screen");
    // Progress 1.25 with a view radius of 4: (int)sqrt((2*ring)^2 - cells) / 5 >= 1.25, about
    // the 7x7 to 9x9 square around the centre.
    assert!((40..=100).contains(&screen), "{screen} cells on screen");
    assert!(l.port_cells_built >= screen && l.port_cells_queued >= l.port_cells_built);
    assert_eq!(l.port_cells_queued - l.port_cells_built, l.loaded_cells.len() as u64);
    l.cancel_all_load_tasks();
    assert_eq!((l.port_cells_queued, l.port_cells_built, l.port_visible_cells), (0, 0, None), "a new load");
}

/// Behaviour: the prefetch (`ContinueLoadTask`) only queues the cells. A cell with occupants costs what the tunable says, but the occupants' models are not looked up: `LoadResourcesForOccupant` is not called, so neither the occupant nor the resource manager is touched. The constructor (the deterministic mode) keeps the prefetch.
/// Why: both stages run on the main thread in the same tick and `AddModel` looks every model up again; the prefetch's lookups were a fifth of each tick.
#[test]
fn the_game_prefetch_queues_cells_without_looking_up_their_models() {
    assert!(ModelBackgroundLoader::new().port_prefetch_resources, "the original prefetches");
    let o: Rc<dyn OccupantInterface> = Rc::new(StubOccupant);
    let om = StubOccupantManager::with(move |out| {
        out.push(o.clone());
        true
    });
    let mut l = retail_loader();
    l.port_prefetch_resources = false;
    l.max_loaded_cells = 3;
    l.view_radius_cells = 100;
    l.occupant_manager = Some(om.clone() as Rc<dyn OccupantManagerInterface>);
    assert!(l.resource_manager.is_none(), "a lookup would panic on the null +0x28");
    let mut task = Task { rect: GridRect { x1: -5, y1: -5, x2: 5, y2: 5 }, ..Default::default() };
    l.begin_load_task(&mut task);
    let mut budget = 10.0f32;
    l.continue_load_task(&mut task, &mut budget);
    assert_eq!(l.loaded_cells.len(), 3, "the vector filled up");
    assert_eq!(om.queries.get(), 3, "each cell's occupants were asked");
    // The occupant stub answers nothing, so a model lookup through it would have panicked.
    assert!(l.resources.is_empty());
}

fn model() -> Rc<dyn ResModelInterface> {
    ::av_scene3d::res_com::ResModelRes::create(
        ::av_scene3d::res_model::TYPE_S3D,
        ::av_scene3d::res_model::IID_IS3D_RES_MODEL,
    )
    .expect("a cS3DResModel")
}

fn key(instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id }
}

/// Behaviour: while `ProcessLoadedCells` builds models, `AddModel`'s `GetResource` of a model goes to the resource manager once per key. Later occupants with the same key get the very same object, and a key the manager did not have stays missing. `ClearResourceSet` drops every answer, releasing the resources. Outside `ProcessLoadedCells`, or with the memo off (the constructor, the deterministic mode), every call goes to the manager.
/// Why: a zoom change asked the manager ~45000 times for a few hundred keys on Kensington.
#[test]
fn the_memo_answers_each_model_key_once_per_load() {
    let loads = Cell::new(0u32);
    let a = model();
    let get = |k: &PersistResourceKey| {
        loads.set(loads.get() + 1);
        (k.instance_id == 1).then(|| a.clone())
    };
    let mut l = ModelBackgroundLoader::new();
    let memo = l.port_memo.clone();
    assert!(!memo.enabled());
    {
        let _b = MemoBuilding::new(&memo);
        memo.res_model(&key(1), || get(&key(1)));
        memo.res_model(&key(1), || get(&key(1)));
    }
    assert_eq!((loads.get(), memo.len()), (2, 0), "off: every call asks the manager");
    memo.set_enabled(true);
    memo.res_model(&key(1), || get(&key(1)));
    assert_eq!((loads.get(), memo.len()), (3, 0), "outside ProcessLoadedCells: the manager");
    {
        let _b = MemoBuilding::new(&memo);
        for _ in 0..3 {
            let got = memo.res_model(&key(1), || get(&key(1))).expect("key 1");
            assert!(Rc::ptr_eq(&got, &a), "the manager's own object");
            assert!(memo.res_model(&key(2), || get(&key(2))).is_none());
        }
    }
    assert!(!memo.building.get(), "the guard restores the flag");
    assert_eq!((loads.get(), memo.len()), (5, 2), "one lookup per key");
    let held = Rc::strong_count(&a);
    l.clear_resource_set();
    assert!(memo.is_empty());
    assert_eq!(Rc::strong_count(&a), held - 1, "released with the set");
}

/// Behaviour: `ProcessLoadedCells` turns the memo's building flag on for exactly its own call.
/// Why: occupants created during play (`DoOccupantCreated`) must ask the resource manager as in the
/// original; only the loader's model building reads the memo.
#[test]
fn process_loaded_cells_reads_the_memo_only_while_it_builds() {
    let mut l = retail_loader();
    l.port_memo.set_enabled(true);
    let memo = l.port_memo.clone();
    let seen = Rc::new(Cell::new(false));
    let (m, s) = (memo.clone(), seen.clone());
    let om = StubOccupantManager::with(move |_| {
        s.set(m.building.get());
        false
    });
    l.occupant_manager = Some(om as Rc<dyn OccupantManagerInterface>);
    l.loaded_cells = vec![GridPoint { x: 0, y: 0 }];
    assert!(l.process_loaded_cells());
    assert!(seen.get(), "on while the cell is built");
    assert!(!memo.building.get(), "off after");
}

// ---------------------------------------------------------------------------------------------
// B0444, live play: the per-cell budget, the pan yield, the staged zoom swap and the prewarm.
// ---------------------------------------------------------------------------------------------

/// An occupant manager where every cell query takes 1 ms of the fake clock; the queries made while
/// `ProcessLoadedCells` builds models (the memo's building flag) are the occupant swaps (`swaps`).
fn staged_occupant_manager(
    now: &Rc<Cell<u32>>,
    memo: &Rc<PortResourceMemo>,
    swaps: &Rc<Cell<u32>>,
) -> Rc<dyn OccupantManagerInterface> {
    let (n, m, w) = (now.clone(), memo.clone(), swaps.clone());
    StubOccupantManager::with(move |_| {
        n.set(n.get() + 1);
        set_fake_ticks(Some(n.get()));
        if m.building.get() {
            w.set(w.get() + 1);
        }
        false
    })
}

/// The game's loader (`Init` outside the deterministic mode) over a view of radius 2, with the
/// renderer's signals cleared.
fn live_loader(now: &Rc<Cell<u32>>, swaps: &Rc<Cell<u32>>) -> ModelBackgroundLoader {
    let _ = crate::render_3d::port_take_pan_frame();
    let _ = crate::render_3d::port_take_zoom_load_batch();
    let mut l = loading_view(true, now);
    l.port_set_live(true);
    let memo = l.port_memo.clone();
    l.occupant_manager = Some(staged_occupant_manager(now, &memo, swaps));
    l.max_loaded_cells = 2000;
    l.view_radius_cells = 2;
    l.zoom_rotation_filter = Some(crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter::new());
    // What `StartLoadingForZoomAndRotation` posts with the task.
    l.add_main_thread_message(2);
    l
}

/// One animation tick; returns its time in ms of the fake clock.
fn tick(l: &mut ModelBackgroundLoader, now: &Cell<u32>) -> u32 {
    set_fake_ticks(Some(now.get()));
    let start = now.get();
    l.process_background_thread_to_main_thread_communications();
    now.get() - start
}

/// Behaviour: `ThreadFunction` with the window stops after the cell that crossed it, even inside one renewal budget (ten empty cells per renewal at a 0.1 cost). Otherwise the time is only checked when the budget runs out.
#[test]
fn thread_function_checks_its_window_after_every_cell() {
    for port in [false, true] {
        let now = Rc::new(Cell::new(1000u32));
        let mut l = loading_view(port, &now);
        l.curves[5].set_response_curve_data(&curve(&[(0.0, 0.1), (2.0, 0.1)]));
        set_fake_ticks(Some(now.get()));
        let start = now.get();
        l.thread_function();
        let took = now.get() - start;
        set_fake_ticks(None);
        if port {
            assert!(took <= PORT_THREAD_WINDOW_US / 1000 + 1, "port: {took} ms");
        } else {
            assert!(took >= 15, "the original's 15 ms window: {took} ms");
        }
    }
}

/// Behaviour: in the game a tick off the screen's staging runs the original's tick within
/// [`PORT_PAN_FRAME_BUDGET_US`] (plus the one cell it is on), every tick: there is no longer a pass
/// that repeats the tick for up to 100 ms.
/// Why: B0444; measured on a 120 Hz Retina display, the 100 ms pass overshot to 150-200 ms (and
/// 321 ms with the full redraw in the same frame).
#[test]
fn a_live_tick_never_runs_past_the_frame_budget() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.view_radius_cells = 1000;
    // The screen is done: the rest of the city trickles.
    l.port_visible_cells = Some(0);
    for _ in 0..50 {
        let took = tick(&mut l, &now);
        assert!(took <= PORT_PAN_FRAME_BUDGET_US / 1000 + 1, "{took} ms");
    }
    set_fake_ticks(None);
    assert!(swaps.get() > 0, "the trickle still builds models");
}

/// Behaviour: a live tick right after a frame that panned the camera does nothing; the next tick without a pan loads again. Outside live play (the constructor, the deterministic mode) the note is never read and every tick runs normally.
/// Why: B0444; a trackpad pan sends no `ScrollBegin`, so the loader ran inside pan frames (3.6 ms frames became 33-47 ms).
#[test]
fn the_live_loader_yields_on_pan_frames() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    crate::render_3d::port_note_pan_frame();
    assert_eq!(tick(&mut l, &now), 0, "a pan frame: no loader work");
    assert_eq!(l.port_cells_queued, 0);
    assert!(tick(&mut l, &now) > 0, "no pan since: loading again");
    assert!(l.port_cells_queued > 0);
    // The original's tick ignores the note.
    let mut orig = loading_view(false, &now);
    crate::render_3d::port_note_pan_frame();
    assert!(tick(&mut orig, &now) > 0);
    set_fake_ticks(None);
    assert!(crate::render_3d::port_take_pan_frame(), "left for the live loader");
}

/// Behaviour: in the game the cells on screen are staged in ticks of at most
/// [`PORT_STAGE_SLICE_US`] (plus one cell) that swap no occupant's models; once the whole screen is
/// staged, one tick commits every on-screen swap and signals the renderer once
/// (`port_note_zoom_load_batch`, one full redraw); afterwards the trickle never signals again.
/// Why: B0444; swapping cell by cell between frames drew the zoom wave, and building the whole
/// screen in one long pass froze the frame for 206-321 ms.
#[test]
fn the_screen_is_staged_then_committed_in_one_batch() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    let mut ticks = 0;
    let commit = loop {
        let built = l.port_cells_built;
        let took = tick(&mut l, &now);
        ticks += 1;
        if l.port_cells_built != built {
            break took;
        }
        assert_eq!(swaps.get(), 0, "no occupant swapped while staging");
        assert!(took <= PORT_STAGE_SLICE_US / 1000 + 1, "staging tick: {took} ms");
        assert!(!crate::render_3d::port_take_zoom_load_batch());
        assert!(l.port_stage_started && l.simulator_paused, "the HiddenPause is delivered at once");
        assert!(ticks < 1000);
    };
    assert!(ticks > 1, "a cold screen is staged over several ticks");
    let screen = l.port_visible_cells.expect("the spiral left the screen");
    assert!(l.port_cells_built >= screen && !l.port_visible_loading(), "the whole screen in one commit");
    assert_eq!(u64::from(swaps.get()), l.port_cells_built, "one swap query per committed cell");
    assert!(commit <= PORT_STAGE_SLICE_US / 1000 + 1 + swaps.get(), "only the swaps after the slice");
    assert!(crate::render_3d::port_take_zoom_load_batch(), "one redraw");
    assert!(!crate::render_3d::port_take_zoom_load_batch());
    assert!(!l.port_stage_started && l.port_stage_prepared == 0, "the staging is dropped after the commit");
    for _ in 0..5 {
        tick(&mut l, &now);
        assert!(!crate::render_3d::port_take_zoom_load_batch(), "the trickle does not signal");
    }
    set_fake_ticks(None);
}

/// Behaviour: a staging that runs past [`ModelBackgroundLoader::port_stage_cap_us`] commits what
/// it has staged (a very large or dense screen) and goes on staging the rest.
/// Why: B0444; the old zoom's models must not stay on screen indefinitely.
#[test]
fn a_staging_past_its_cap_commits_what_it_has() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.view_radius_cells = 16;
    l.port_stage_cap_us = 10_000;
    let mut elapsed = 0;
    while swaps.get() == 0 {
        elapsed += tick(&mut l, &now);
        assert!(elapsed < 1000);
    }
    set_fake_ticks(None);
    assert!(elapsed <= 10 + PORT_STAGE_SLICE_US / 1000 + 1 + swaps.get(), "{elapsed} ms");
    assert!(l.port_visible_loading(), "the rest of the screen is staged next");
    assert!(crate::render_3d::port_take_zoom_load_batch());
}

/// Behaviour: a new zoom or rotation (`StartLoadingForZoomAndRotation`), a cancel (`CancelAllLoadTasks`) or the city closing (`Shutdown`) drops the staging at once, with no occupant swapped. The staging holds cells only, never an occupant.
/// Why: B0444; a stale staging must never commit the previous zoom's swaps or touch a demolished occupant.
#[test]
fn a_new_zoom_cancel_or_close_drops_the_staging() {
    for how in ["zoom", "cancel", "close"] {
        let now = Rc::new(Cell::new(1000u32));
        let swaps = Rc::new(Cell::new(0u32));
        let mut l = live_loader(&now, &swaps);
        l.view_radius_cells = 16;
        for _ in 0..3 {
            tick(&mut l, &now);
        }
        assert!(l.port_stage_started && l.port_stage_prepared > 0, "{how}: staging");
        let rect = GridRect { x1: -100, y1: -100, x2: 100, y2: 100 };
        match how {
            "zoom" => {
                let mode = l.tunables_mode.cast_signed();
                l.start_loading_with(3, 0, &rect, &GridPoint { x: 0, y: 0 }, mode, 1024, true);
            }
            "cancel" => l.cancel_all_load_tasks(),
            _ => {
                l.initialized = true;
                l.shutdown();
            }
        }
        set_fake_ticks(None);
        assert!(!l.port_stage_started && l.port_stage_prepared == 0, "{how}: dropped");
        // `Shutdown` deliberately leaves this field unchanged.
        assert!(how == "close" || l.loaded_cells.is_empty(), "{how}: the queue emptied");
        assert_eq!(swaps.get(), 0, "{how}: nothing swapped");
        assert!(!crate::render_3d::port_take_zoom_load_batch());
    }
}

/// Behaviour: with nothing to load, a live tick prewarms every other zoom level, nearest first
/// (zoom + 1, zoom - 1, zoom + 2, zoom - 2, at the current rotation) within [`PORT_PREWARM_SLICE_US`] (plus one
/// cell), up to the screen's ring at each zoom, then stops; it yields on pan frames, never runs while
/// a load is pending, and is off outside live play.
/// Why: B0444; after a few idle seconds the next zoom in or out finds its models in the memo.
#[test]
fn the_idle_prewarm_warms_the_next_zooms_within_its_slice() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.tasks.clear();
    l.zoom = 2;
    l.port_view = (GridRect { x1: -100, y1: -100, x2: 100, y2: 100 }, GridPoint { x: 0, y: 0 }, 64);
    l.port_prewarm_restart();
    assert_eq!(l.port_prewarm_targets, vec![3, 1, 4, 0]);
    crate::render_3d::port_note_pan_frame();
    assert_eq!(tick(&mut l, &now), 0, "a pan frame: no prewarm");
    let mut ticks = 0;
    while !l.port_prewarm_targets.is_empty() {
        let took = tick(&mut l, &now);
        assert!(took <= PORT_PREWARM_SLICE_US / 1000 + 1, "{took} ms");
        ticks += 1;
        assert!(ticks < 1000);
    }
    assert!(l.port_prewarm_cells > 0);
    assert_eq!(tick(&mut l, &now), 0, "done: idle");
    assert_eq!(swaps.get(), 0, "no occupant's models changed");
    // A pending load comes first.
    l.port_prewarm_restart();
    l.tasks.push(Task { rect: GridRect { x1: -5, y1: -5, x2: 5, y2: 5 }, ..Default::default() });
    let warmed = l.port_prewarm_cells;
    tick(&mut l, &now);
    assert_eq!(l.port_prewarm_cells, warmed, "loading, not prewarming");
    // Off outside live play.
    let mut orig = ModelBackgroundLoader::new();
    orig.zoom = 2;
    orig.port_prewarm_restart();
    assert!(orig.port_prewarm_targets.is_empty());
    set_fake_ticks(None);
}

/// Behaviour: the memo's prewarm stores exactly what `AddModel`'s lookup would (a missing key stays
/// missing), only with the memo on, and asks the manager once per key; `AddModel` then gets the very
/// same object.
/// Why: B0444; the staging and the prewarm must not change which model an occupant gets.
#[test]
fn the_memo_prewarm_is_what_add_model_would_have_loaded() {
    let loads = Cell::new(0u32);
    let a = model();
    let get = |k: &PersistResourceKey| {
        loads.set(loads.get() + 1);
        (k.instance_id == 1).then(|| a.clone())
    };
    let memo = PortResourceMemo::default();
    assert!(!memo.prewarm(&key(1), || get(&key(1))), "off: nothing");
    memo.set_enabled(true);
    assert!(memo.prewarm(&key(1), || get(&key(1))));
    assert!(memo.prewarm(&key(2), || get(&key(2))));
    assert!(!memo.prewarm(&key(1), || get(&key(1))), "already warm");
    assert_eq!(loads.get(), 2);
    let _b = MemoBuilding::new(&memo);
    let got = memo.res_model(&key(1), || get(&key(1))).expect("key 1");
    assert!(Rc::ptr_eq(&got, &a));
    assert!(memo.res_model(&key(2), || get(&key(2))).is_none());
    assert_eq!(loads.get(), 2, "hits");
}

/// Behaviour: the constructor (the original, the tests, the deterministic mode) is not live: no
/// staging, no prewarm, no pan yield, a per-load memo and the original's prefetch.
/// Why: the deterministic mode must stay the original's tick for tick.
#[test]
fn the_constructor_keeps_the_original_tick() {
    let l = ModelBackgroundLoader::new();
    assert!(!l.port_live);
    assert_eq!((l.port_stage_slice_us, l.port_stage_cap_us, l.port_prewarm_us), (0, 0, 0));
    assert_eq!((l.port_thread_window_us, l.port_process_window_us), (0, 0));
    assert!(!l.port_memo.persistent() && !l.port_memo.enabled() && l.port_prefetch_resources);
}

/// Behaviour: the memo outlives `ClearResourceSet` (run by every `StartLoadingForZoomAndRotation`), so a zoom back asks the resource manager nothing and gets the very objects it built before. `Shutdown` (city close) releases them all. The memo never holds more than [`PORT_MEMO_MAX_MODELS`] keys.
/// Why: B0444; zoom 5 -> 1 -> 5 rebuilt and re-asked every model of the level just left.
#[test]
fn the_game_memo_keeps_the_models_across_zooms_until_the_city_closes() {
    let loads = Cell::new(0u32);
    let a = model();
    let get = |k: &PersistResourceKey| {
        loads.set(loads.get() + 1);
        (k.instance_id == 1).then(|| a.clone())
    };
    let mut l = ModelBackgroundLoader::new();
    let memo = l.port_memo.clone();
    memo.set_enabled(true);
    memo.set_persistent(true);
    for zoom in 0..3 {
        l.clear_resource_set();
        let _b = MemoBuilding::new(&memo);
        let got = memo.res_model(&key(1), || get(&key(1))).expect("key 1");
        assert!(Rc::ptr_eq(&got, &a), "zoom {zoom}: the same model object");
        assert!(memo.res_model(&key(2), || get(&key(2))).is_none());
    }
    assert_eq!((loads.get(), memo.len()), (2, 2), "asked once, kept across the zooms");
    let held = Rc::strong_count(&a);
    l.initialized = true;
    l.shutdown();
    assert!(memo.is_empty(), "the city closed");
    assert_eq!(Rc::strong_count(&a), held - 1, "released");
    // The bound.
    let _b = MemoBuilding::new(&memo);
    for i in 0..(PORT_MEMO_MAX_MODELS.trunc::<u32>() + 10) {
        memo.res_model(&key(100 + i), || None);
        assert!(memo.len() <= PORT_MEMO_MAX_MODELS);
    }
}

/// Behaviour: the model maker drops the cross-zoom memo when lighting switches between day and night, not on every light change within the same mode. The low-memory `UnloadUnnecessaryModels` drops it before the manager's purge.
/// Why: B0444; nothing built under the other lighting mode, or kept past a memory warning, outlives the switch.
#[test]
fn the_model_maker_drops_the_memo_on_a_day_night_flip_and_low_memory() {
    let mm = crate::model_maker::ModelMaker::new();
    let memo = mm.port_res_memo.clone();
    memo.set_enabled(true);
    memo.set_persistent(true);
    let fill = || {
        let _b = MemoBuilding::new(&memo);
        memo.res_model(&key(1), || Some(model()));
    };
    fill();
    mm.port_note_lighting_mode(false);
    mm.port_note_lighting_mode(false);
    assert_eq!(memo.len(), 1, "same mode: kept");
    mm.port_note_lighting_mode(true);
    assert!(memo.is_empty(), "day to night: dropped");
    fill();
    mm.port_note_lighting_mode(true);
    assert_eq!(memo.len(), 1);
    mm.port_note_lighting_mode(false);
    assert!(memo.is_empty(), "night to day: dropped");
    fill();
    mm.needs_unload.set(1);
    // Without `sp_rm` the purge itself is skipped, as in the original; the memo still goes.
    mm.unload_unnecessary_models_with(Some(1), || {});
    assert!(memo.is_empty(), "low memory: dropped");
}

// ---------------------------------------------------------------------------------------------
// B0444, one commit per screen and the warm textures.
// ---------------------------------------------------------------------------------------------

/// Behaviour: a screen of thousands of cells (a far zoom on a 2056x1164 display) is staged whole and committed in exactly one batch. While the spiral is on screen the staging may queue up to [`PORT_STAGE_MAX_CELLS`] cells, not `maxLoadedCells` (1000 by default), so the vector never fills mid-screen.
/// Why: B0444; with the 1000-cell limit the staging committed once per 1000 cells, 10-15 visible waves of 150-245 ms each (live `sample` profile).
#[test]
fn a_screen_of_thousands_of_cells_commits_in_exactly_one_batch() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.max_loaded_cells = 1000;
    l.view_radius_cells = 40;
    // The time cap has its own test.
    l.port_stage_cap_us = u32::MAX;
    let (mut commits, mut peak, mut ticks) = (0, 0, 0);
    while l.port_visible_loading() {
        let built = l.port_cells_built;
        tick(&mut l, &now);
        if l.port_cells_built == built {
            assert_eq!(swaps.get(), 0, "no occupant swapped while staging");
        }
        peak = peak.max(l.loaded_cells.len());
        commits += u32::from(crate::render_3d::port_take_zoom_load_batch());
        ticks += 1;
        assert!(ticks < 100_000, "the screen never finished");
    }
    set_fake_ticks(None);
    let screen = l.port_visible_cells.expect("the spiral left the screen");
    assert!(screen >= 2_500, "{screen} cells on screen");
    assert!(peak > 1000, "staged past +0x270: {peak}");
    assert_eq!(commits, 1, "one atomic batch");
    assert_eq!(u64::from(swaps.get()), l.port_cells_built, "every staged cell swapped in that batch");
    assert!(l.port_cells_built >= screen);
    assert_eq!(l.port_cell_cap(), 1000, "off the screen the cap is +0x270 again");
}

/// Behaviour: outside live play (the constructor, the deterministic mode) `ContinueLoadTask` stops at `maxLoadedCells` as before, the progress counts every pending cell, and no texture is warmed (no factory). The live loader raises the cap only while the screen is staged.
/// Why: the deterministic mode must keep its existing tick-for-tick behaviour.
#[test]
fn the_deterministic_loader_keeps_the_original_cell_cap() {
    let mut l = retail_loader();
    l.max_loaded_cells = 1000;
    l.view_radius_cells = 1000;
    let om = StubOccupantManager::none();
    l.occupant_manager = Some(om as Rc<dyn OccupantManagerInterface>);
    assert!(!l.port_live && l.port_texture_factory.is_none());
    assert_eq!(l.port_cell_cap(), 1000);
    let mut task = Task { rect: GridRect { x1: -100, y1: -100, x2: 100, y2: 100 }, ..Default::default() };
    l.begin_load_task(&mut task);
    let mut budget = 1e9f32;
    assert!(!l.continue_load_task(&mut task, &mut budget), "the vector is full");
    assert_eq!(l.loaded_cells.len(), 1000);
    assert_eq!(l.port_prewarm_model_textures(&model()), 0);
    l.port_set_live(true);
    assert_eq!(l.port_cell_cap(), PORT_STAGE_MAX_CELLS, "live staging");
    l.port_visible_cells = Some(10);
    assert_eq!(l.port_cell_cap(), 1000, "live, screen done");
    l.port_set_live(false);
    l.port_visible_cells = None;
    assert_eq!(l.port_cell_cap(), 1000);
}

/// Every key is an 8 x 8, one-level texture; the lookups are recorded.
#[derive(Default)]
struct TexSource(std::cell::RefCell<Vec<u32>>);

impl ::av_scene3d::texture_binding::TextureSource for TexSource {
    fn with_texture(
        &self,
        key: &persist::dbpf::TGI,
        f: &mut dyn FnMut(&::av_scene3d::texture_binding::TextureBufferInfo<'_>),
    ) {
        static TEXELS: [u8; 256] = [0; 256];
        self.0.borrow_mut().push(key.instance_id);
        f(&::av_scene3d::texture_binding::TextureBufferInfo {
            frames: 1,
            levels: 1,
            width: 8,
            height: 8,
            format: 7,
            data_type: 0,
            level_data: vec![&TEXELS[..]],
        });
    }
}

/// Counts the uploads (`LoadTextureLevel`).
#[derive(Default)]
struct TexDriver(Cell<u32>, Cell<u32>);

impl ::av_scene3d::texture_binding::TextureDriver for TexDriver {
    fn get_error(&self) -> u32 {
        0
    }
    fn create_texture(&self, _f: u32, _w: u32, _h: u32, _l: u32, _hints: u32) -> u32 {
        self.0.set(self.0.get() + 1);
        self.0.get()
    }
    #[allow(clippy::too_many_arguments)]
    fn load_texture_level(
        &self,
        _t: u32,
        _level: u32,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
        _f: u32,
        _ty: u32,
        _s: u32,
        _d: &[u8],
    ) -> bool {
        self.1.set(self.1.get() + 1);
        true
    }
    fn delete_textures(&self, _textures: &[u32]) {}
}

/// A model resource whose one mesh uses textures `ids` (one material each).
fn textured_model(instance_id: u32, ids: &[u32]) -> Rc<dyn ResModelInterface> {
    use ::av_scene3d::res_model::{FrameEntry, ResMesh};
    let res = ::av_scene3d::res_com::ResModelRes::create(
        ::av_scene3d::res_model::TYPE_S3D,
        ::av_scene3d::res_model::IID_IS3D_RES_MODEL,
    )
    .expect("a cS3DResModel");
    let mut m =
        ::av_scene3d::ResModel::empty(persist::dbpf::TGI { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id });
    *m.materials.borrow_mut() = ids
        .iter()
        .map(|&id| {
            let mut mat =
                ::av_scene3d::material::Material { layer_count: 1, ..::av_scene3d::material::Material::default() };
            mat.layers[0].texture_id = id;
            mat
        })
        .collect();
    let frames = (0..ids.len()).map(|i| FrameEntry { material: i16::try_from(i).unwrap(), ..Default::default() });
    m.meshes = vec![ResMesh { flags: 0, name: Vec::new(), frames: frames.collect() }];
    m.anim.num_frames = u16::try_from(ids.len()).unwrap();
    m.anim.num_meshes = 1;
    res.set_model(m);
    res as Rc<dyn ResModelInterface>
}

/// Behaviour: prewarming a model (the staging's and the idle prewarm's `port_prewarm_occupant`) also warms its FSH textures into the texture factory's free pool (`GetBinding(key)`, released at once). Each texture is warmed once across models, using the memo's seen set, which is dropped with the memo. A texture left when the pass's slice runs out is warmed by a later pass.
/// Why: B0444; 55% of the zoom commit's frame read, decoded and uploaded these textures.
#[test]
fn prewarming_a_model_warms_its_textures_once() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    let src = Rc::new(TexSource::default());
    let drv = Rc::new(TexDriver::default());
    let com = ::av_scene3d::com::TextureBindingFactoryCom::new();
    assert!(com.factory.init(drv.clone(), src.clone()));
    com.factory.set_port_free_pool_max(::av_scene3d::texture_binding::PORT_FREE_POOL_MAX_BYTES);
    l.port_texture_factory = Some(com.clone());
    let a = textured_model(1, &[10, 11]);
    let b = textured_model(2, &[11, 12]);
    assert_eq!(l.port_prewarm_model_textures(&a), 2);
    assert_eq!(l.port_prewarm_model_textures(&b), 1, "texture 11 is already warm");
    assert_eq!(l.port_prewarm_model_textures(&a), 0);
    assert_eq!(*src.0.borrow(), [10, 11, 12], "each FSH read once");
    assert_eq!(drv.1.get(), 3, "each uploaded once");
    let (used, _, free, _) = com.factory.counters();
    assert_eq!((used, free), (0, 3), "parked on the free list");
    assert_eq!(l.port_memo.textures_warmed(), 3);
    // The commit's `GetBinding` takes it from the key map: no read, no upload.
    let hit = ::av_scene3d::texture_binding::TextureBindingFactoryInterface::get_binding_id(&com.factory, 12);
    assert!(hit.is_some());
    assert_eq!((src.0.borrow().len(), drv.1.get()), (3, 3));
    drop(hit);
    // A pass whose slice is spent warms nothing more; the memo's drop forgets what was warmed.
    l.port_memo.clear();
    assert_eq!(l.port_memo.textures_warmed(), 0);
    set_fake_ticks(Some(now.get()));
    l.port_pass_timer.restart();
    l.port_pass_slice_us = 1_000;
    set_fake_ticks(Some(now.get() + 2));
    assert_eq!(l.port_prewarm_model_textures(&textured_model(3, &[20])), 0, "slice spent");
    l.port_pass_slice_us = 0;
    assert_eq!(l.port_prewarm_model_textures(&textured_model(3, &[20])), 1, "the next pass");
    set_fake_ticks(None);
    // With the memo off (the deterministic mode) nothing is warmed.
    l.port_memo.set_enabled(false);
    assert_eq!(l.port_prewarm_model_textures(&textured_model(4, &[30])), 0);
}

// ---------------------------------------------------------------------------------------------
// B0444, live play: the per-occupant model and shadow cache, the all-zoom prewarm and the warm
// staging.
// ---------------------------------------------------------------------------------------------

use crate::model_maker::{PORT_OCCUPANT_CACHE_MAX, PortOccupantModelCache, PortShadowMesh, PortShadowSource};

/// A model instance of `res` as `GetModelInstance` hands it out: one mesh, one material with texture `tex`, the constructor's properties (2) and draw attributes.
fn fresh_instance(res: &Rc<dyn ResModelInterface>, tex: u32) -> Rc<dyn ModelInstanceInterface> {
    let mut mat = ::av_scene3d::material::Material { layer_count: 1, ..::av_scene3d::material::Material::default() };
    mat.layers[0].texture_id = tex;
    let data = ::av_scene3d::res_model::ModelData {
        meshes: vec![::av_api::s3dlib::model_data::ModelMesh::default()],
        materials: vec![mat],
    };
    let inst = ::av_scene3d::model::ModelInstance::with_data(data);
    ::av_scene3d::res_com::ModelInstanceCom::new(inst, Some(res.clone())) as Rc<dyn ModelInstanceInterface>
}

/// What `AddModel`, `LoadModelsCommon`, `ApplyLotStateEffect` and `DoOccupantHilighted` write on a
/// shown instance: building properties | 0x40, a highlight in the draw attributes, a night layer.
fn dirty(inst: &dyn ModelInstanceInterface) {
    inst.set_properties(inst.get_properties() | 0x41);
    let mut a = inst.get_draw_attributes();
    a[0] |= 0x0305;
    inst.set_draw_attributes(&mut a);
    let mm = inst.as_mesh_and_material().expect("mesh and material");
    // SAFETY: material 0 of the live instance.
    let m = unsafe { &mut *mm.material_mut(0) };
    m.layer_count = 2;
    m.layers[1].texture_id = 0x8000 + m.layers[0].texture_id;
}

fn state(inst: &Rc<dyn ModelInstanceInterface>) -> (i32, [u32; 5], ::av_scene3d::material::Material) {
    let mm = inst.as_mesh_and_material().expect("mesh and material");
    // SAFETY: material 0 of the live instance.
    let m = unsafe { (*mm.material_mut(0)).clone() };
    (inst.get_properties(), inst.get_draw_attributes(), m)
}

fn k3(instance_id: u32) -> (u32, u32, u32) {
    (0x5ad0_e817, 0xbadb_57f1, instance_id)
}

/// A live model maker: the loader's cross-zoom memo on, as `Init` outside the deterministic mode.
fn live_model_maker() -> crate::model_maker::ModelMaker {
    let mm = crate::model_maker::ModelMaker::new();
    mm.port_res_memo.set_enabled(true);
    mm.port_res_memo.set_persistent(true);
    mm
}

/// Behaviour: zoom 4 -> 3 -> 4 in live play. The zoom-4 instance the occupant drops (parked before `RemoveAll`, through the model maker as `LoadOccupantModelsForZoomAndRotation` does) comes back for the same resource at zoom 4 without a new `GetModelInstance`. It is restored to the state a fresh instance has (properties, draw attributes, materials), detached by `RemoveAll` (no owner), and handed out once only.
/// Why: B0444; rebuilding every instance and shadow on each zoom took 141-291 ms of one commit tick.
#[test]
fn a_zoom_back_reuses_the_occupants_model_restored_to_pristine() {
    let mm = live_model_maker();
    assert!(mm.port_occupant_cache_on());
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let (res4, res3) = (model(), model());
    // Zoom 4: a fresh instance, shown and changed by AddModel's callers.
    let z4 = fresh_instance(&res4, 10);
    let pristine = state(&z4);
    mm.port_occupant_cache.borrow_mut().note_fresh(&z4, &res4, k3(4));
    let owner: Rc<dyn Object> = occ.clone();
    z4.set_owner(Some(&owner));
    dirty(&*z4);
    let po = ::av_lib::placeable_object::PlaceableObject3D::new() as Rc<dyn PlaceableObject3DInterface>;
    po.add_model(Some(&z4));
    // Zoom 3: the occupant's ids differ, so its zoom-4 models are parked and removed.
    mm.port_park_models(&occ, &po);
    po.remove_all();
    assert_eq!(mm.port_occupant_cache.borrow().parked_len(), 1);
    assert!(mm.port_occupant_cache.borrow_mut().take(&occ, &res3, k3(3)).is_none(), "zoom 3: a new model");
    // Back to zoom 4: the same instance, as fresh (only the cache holds it now).
    let z4_weak = Rc::downgrade(&z4);
    drop(z4);
    let back = mm.port_occupant_cache.borrow_mut().take(&occ, &res4, k3(4)).expect("zoom 4: reused");
    assert!(z4_weak.upgrade().is_some_and(|z| Rc::ptr_eq(&back, &z)));
    assert_eq!(state(&back), pristine, "restored to what GetModelInstance gave");
    assert!(back.get_owner().is_none(), "RemoveAll detached it; AddModel sets the owner again");
    assert!(mm.port_occupant_cache.borrow_mut().take(&occ, &res4, k3(4)).is_none(), "handed out once");
    assert_eq!(mm.port_occupant_cache.borrow().model_hits, 1);
    // Shown again and dropped again: parked again (it is known as fresh once more).
    dirty(&*back);
    po.add_model(Some(&back));
    mm.port_park_models(&occ, &po);
    po.remove_all();
    drop(back);
    let again = mm.port_occupant_cache.borrow_mut().take(&occ, &res4, k3(4)).expect("second visit");
    assert_eq!(state(&again), pristine);
}

/// Behaviour: a parked instance is given back only to the same live occupant, for the very resource
/// object `GetResource` answers now, while nobody else holds it; another occupant, a reloaded
/// resource, a held instance or a demolished occupant all miss (and a fresh model is built).
/// Why: B0444; a reused instance must never show a stale or another occupant's model.
#[test]
fn the_model_cache_misses_on_any_other_occupant_resource_or_holder() {
    let res = model();
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let other = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let park = |c: &mut PortOccupantModelCache, o: &Rc<dyn OccupantInterface>, r: &Rc<dyn ResModelInterface>| {
        let i = fresh_instance(r, 1);
        c.note_fresh(&i, r, k3(1));
        c.park(o, &[Some(i.clone())]);
        i
    };
    let mut c = PortOccupantModelCache::default();
    let _i = park(&mut c, &occ, &res);
    assert!(c.take(&other, &res, k3(1)).is_none(), "another occupant");
    let reloaded = model();
    assert!(c.take(&occ, &reloaded, k3(1)).is_none(), "the resource was reloaded");
    assert_eq!(c.parked_len(), 0, "a stale entry is dropped on the miss");
    let held = park(&mut c, &occ, &res);
    assert!(c.take(&occ, &res, k3(1)).is_none(), "still held elsewhere (the renderer)");
    drop(held);
    // A demolished occupant: its parked models are never handed to whatever comes next.
    let gone = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    drop(park(&mut c, &gone, &res));
    drop(gone);
    let newcomer = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    assert!(c.take(&newcomer, &res, k3(1)).is_none());
    // An instance the cache did not see built (a placeholder, an animated model) is not parked.
    let unknown = fresh_instance(&res, 1);
    c.park(&occ, &[Some(unknown)]);
    assert!(c.take(&occ, &res, k3(1)).is_none());
}

/// Behaviour: the cache never holds more than [`PORT_OCCUPANT_CACHE_MAX`] parked instances or shadow
/// sources; the oldest go first.
/// Why: B0444; a long session visiting every zoom and rotation must stay bounded in memory.
#[test]
fn the_occupant_cache_is_bounded() {
    let res = model();
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let mut c = PortOccupantModelCache::default();
    let n = PORT_OCCUPANT_CACHE_MAX + 5;
    for i in 0..n {
        let inst = fresh_instance(&res, 1);
        c.note_fresh(&inst, &res, k3(i.trunc::<u32>()));
        c.park(&occ, &[Some(inst)]);
        assert!(c.parked_len() <= PORT_OCCUPANT_CACHE_MAX);
    }
    assert!(c.take(&occ, &res, k3(0)).is_none(), "the oldest was evicted");
    assert!(c.take(&occ, &res, k3(n.trunc::<u32>() - 1)).is_some(), "the newest is kept");
    for z in 0..n {
        c.put_shadow(&occ, (z.trunc::<i32>(), 0, 0, false, 5, 0, 0, 1, 0, 0), None);
        assert!(c.shadow_len() <= PORT_OCCUPANT_CACHE_MAX);
    }
}

/// Behaviour: a shadow source (its model bounds and extracted meshes) is reused for the same live occupant at the same zoom and rotation only while every other input matches: orientation, night flag, render level, view scale, shadow minimum and the model id. Any change, another occupant or a dead one is a miss.
/// Why: B0444; 39% of the zoom commit was shadow creation re-extracting the same meshes.
#[test]
fn the_shadow_cache_misses_when_any_input_changes() {
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let mut c = PortOccupantModelCache::default();
    let sig = (4, 1, 2, false, 5, 1.0f32.to_bits(), 0.5f32.to_bits(), 0x1234, 0x5ad0_e817, 0xbadb_57f1);
    let src = PortShadowSource {
        bounds: BoundingBox { min: Vector3 { x: 0.0, y: 0.0, z: 0.0 }, max: Vector3 { x: 1.0, y: 2.0, z: 3.0 } },
        meshes: Rc::new(vec![PortShadowMesh {
            tex: None,
            n: 3,
            verts: vec![Vector3 { x: 0.0, y: 0.0, z: 0.0 }; 3],
            uvs: vec![Vector2 { x: 0.0, y: 0.0 }; 3],
        }]),
    };
    c.put_shadow(&occ, sig, Some(src));
    let hit = c.shadow(&occ, &sig).expect("same inputs").expect("a shadow");
    assert_eq!((hit.meshes.len(), hit.bounds.max.y), (1, 2.0));
    let mut night = sig;
    night.3 = true;
    assert!(c.shadow(&occ, &night).is_none(), "day/night flag changed");
    c.put_shadow(&occ, sig, None);
    assert!(matches!(c.shadow(&occ, &sig), Some(None)), "a kept 'no shadow' answer");
    let mut z3 = sig;
    z3.0 = 3;
    assert!(c.shadow(&occ, &z3).is_none(), "another zoom");
    let mut upgraded = sig;
    upgraded.7 = 0x9999;
    assert!(c.shadow(&occ, &upgraded).is_none(), "another model id");
    let other = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    assert!(c.shadow(&other, &sig).is_none());
    assert_eq!(c.shadow_hits, 2);
}

/// Behaviour: the model maker drops the whole per-occupant cache on a day/night flip, the low-memory unload (`UnloadUnnecessaryModels`), and the model maker's and the loader's `Shutdown` (city close), releasing every parked instance.
/// Why: B0444; nothing parked may outlive the lighting mode, a memory warning or the city.
#[test]
fn the_occupant_cache_is_dropped_on_flip_low_memory_and_close() {
    let res = model();
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    for how in ["flip", "low memory", "model maker shutdown", "loader shutdown"] {
        let mm = Rc::new(live_model_maker());
        let inst = fresh_instance(&res, 1);
        mm.port_occupant_cache.borrow_mut().note_fresh(&inst, &res, k3(1));
        mm.port_occupant_cache.borrow_mut().park(&occ, &[Some(inst.clone())]);
        let weak = Rc::downgrade(&inst);
        drop(inst);
        assert!(weak.upgrade().is_some(), "{how}: parked");
        mm.port_occupant_cache.borrow_mut().put_shadow(&occ, (4, 0, 0, false, 5, 0, 0, 1, 0, 0), None);
        match how {
            "flip" => {
                mm.port_note_lighting_mode(false);
                mm.port_note_lighting_mode(true);
            }
            "low memory" => {
                mm.needs_unload.set(1);
                mm.unload_unnecessary_models_with(Some(1), || {});
            }
            "model maker shutdown" => {
                mm.shutdown();
            }
            _ => {
                let mut l = ModelBackgroundLoader::new();
                l.model_maker = Some(mm.clone());
                l.initialized = true;
                l.shutdown();
            }
        }
        assert!(weak.upgrade().is_none(), "{how}: released");
        let c = mm.port_occupant_cache.borrow();
        assert_eq!((c.parked_len(), c.shadow_len()), (0, 0), "{how}");
    }
}

/// Behaviour: in the deterministic mode, and whenever the loader's cross-zoom memo is off (the
/// constructor, the tests' default), the cache is off: nothing is parked, so every zoom change
/// rebuilds the models and shadows exactly as the original does.
/// Why: the deterministic mode must stay the original's call for call.
#[test]
fn the_occupant_cache_is_off_outside_live_play() {
    let res = model();
    let occ = Rc::new(StubOccupant) as Rc<dyn OccupantInterface>;
    let po = ::av_lib::placeable_object::PlaceableObject3D::new() as Rc<dyn PlaceableObject3DInterface>;
    let constructor = crate::model_maker::ModelMaker::new();
    assert!(!constructor.port_occupant_cache_on(), "the constructor: off");
    let inst = fresh_instance(&res, 1);
    constructor.port_occupant_cache.borrow_mut().note_fresh(&inst, &res, k3(1));
    po.add_model(Some(&inst));
    constructor.port_park_models(&occ, &po);
    assert_eq!(constructor.port_occupant_cache.borrow().parked_len(), 0);
    let live = live_model_maker();
    let was = framework::clock::deterministic();
    framework::clock::set_deterministic(true);
    let on = live.port_occupant_cache_on();
    live.port_occupant_cache.borrow_mut().note_fresh(&inst, &res, k3(1));
    live.port_park_models(&occ, &po);
    framework::clock::set_deterministic(was);
    assert!(!on, "the deterministic mode: off");
    assert_eq!(live.port_occupant_cache.borrow().parked_len(), 0);
}

/// Behaviour: the idle prewarm targets every other zoom level in distance order from any zoom, and
/// stops before the memo nears [`PORT_MEMO_MAX_MODELS`] ([`PORT_PREWARM_MEMO_HEADROOM`]) rather than
/// make it start over.
/// Why: B0444; zooming two or more levels used to find cold models and textures and showed the
/// stretched old zoom for several staging ticks.
#[test]
fn the_idle_prewarm_walks_every_zoom_nearest_first() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    for (zoom, want) in [(0, vec![1, 2, 3, 4]), (4, vec![3, 2, 1, 0]), (1, vec![2, 0, 3, 4]), (2, vec![3, 1, 4, 0])] {
        l.zoom = zoom;
        l.port_prewarm_restart();
        assert_eq!(l.port_prewarm_targets, want, "zoom {zoom}");
    }
    // Every target is visited, each tick within the slice, and a pan frame yields at once.
    l.tasks.clear();
    l.zoom = 2;
    l.port_view = (GridRect { x1: -100, y1: -100, x2: 100, y2: 100 }, GridPoint { x: 0, y: 0 }, 64);
    l.port_prewarm_restart();
    let mut seen = Vec::new();
    let mut ticks = 0;
    while let Some(&z) = l.port_prewarm_targets.first() {
        if seen.last() != Some(&z) {
            seen.push(z);
        }
        crate::render_3d::port_note_pan_frame();
        let cells = l.port_prewarm_cells;
        assert_eq!(tick(&mut l, &now), 0, "a pan frame: no prewarm");
        assert_eq!(l.port_prewarm_cells, cells);
        let took = tick(&mut l, &now);
        assert!(took <= PORT_PREWARM_SLICE_US / 1000 + 1, "{took} ms");
        ticks += 1;
        assert!(ticks < 5000);
    }
    assert_eq!(seen, vec![3, 1, 4, 0], "all four other zooms, nearest first");
    // A memo near its bound: the far zooms are left alone.
    {
        let _b = MemoBuilding::new(&l.port_memo);
        for i in 0..PORT_PREWARM_MEMO_HEADROOM.trunc::<u32>() {
            l.port_memo.res_model(&key(1000 + i), || None);
        }
    }
    l.port_prewarm_restart();
    assert!(!l.port_prewarm_targets.is_empty());
    tick(&mut l, &now);
    assert!(l.port_prewarm_targets.is_empty(), "stopped at the headroom");
    assert!(l.port_memo.len() < PORT_MEMO_MAX_MODELS);
    set_fake_ticks(None);
}

/// Behaviour: a staging tick whose preparation found only memo hits (warm models and textures) may
/// run to [`PORT_STAGE_WARM_SLICE_US`], so the screen is staged and committed in the tick the zoom
/// started; one model loaded or one texture warmed (a cold screen), or nothing prepared yet, keeps
/// the [`PORT_STAGE_SLICE_US`] slice.
/// Why: B0444; even with everything warm, the 4 ms slice spread a screen over several ticks of
/// stretched old-zoom textures before the swap.
#[test]
// The bound on the constant is the property under test.
#[allow(clippy::assertions_on_constants)]
fn a_warm_staging_tick_may_run_on_to_commit_at_once() {
    let mut l = ModelBackgroundLoader::new();
    l.port_set_live(true);
    let base = PORT_STAGE_SLICE_US;
    let mark = l.port_memo.warmth_mark();
    assert_eq!(l.port_stage_limit_us(base, mark), base, "nothing prepared yet");
    assert!(l.port_memo.prewarm(&key(1), || Some(model())), "cold: a load");
    let cold = mark;
    assert_eq!(l.port_stage_limit_us(base, cold), base, "a cold tick keeps the slice");
    let mark = l.port_memo.warmth_mark();
    assert!(!l.port_memo.prewarm(&key(1), || unreachable!("warm")));
    assert_eq!(l.port_stage_limit_us(base, mark), PORT_STAGE_WARM_SLICE_US, "hits only");
    assert!(PORT_STAGE_WARM_SLICE_US <= 30_000, "bounded so a warm screen commits on Frame 0");
    assert!(l.port_memo.prewarm(&key(2), || None));
    assert_eq!(l.port_stage_limit_us(base, mark), base, "one cold key ends the run-on");
    // Off outside live play (the slice is 0 there).
    assert_eq!(l.port_stage_limit_us(0, mark), 0);
}

// ---------------------------------------------------------------------------------------------
// Retina HiDPI LOD (port-only, live play): models one zoom more detailed than the camera's.
// ---------------------------------------------------------------------------------------------

/// The base instance of the test occupant's model property: `GetAllModelInstanceIDs` adds `rot4 << 4` and `lod << 8`, so the LOD is the id's second nibble.
const RETINA_BASE: u32 = 0x1234_0000;

/// An occupant with the model property 0x27812821 {3D type, group, base} and, if given, the zoom
/// mask 0x0abfc024 and the model class 0xea123cef.
fn retina_occupant(mask: Option<u32>, class: Option<u32>) -> Rc<dyn OccupantInterface> {
    let h = ::av_lib::property::PropertyHolder::new().into_rc();
    let hd: &dyn PropertyHolderInterface = &*h;
    ::av_lib::property::PropertyHelp::set_property_value_uint32_array(
        hd,
        0x2781_2821,
        &[0x5ad0_e817, 0xbadb_57f1, RETINA_BASE],
    );
    if let Some(m) = mask {
        ::av_lib::property::PropertyHelp::set_property_value_uint32(hd, 0x0abf_c024, m);
    }
    if let Some(c) = class {
        ::av_lib::property::PropertyHelp::set_property_value_uint32_array(hd, 0xea12_3cef, &[c]);
    }
    Rc::new(HolderOccupant(h as Rc<dyn PropertyHolderInterface>))
}

/// The model ids the loader and the model maker compute for `occ` at the camera's `zoom`
/// (rotation 0), through `port_model_zoom`.
fn retina_ids(occ: &Rc<dyn OccupantInterface>, zoom: i32) -> Vec<u32> {
    let mut ids = vec![0; 4];
    let (mut t, mut g) = (0u32, 0u32);
    crate::model_maker_utils::get_all_model_instance_ids(
        &mut ids,
        None,
        occ,
        crate::model_maker::port_model_zoom(&**occ, zoom),
        0,
        0,
        false,
        0,
        &mut t,
        &mut g,
    );
    ids
}

static RETINA_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `f` with the Retina LOD toggle set to `on`, then turns it off again.
fn with_retina<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let _guard = RETINA_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::model_maker::set_port_retina_lod(on);
    let r = f();
    crate::model_maker::set_port_retina_lod(false);
    r
}

/// Behaviour: on, camera zooms 0..=4 take the models of zooms 1, 2, 3, 4, 4; off, each zoom uses its own. An occupant whose zoom mask leaves out either zoom keeps the camera's: one hidden at that zoom stays hidden (`GetAllModelInstanceIDs` returns no id), and one shown keeps a model. Out-of-range zooms pass through.
/// Why: a 2x backing scale draws each model with the pixels of the next zoom's textures; the mask is the occupant's own per-zoom visibility and must not change.
#[test]
fn retina_lod_maps_each_camera_zoom_to_the_next_model_zoom() {
    use crate::model_maker::port_retina_model_zoom as m;
    assert_eq!((0..=4).map(|z| m(z, true, None)).collect::<Vec<_>>(), vec![1, 2, 3, 4, 4]);
    assert_eq!((0..=4).map(|z| m(z, false, None)).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
    // Mask 0b00111 (zooms 1-3): zoom 3 (index 2) can not borrow zoom 4's model.
    assert_eq!((0..=4).map(|z| m(z, true, Some(0b00111))).collect::<Vec<_>>(), vec![1, 2, 2, 3, 4]);
    // Mask 0b11110 (hidden at zoom 1): zoom 1 must not borrow zoom 2's visible model.
    assert_eq!(m(0, true, Some(0b11110)), 0);
    assert_eq!((m(-1, true, None), m(5, true, None)), (-1, 5));
}

/// Behaviour: the toggle defaults to off and reads off in the deterministic mode even when set. On an occupant, the model ids follow the mapping (LOD nibble 1, 2, 3, 4, 4), a hidden zoom stays without ids, and an animated model class keeps the camera's zoom.
/// Why: automated runs and the differential tests must see the original's models.
#[test]
fn retina_lod_is_off_by_default_and_in_the_deterministic_mode() {
    let occ = retina_occupant(None, None);
    let lod = |ids: Vec<u32>| ids.iter().map(|i| (i >> 8) & 0xf).collect::<Vec<_>>();
    let off: Vec<_> = with_retina(false, || {
        assert!(!crate::model_maker::port_retina_lod(), "default off");
        (0..=4).flat_map(|z| lod(retina_ids(&occ, z))).collect()
    });
    assert_eq!(off, vec![0, 1, 2, 3, 4]);
    let on: Vec<_> = with_retina(true, || (0..=4).flat_map(|z| lod(retina_ids(&occ, z))).collect());
    assert_eq!(on, vec![1, 2, 3, 4, 4]);
    let was = framework::clock::deterministic();
    framework::clock::set_deterministic(true);
    let det: Vec<_> = with_retina(true, || {
        assert!(!crate::model_maker::port_retina_lod(), "deterministic: off");
        (0..=4).flat_map(|z| lod(retina_ids(&occ, z))).collect()
    });
    framework::clock::set_deterministic(was);
    assert_eq!(det, vec![0, 1, 2, 3, 4]);
    // Hidden at zoom 1 (mask without bit 0): still no model there with the toggle on.
    let hidden = retina_occupant(Some(0b11110), None);
    assert!(with_retina(true, || retina_ids(&hidden, 0)).is_empty());
    assert_eq!(with_retina(true, || lod(retina_ids(&hidden, 1))), vec![2]);
    // An animated class keeps the camera's zoom.
    let anim = retina_occupant(None, Some(0xea12_3be1));
    assert_eq!(with_retina(true, || lod(retina_ids(&anim, 2))), vec![2]);
}

/// Behaviour: with the toggle on, camera zooms 4 and 5 (3 and 4) ask for the very same ids, so `LoadOccupantModelsForZoomAndRotation` keeps the occupant's models (and shadow) between them. The placeable's "created for" mask stays the camera's zoom (`AddModels` writes `1 << zoom`), so `LoadResourcesForOccupant`'s check still skips a placeable built for the camera's zoom.
/// Why: no reload and no missing shadow on the zoom 4 <-> 5 switch.
#[test]
fn retina_lod_zoom_4_and_5_share_the_models() {
    let occ = retina_occupant(None, None);
    let (z3, z4) = with_retina(true, || (retina_ids(&occ, 3), retina_ids(&occ, 4)));
    assert_eq!(z3, z4);
    assert_eq!(z3, vec![RETINA_BASE + (4 << 8)]);
    let (o3, o4) = with_retina(false, || (retina_ids(&occ, 3), retina_ids(&occ, 4)));
    assert_ne!(o3, o4, "off: zoom 4 and 5 differ");
}

/// Behaviour: the staging, the idle prewarm (`port_prewarm_occupant`) and the prefetch (`LoadResourcesForOccupant`) load exactly the ids the model maker builds with the toggle on (camera zoom 3 -> model zoom 4), so `AddModel` finds them warm: no cache miss.
/// Why: a prewarm of the camera's zoom would leave every Retina model cold.
#[test]
fn retina_lod_prewarm_and_prefetch_warm_the_bumped_keys() {
    let occ = retina_occupant(None, None);
    let want = key(RETINA_BASE + (4 << 8));
    let l = ModelBackgroundLoader::new();
    l.port_memo.set_enabled(true);
    let n = with_retina(true, || l.port_prewarm_occupant(&occ, 3, 0));
    assert_eq!(n, 1, "one key");
    {
        let _b = MemoBuilding::new(&l.port_memo);
        assert!(l.port_memo.res_model(&want, || unreachable!("warm: no lookup")).is_none(), "warm (missing in rm)");
    }
    assert_eq!(l.port_memo.len(), 1);
    // The original's prefetch asks for the same key.
    let mut l2 = ModelBackgroundLoader::new();
    let asked = std::cell::RefCell::new(Vec::new());
    with_retina(true, || {
        l2.load_resources_with(&occ, 3, 0, |k| {
            asked.borrow_mut().push(*k);
            None
        });
    });
    assert_eq!(asked.into_inner(), vec![want]);
    // Off: the camera's own zoom.
    let l3 = ModelBackgroundLoader::new();
    l3.port_memo.set_enabled(true);
    l3.port_prewarm_occupant(&occ, 3, 0);
    let _b = MemoBuilding::new(&l3.port_memo);
    assert!(l3.port_memo.res_model(&key(RETINA_BASE + (3 << 8)), || unreachable!("warm")).is_none());
}

// ---------------------------------------------------------------------------------------------
// Live play: the zoom's dry cut (on-screen cells committed inside PostViewZoom, off-screen deferred).
// ---------------------------------------------------------------------------------------------

/// The dry cut's stand-in viewport: the cells with x >= 0.
fn right_half(_: &ModelBackgroundLoader, c: GridPoint<i32>) -> bool {
    c.x >= 0
}

/// Behaviour: the dry cut queues the screen, commits every on-screen cell in that one call (one
/// renderer signal) and moves the off-screen ones, in the spiral's order, to the deferred queue;
/// they count as handled for the screen. The commit reuses the occupant lists the spiral queried in
/// the same call (same occupant manager state, no message pumped in between). Later ticks feed the
/// deferred cells back into the pending list and build them, querying again, with no further
/// renderer signal, until none is left. Why: measured with `AVENUE_FRAME_LOG=1`, the square spiral
/// held 4-6x more cells than the viewport (175-240 ms commits), and a staging past its warm slice
/// drew the old zoom's models for two frames (texture popping); the zoom must be a dry cut.
#[test]
fn the_dry_cut_commits_the_screen_at_once_and_defers_the_offscreen_cells() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.view_radius_cells = 4;
    set_fake_ticks(Some(now.get()));
    l.port_dry_cut_zoom_commit_with(u32::MAX, right_half);
    let screen = l.port_visible_cells.expect("the spiral left the screen in the dry cut");
    let deferred = l.port_deferred_offscreen_cells.len();
    assert!(deferred > 0 && l.port_cells_built > 0, "both halves: {deferred} deferred");
    assert!(l.port_deferred_offscreen_cells.iter().all(|c| c.x < 0), "only off-screen cells deferred");
    assert_eq!(l.port_cells_built + deferred as u64, screen, "every screen cell built or deferred");
    // The commit builds from the lists the spiral just queried (`port_dry_cut_lists`): no second
    // `GetOccupantsByStandardCityCells` per on-screen cell while building.
    assert_eq!(swaps.get(), 0, "the dry cut reuses the spiral's occupant lists");
    assert!(!l.port_visible_loading(), "the screen is done");
    assert!(crate::render_3d::port_take_zoom_load_batch(), "one redraw");
    // The trickle builds the deferred cells and never signals the renderer.
    let before = swaps.get();
    let mut ticks = 0;
    while !l.port_deferred_offscreen_cells.is_empty() {
        let took = tick(&mut l, &now);
        assert!(took <= PORT_PAN_FRAME_BUDGET_US / 1000 + 2, "trickle tick: {took} ms");
        assert!(!crate::render_3d::port_take_zoom_load_batch(), "the trickle does not signal");
        ticks += 1;
        assert!(ticks < 10_000);
    }
    for _ in 0..200 {
        if !l.loaded_cells.is_empty() {
            tick(&mut l, &now);
        }
    }
    set_fake_ticks(None);
    assert!(swaps.get() - before >= deferred.trunc::<u32>(), "the deferred cells are built");
}

/// Behaviour: a new zoom or rotation, a refocus, a cancel or the city closing empties the deferred
/// off-screen cells and their count.
/// Why: they belong to the previous spiral; the next one queues whatever still needs models.
#[test]
fn a_new_load_cancel_or_close_drops_the_deferred_cells() {
    for how in ["zoom", "refocus", "cancel", "close"] {
        let now = Rc::new(Cell::new(1000u32));
        let swaps = Rc::new(Cell::new(0u32));
        let mut l = live_loader(&now, &swaps);
        l.view_radius_cells = 4;
        set_fake_ticks(Some(now.get()));
        l.port_dry_cut_zoom_commit_with(u32::MAX, right_half);
        assert!(!l.port_deferred_offscreen_cells.is_empty() && l.port_cells_deferred > 0, "{how}");
        let rect = GridRect { x1: -100, y1: -100, x2: 100, y2: 100 };
        match how {
            "zoom" => {
                let mode = l.tunables_mode.cast_signed();
                l.start_loading_with(3, 0, &rect, &GridPoint { x: 0, y: 0 }, mode, 1024, true);
            }
            "refocus" => l.refocus_load_to_new_view_location(&rect, &GridPoint { x: 5, y: 5 }),
            "cancel" => l.cancel_all_load_tasks(),
            _ => {
                l.initialized = true;
                l.shutdown();
            }
        }
        set_fake_ticks(None);
        assert!(l.port_deferred_offscreen_cells.is_empty() && l.port_cells_deferred == 0, "{how}: dropped");
        let _ = crate::render_3d::port_take_zoom_load_batch();
    }
}

/// Behaviour: the partition keeps the cells already prepared and the on-screen ones in the pending
/// list in order, and appends the rest to the deferred queue in order.
#[test]
fn the_partition_keeps_the_spiral_order() {
    let mut l = ModelBackgroundLoader::new();
    l.loaded_cells = (-3..3).map(|x| GridPoint { x, y: 0 }).collect();
    l.port_stage_prepared = 1;
    assert_eq!(l.port_defer_offscreen_cells(right_half), 2);
    let kept: Vec<i32> = l.loaded_cells.iter().map(|c| c.x).collect();
    assert_eq!(kept, vec![-3, 0, 1, 2], "the prepared cell stays even off screen");
    let deferred: Vec<i32> = l.port_deferred_offscreen_cells.iter().map(|c| c.x).collect();
    assert_eq!(deferred, vec![-2, -1]);
    assert_eq!(l.port_cells_deferred, 2);
}

/// Behaviour: outside live play (the constructor, the deterministic mode) the dry cut does
/// nothing; without view utilities every cell counts as on screen, so nothing is deferred.
/// Why: the deterministic mode keeps the original's ticks; the unit tests have no viewport.
#[test]
fn the_dry_cut_is_live_only_and_defers_nothing_without_a_viewport() {
    let now = Rc::new(Cell::new(1000u32));
    let mut orig = loading_view(false, &now);
    assert_eq!(orig.port_dry_cut_zoom_commit(), 0);
    assert_eq!(orig.port_cells_queued, 0, "untouched");
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    set_fake_ticks(Some(now.get()));
    l.port_dry_cut_zoom_commit();
    set_fake_ticks(None);
    assert!(l.port_deferred_offscreen_cells.is_empty());
    assert!(l.port_cells_built > 0 && !l.port_visible_loading(), "the whole screen committed");
    let _ = crate::render_3d::port_take_zoom_load_batch();
}

// ---------------------------------------------------------------------------------------------
// Live play: instant proxy zoom swap & off-screen trickle prewarm interleaving.
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct ProxyTestDriver {
    slots: std::cell::RefCell<std::collections::HashSet<u64>>,
}

impl crate::render_3d::PortStaticSceneDriver for ProxyTestDriver {
    fn begin_static_scene_capture(&self, _: [[f32; 4]; 4]) {}
    fn end_static_scene_capture(&self) -> bool {
        false
    }
    fn has_retained_static_scene(&self) -> bool {
        self.slots.borrow().contains(&0)
    }
    fn invalidate_static_scene(&self) {
        self.slots.borrow_mut().clear();
    }
    fn replay_static_scene(&self, _: [[f32; 4]; 4], _: [[f32; 4]; 4]) -> bool {
        false
    }
    fn begin_static_scene_capture_slot(&self, slot: u64, _: [[f32; 4]; 4]) {
        self.slots.borrow_mut().insert(slot);
    }
    fn end_static_scene_capture_slot(&self) -> bool {
        true
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        self.slots.borrow().contains(&slot)
    }
    fn invalidate_static_scene_slot(&self, slot: u64) {
        self.slots.borrow_mut().remove(&slot);
    }
    fn replay_static_scene_slot(&self, slot: u64, _: [[f32; 4]; 4], _: [[f32; 4]; 4]) -> bool {
        self.slots.borrow().contains(&slot)
    }
}

/// Behaviour: when the target zoom slot is uncached but a clean resident neighbour VRAM slot
/// covers/overlaps the view, `port_dry_cut_zoom_commit` does zero synchronous cell work and enters
/// non-blocking proxy swap mode (`port_proxy_swap`); subsequent ticks stream only on-screen cells
/// in tight budgeted slices (deferring off-screen cells), and once every on-screen cell finishes
/// swapping the proxy ends and triggers a full view update for crisp native capture. Deterministic
/// mode never enters proxy swap.
/// Why: eliminates the 250-355 ms first-visit / pan-miss zoom freeze while streaming native models
/// smoothly at 60-120 FPS.
#[test]
fn proxy_zoom_skips_blocking_dry_cut_and_streams_visible_cells_in_budgeted_ticks() {
    use crate::camera_control::CameraMode;
    use crate::render_3d::{
        PortStaticSceneDriver, PortStaticSlotState, Render3D, port_static_slot_key, set_port_live_render,
        set_port_static_scene_driver,
    };
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    {
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut v = cell.borrow_mut();
        v.city_width = 2048.0;
        v.city_depth = 2048.0;
        // Frustum corners projecting onto ground [400, 400]..[800, 800].
        v.view_corners[0] = [400.0, 100.0, 400.0];
        v.view_corners[3] = [800.0, 100.0, 400.0];
        v.view_corners[4] = [400.0, 0.0, 800.0];
        v.view_corners[7] = [800.0, 0.0, 800.0];
    }
    assert!(r.port_static_needed_region().is_some(), "valid classic frustum");
    r.full_view_update.set(false);
    r.backing_store_valid.set(true);
    let drv = Rc::new(ProxyTestDriver::default());
    let proxy_key = port_static_slot_key(CameraMode::Classic, 2, 0);
    r.port_static_slots.borrow_mut().insert(proxy_key, PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true));
    drv.slots.borrow_mut().insert(proxy_key);
    struct ResetGlobals;
    impl Drop for ResetGlobals {
        fn drop(&mut self) {
            set_fake_ticks(None);
            framework::clock::set_deterministic(false);
            set_port_live_render(None);
            set_port_static_scene_driver(None);
        }
    }
    let _reset = ResetGlobals;
    set_port_static_scene_driver(Some(drv as Rc<dyn PortStaticSceneDriver>));
    set_port_live_render(Some(&r));

    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.zoom = 3;
    l.rotation = 0;
    l.view_radius_cells = 4;

    // Frame 0: dry cut skips synchronous commit and activates proxy swap.
    set_fake_ticks(Some(now.get()));
    let t0 = now.get();
    l.port_dry_cut_zoom_commit();
    assert_eq!(now.get() - t0, 0, "zero synchronous work in PostViewZoom");
    assert_eq!((l.port_cells_queued, l.port_cells_built), (0, 0));
    assert!(l.port_vram_swap && l.port_proxy_swap, "proxy swap active");
    assert!(r.port_any_swap_pending(), "renderer tracks active proxy swap");

    // Subsequent ticks stream only on-screen cells (x >= 0) within tight per-frame budget.
    let budget_ms = (PORT_THREAD_WINDOW_US + PORT_PROXY_PROCESS_WINDOW_US) / 1000 + 2;
    let mut ticks = 0;
    while l.port_proxy_swap {
        let start = now.get();
        l.port_proxy_swap_tick_with(right_half);
        let took = now.get() - start;
        assert!(took <= budget_ms, "proxy tick {ticks}: {took} ms > {budget_ms} ms");
        ticks += 1;
        assert!(ticks < 1000, "proxy swap never finished");
    }
    set_fake_ticks(None);
    assert!(ticks > 1, "spread across multiple budgeted ticks");
    assert!(!l.port_vram_swap && !l.port_proxy_swap, "proxy swap finished");
    assert!(l.loaded_cells.is_empty(), "every queued on-screen cell was built before ending proxy");
    assert!(!l.port_visible_loading(), "visible screen done");
    assert!(!l.port_deferred_offscreen_cells.is_empty(), "off-screen cells deferred during proxy swap");
    assert!(l.port_deferred_offscreen_cells.iter().all(|c| c.x < 0));
    assert!(!r.port_any_swap_pending(), "renderer left proxy swap");
    assert!(r.full_view_update.get() && !r.backing_store_valid.get(), "triggered native capture");

    // Deterministic mode never uses proxy swap.
    let mut det = loading_view(false, &now);
    det.zoom = 3;
    det.rotation = 0;
    framework::clock::set_deterministic(true);
    assert_eq!(det.port_dry_cut_zoom_commit(), 0);
    assert!(!det.port_proxy_swap && !det.port_vram_swap);
    framework::clock::set_deterministic(false);

    set_port_live_render(None);
    set_port_static_scene_driver(None);
}

/// Behaviour: once the current zoom's visible screen is already loaded and only far off-screen
/// cells remain in `tasks`, live ticks interleave adjacent-zoom prewarming within the same
/// per-frame budget so zoom±1 models and textures warm up without waiting for the entire city.
/// Why: on a large city, far off-screen cells can trickle for 10+ seconds; starving prewarm
/// until every off-screen cell finishes leaves adjacent zooms cold.
#[test]
fn offscreen_trickle_interleaves_adjacent_zoom_prewarming_within_budget() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    l.zoom = 2;
    l.view_radius_cells = 1000;
    l.port_view = (GridRect { x1: -100, y1: -100, x2: 100, y2: 100 }, GridPoint { x: 0, y: 0 }, 64);
    // Visible screen already done; far off-screen cells still in `tasks`.
    l.port_visible_cells = Some(0);
    l.port_prewarm_restart();
    assert_eq!(l.port_prewarm_targets, vec![3, 1, 4, 0]);
    for _ in 0..12 {
        let took = tick(&mut l, &now);
        assert!(took <= PORT_PAN_FRAME_BUDGET_US / 1000 + 1, "interleaved tick: {took} ms");
    }
    set_fake_ticks(None);
    assert!(swaps.get() > 0, "off-screen trickle still advances");
    assert!(l.port_prewarm_cells > 0, "adjacent zoom prewarm runs during off-screen trickle");
}

/// Runs the loader's ticks until nothing is left to load.
fn run_load_to_the_end(l: &mut ModelBackgroundLoader, now: &Cell<u32>) {
    for _ in 0..5000 {
        if l.tasks.is_empty()
            && l.loaded_cells.is_empty()
            && !l.has_messages
            && l.port_deferred_offscreen_cells.is_empty()
        {
            return;
        }
        tick(l, now);
    }
    panic!("the load did not finish");
}

/// Behaviour: a repeated pan over a view whose cells were built for the current zoom and rotation
/// queries no cell at all and builds nothing; a new zoom or rotation builds its view cleanly.
/// Why: every pan step restarted the load, which re-queried the occupants of every cell of the
/// view (about 17k cells, 10 ms commits every ~300 ms of panning) even when nothing was missing.
#[test]
fn a_repeated_pan_over_built_cells_queries_nothing_but_a_new_zoom_builds() {
    let now = Rc::new(Cell::new(1000u32));
    let swaps = Rc::new(Cell::new(0u32));
    let mut l = live_loader(&now, &swaps);
    let om = StubOccupantManager::none();
    l.occupant_manager = Some(om.clone());
    l.model_maker = Some(Rc::new(live_model_maker()));
    l.initialized = true;
    l.tasks.clear();
    let (rect, center) = (GridRect { x1: 0, y1: 0, x2: 11, y2: 11 }, GridPoint { x: 5, y: 5 });
    let mode = l.tunables_mode.cast_signed();
    set_fake_ticks(Some(now.get()));
    l.start_loading_with(2, 0, &rect, &center, mode, 1024, true);
    l.port_dry_cut_zoom_commit_with(u32::MAX, |_, _| true);
    run_load_to_the_end(&mut l, &now);
    assert!(l.port_built_cells.covers(0, 0, 11, 11), "every cell of the view was built");
    assert!(l.port_view_built(2, 0, &rect), "nothing left to build here");
    assert!(!l.port_view_built(2, 0, &GridRect { x1: 0, y1: 0, x2: 12, y2: 11 }), "a cell never built");
    assert!(!l.port_view_built(3, 0, &rect) && !l.port_view_built(2, 1, &rect), "another zoom or rotation");

    // The same view again (a pan that ends where it began): no cell is asked for its occupants.
    let queries = om.queries.get();
    l.start_loading_with(2, 0, &rect, &center, mode, 1024, true);
    l.port_dry_cut_zoom_commit_with(u32::MAX, |_, _| true);
    run_load_to_the_end(&mut l, &now);
    assert_eq!(om.queries.get(), queries, "no redundant cell query");
    assert_eq!(l.port_cells_built, 0, "no redundant cell commit");
    assert_eq!(l.port_cells_queued, 0, "the spiral queued nothing");

    // A pan to a view that is half new builds only the new cells.
    let shifted = GridRect { x1: 6, y1: 0, x2: 17, y2: 11 };
    l.start_loading_with(2, 0, &shifted, &GridPoint { x: 11, y: 5 }, mode, 1024, true);
    l.port_dry_cut_zoom_commit_with(u32::MAX, |_, _| true);
    run_load_to_the_end(&mut l, &now);
    assert_eq!(l.port_cells_built, 6 * 12, "only the six new columns");
    assert!(l.port_built_cells.covers(0, 0, 17, 11));

    // A new zoom starts over and builds every cell of its view.
    let before = l.port_built_cells.len();
    l.start_loading_with(3, 0, &rect, &center, mode, 1024, true);
    assert!(l.port_built_cells.is_empty() && before > 0, "the zoom's cells are not the old zoom's");
    l.port_dry_cut_zoom_commit_with(u32::MAX, |_, _| true);
    run_load_to_the_end(&mut l, &now);
    assert!(l.port_view_built(3, 0, &rect));
    assert!(om.queries.get() > queries, "the new zoom queried its cells");
    // The models were dropped (low memory, day/night): the next load builds every cell again.
    l.port_forget_built_cells();
    assert!(!l.port_view_built(3, 0, &rect));
    set_fake_ticks(None);
    let _ = crate::render_3d::port_take_zoom_load_batch();
}
