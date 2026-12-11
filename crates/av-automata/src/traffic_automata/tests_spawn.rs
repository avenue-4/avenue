//! The traffic manager's visible-area population pass (`populate_visible_area`, `sweep_visible_cells`) and its
//! response-dispatch queue (`dispatch_response_automata`, `update_response_list`), driven on a small fake city: a
//! traffic map over a 3 by 3 cell window, scripted random picks and a recording automata manager.
use super::*;
use crate::automata::AutomataTuningParams;
use av_iface::*;
use framework::random::RandomSuper;
use std::cell::{Cell, Ref, RefMut};
use std::collections::BTreeMap;

/// The address of the object behind a reference, to tell fake occupants apart.
fn addr<T: ?Sized>(rc: &Rc<T>) -> usize {
    Rc::as_ptr(rc).cast::<()>() as usize
}

/// An occupant that only has an identity.
struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {}

/// A road: a network occupant that has no path information (nothing can be spawned on it).
struct Road {
    occupant: Rc<dyn OccupantInterface>,
}
impl Road {
    fn new() -> Rc<Road> {
        Rc::new(Road { occupant: Rc::new(Occ) })
    }
}
impl Object for Road {}
impl FakeNetworkOccupantInterface for Road {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.occupant.clone())
    }
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        None
    }
}

/// One tile of a cell, chained to the next tile of the same cell.
struct Tile {
    occupant: Rc<dyn NetworkOccupantInterface>,
    next: Option<Rc<dyn TrafficTileInfo>>,
}
impl TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Some(self.occupant.clone())
    }
    fn automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        unreachable!()
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!()
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!()
    }
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        self.next.clone()
    }
}

/// The traffic map: a visible window, the tiles by cell, the cells asked for, and the roads around an occupant.
struct Net {
    rect: GridRect<i32>,
    tiles: RefCell<BTreeMap<(i32, i32), Rc<dyn TrafficTileInfo>>>,
    lookups: RefCell<Vec<(i32, i32)>>,
    roads: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
    road_queries: RefCell<Vec<(i32, i32, u32)>>,
}
impl Net {
    fn new(rect: GridRect<i32>) -> Rc<Net> {
        Rc::new(Net {
            rect,
            tiles: RefCell::default(),
            lookups: RefCell::default(),
            roads: RefCell::default(),
            road_queries: RefCell::default(),
        })
    }
    /// Gives every cell of the window one tile.
    fn fill_window(&self) {
        let mut tiles = self.tiles.borrow_mut();
        for z in self.rect.y1..=self.rect.y2 {
            for x in self.rect.x1..=self.rect.x2 {
                let t: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occupant: Road::new(), next: None });
                tiles.insert((x, z), t);
            }
        }
    }
    fn lookups(&self) -> Vec<(i32, i32)> {
        self.lookups.borrow().clone()
    }
}
impl Object for Net {}
impl FakeTrafficNetworkMapInterface for Net {
    fn get_visible_cell_rect(&self) -> GridRect<i32> {
        self.rect
    }
    fn get_tile_info_at_cell(&self, x: i32, z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.lookups.borrow_mut().push((x, z));
        self.tiles.borrow().get(&(x, z)).cloned()
    }
    fn get_surrounding_roads(
        &self,
        out: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        max_distance: i32,
        min_distance: i32,
        flags: u32,
    ) -> i32 {
        self.road_queries.borrow_mut().push((max_distance, min_distance, flags));
        out.extend(self.roads.borrow().iter().cloned());
        out.len().trunc::<i32>()
    }
}

/// An automaton that was handed out by the recording manager.
struct Auto;
impl Object for Auto {}
impl FakeAutomatonInterface for Auto {}

/// One recorded `dispatch_new`: the group, the occupants of both ends (by address) and the flags.
#[derive(Debug, PartialEq)]
struct Dispatched {
    group: u32,
    from: Option<usize>,
    to: Option<usize>,
    flags: u32,
}

/// The automata manager the traffic manager calls back: a fixed clock multiplier and a record of the dispatches.
struct Mgr {
    multiplier: Cell<f32>,
    dispatched: RefCell<Vec<Dispatched>>,
}
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {
    fn get_clock_multiplier(&self, _layer: AutomataManager_PopulateLayer) -> f32 {
        self.multiplier.get()
    }
    fn dispatch_new(
        &self,
        group: u32,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        flags: u32,
        _priority: u8,
        _key: &PersistResourceKey,
        _extra_flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let id = |l: &tDispatchLocation| l.occupant.as_ref().map(addr);
        self.dispatched.borrow_mut().push(Dispatched { group, from: id(from), to: id(to), flags });
        Some(Rc::new(Auto))
    }
}

/// The base manager part: the traffic map, the tuning parameters and a scripted random source.
struct Base {
    net: Rc<Net>,
    params: RefCell<AutomataTuningParams>,
    /// The values `random_uint32_uniform` returns, in order; the arguments it was called with.
    picks: RefCell<std::collections::VecDeque<u32>>,
    asked: RefCell<Vec<u32>>,
}
impl AutomataManagerBase for Base {
    fn view_bounds(&self) -> [f32; 4] {
        unreachable!()
    }
    fn traffic_automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        unreachable!()
    }
    fn f74(&self) -> bool {
        unreachable!()
    }
    fn random_uint32_uniform(&self, n: u32) -> u32 {
        self.asked.borrow_mut().push(n);
        self.picks.borrow_mut().pop_front().expect("a scripted random pick")
    }
    fn fa85(&self) -> bool {
        unreachable!()
    }
    fn default_automata_group(&self) -> u32 {
        unreachable!()
    }
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        Some(self.net.clone())
    }
    fn controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        unreachable!()
    }
    fn tuning_params(&self) -> Ref<'_, AutomataTuningParams> {
        self.params.borrow()
    }
    fn occupant_location(&self, occupant: Option<Rc<dyn OccupantInterface>>) -> Box<tDispatchLocation> {
        Box::new(tDispatchLocation { kind: 0, occupant, words: [0; 4] })
    }
    fn f20(&self) -> bool {
        unreachable!()
    }
    fn random(&self) -> RefMut<'_, RandomSuper> {
        unreachable!()
    }
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>> {
        unreachable!()
    }
    fn as_traffic(&self, _a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps> {
        unreachable!()
    }
    fn location_occupant(&self, _l: &tDispatchLocation) -> Option<Rc<dyn OccupantInterface>> {
        unreachable!()
    }
    fn base_handle_remove_network_occupant(&self, _o: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_new_building(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_remove_occupant(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_get_random_creation_point(
        &self,
        _g: u32,
        _c: &Vector3,
        _a: f32,
        _b: f32,
        _o: &mut Vector3,
        _f: u32,
        _p: Option<&mut Vector3>,
    ) -> bool {
        unreachable!()
    }
    fn base_handle_post_city_init(&self) {
        unreachable!()
    }
    fn base_write(&self, _s: &dyn OStream) -> bool {
        unreachable!()
    }
    fn spawn_recall_params(&self, _n: u32, _x: f32) -> (SpawnRecallValues, f32) {
        unreachable!()
    }
    fn automata_count(&self) -> i32 {
        unreachable!()
    }
    fn f75(&self) -> bool {
        unreachable!()
    }
    fn base_do_animation_tick(&self, _t: u32, _dt: f32) -> bool {
        unreachable!()
    }
    fn base_scan_exemplars(&self) -> bool {
        unreachable!()
    }
    fn initialized(&self) -> bool {
        unreachable!()
    }
    fn base_init(&self, _t: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_shutdown(&self, _t: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_read(&self, _t: &dyn AutomataManagerInterface, _s: &dyn IStream) -> bool {
        unreachable!()
    }
    fn base_remove_automaton(
        &self,
        _t: &dyn AutomataManagerInterface,
        _a: Option<&Rc<dyn AutomatonInterface>>,
        _i: bool,
    ) -> bool {
        unreachable!()
    }
}

/// The virtual hooks the populate pass hands down; a cell blocked by an effect never reaches them.
struct NoHooks;
impl TrafficManagerVirtuals for NoHooks {
    fn get_edge_density_curve(&self, _layer: u32) -> u32 {
        unreachable!()
    }
    fn get_max_autos_per_second(&self, _layer: u32) -> f32 {
        unreachable!()
    }
    fn get_commotion_multiplier(&self, _occ: Option<&Rc<dyn NetworkOccupantInterface>>, _layer: u32) -> f32 {
        unreachable!()
    }
}

/// The view the populate pass asks for its level.
struct View(Cell<i32>);
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn get_current_view_level(&self) -> i32 {
        self.0.get()
    }
}

/// Everything one test needs, built around a window of cells (2,3) to (4,5).
struct Setup {
    traffic: TrafficAutomataManager,
    net: Rc<Net>,
    base: Rc<Base>,
    mgr: Rc<Mgr>,
    view: Rc<View>,
}
impl Drop for Setup {
    fn drop(&mut self) {
        ctx().set_view3d(None);
    }
}

const WINDOW: GridRect<i32> = GridRect { x1: 2, y1: 3, x2: 4, y2: 5 };

fn setup(picks: &[u32]) -> Setup {
    let net = Net::new(WINDOW);
    let base = Rc::new(Base {
        net: net.clone(),
        params: RefCell::new(AutomataTuningParams::new()),
        picks: RefCell::new(picks.iter().copied().collect()),
        asked: RefCell::default(),
    });
    let mgr = Rc::new(Mgr { multiplier: Cell::new(1.0), dispatched: RefCell::default() });
    let mut traffic = TrafficAutomataManager::new(base.clone());
    let me: Rc<dyn AutomataManagerInterface> = mgr.clone();
    traffic.me = Some(Rc::downgrade(&me));
    let view = Rc::new(View(Cell::new(1)));
    ctx().set_view3d(Some(view.clone() as Rc<dyn View3DWinInterface>));
    Setup { traffic, net, base, mgr, view }
}

/// Blocks every cell of the window for population: one effect whose inner rectangle covers it (populate flags 3).
fn block_window(s: &Setup) {
    let effect = TrafficEffect { inner: WINDOW, outer: WINDOW, ..TrafficEffect::default() };
    s.traffic.effects.borrow_mut().effects.push(Rc::new(RefCell::new(effect)));
}

fn visits(f: impl FnOnce(&mut TileVisitor<'_>) -> bool) -> (bool, Vec<(i32, i32, usize)>) {
    let log = RefCell::new(Vec::new());
    let mut cb = |occ: &Rc<dyn NetworkOccupantInterface>, _t: &TrafficNetworkMap_TileInfo, x: i32, z: i32| {
        log.borrow_mut().push((x, z, addr(occ)));
    };
    let out = f(&mut cb);
    (out, log.into_inner())
}

fn sweep(s: &Setup) -> (bool, Vec<(i32, i32, usize)>) {
    let timer = Timer::new(timer_units::MILLISECONDS);
    timer.start();
    let rect = WINDOW;
    let net: Rc<dyn TrafficNetworkMapInterface> = s.net.clone();
    visits(|cb| s.traffic.sweep_visible_cells(&*net, &rect, &timer, cb))
}

fn cells(v: &[(i32, i32, usize)]) -> Vec<(i32, i32)> {
    v.iter().map(|&(x, z, _)| (x, z)).collect()
}

/// Behaviour: a sweep from the window's top-left corner visits every cell of the window once, row by row, left to
/// right, including the right-most column and the bottom row, and then leaves the cursor at the left edge of the row
/// below the window.
/// Why: the visible window is inclusive of both far edges; stopping one cell short leaves the last column or the last
/// row of the screen without cars, and running one cell past asks the map for cells outside the window.
#[test]
fn sweep_visits_every_window_cell_once_in_row_order() {
    let s = setup(&[]);
    s.net.fill_window();
    s.traffic.put_cursor((2, 3));
    let (out_of_time, seen) = sweep(&s);
    assert!(!out_of_time);
    let expected: Vec<(i32, i32)> = vec![(2, 3), (3, 3), (4, 3), (2, 4), (3, 4), (4, 4), (2, 5), (3, 5), (4, 5)];
    assert_eq!(cells(&seen), expected);
    assert_eq!(s.net.lookups(), expected);
    assert_eq!(s.traffic.rd(|st| st.cursor), (2, 6));
}

/// Behaviour: a sweep resumed from a cursor in the middle of the window finishes that row and the rows below it,
/// and visits nothing it already visited.
/// Why: the pass is spread over frames with a time budget; the cursor is where the next frame picks up.
#[test]
fn sweep_resumes_from_the_cursor() {
    let s = setup(&[]);
    s.net.fill_window();
    s.traffic.put_cursor((4, 4));
    let (out_of_time, seen) = sweep(&s);
    assert!(!out_of_time);
    assert_eq!(cells(&seen), vec![(4, 4), (2, 5), (3, 5), (4, 5)]);
    assert_eq!(s.traffic.rd(|st| st.cursor), (2, 6));
}

/// Behaviour: a cursor already below the window ends the sweep at once without asking the map for any cell.
/// Why: the last frame of a pass leaves the cursor one row below the window; the next call must not read outside it.
#[test]
fn sweep_with_the_cursor_below_the_window_visits_nothing() {
    let s = setup(&[]);
    s.net.fill_window();
    s.traffic.put_cursor((2, 6));
    let (out_of_time, seen) = sweep(&s);
    assert!(!out_of_time);
    assert!(seen.is_empty());
    assert!(s.net.lookups().is_empty());
    assert_eq!(s.traffic.rd(|st| st.cursor), (2, 6));
}

/// Behaviour: a one-cell window is visited exactly once.
/// Why: both far edges equal the near edges; an off-by-one in either bound shows first on the smallest window.
#[test]
fn sweep_of_a_one_cell_window_visits_that_cell_once() {
    let s = setup(&[]);
    let one = GridRect { x1: 7, y1: 8, x2: 7, y2: 8 };
    let t: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occupant: Road::new(), next: None });
    s.net.tiles.borrow_mut().insert((7, 8), t);
    s.traffic.put_cursor((7, 8));
    let timer = Timer::new(timer_units::MILLISECONDS);
    timer.start();
    let net: Rc<dyn TrafficNetworkMapInterface> = s.net.clone();
    let (out_of_time, seen) = visits(|cb| s.traffic.sweep_visible_cells(&*net, &one, &timer, cb));
    assert!(!out_of_time);
    assert_eq!(cells(&seen), vec![(7, 8)]);
    assert_eq!(s.net.lookups(), vec![(7, 8)]);
}

/// Behaviour: every tile chained on a cell is handed to the callback, in chain order, with that cell's coordinates.
/// Why: a cell holds one tile per network occupant (a road crossing a rail line has two); each spawns cars on its own.
#[test]
fn sweep_calls_back_for_each_tile_chained_on_a_cell() {
    let s = setup(&[]);
    let (a, b, c) = (Road::new(), Road::new(), Road::new());
    let second: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occupant: b.clone(), next: None });
    let first: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occupant: a.clone(), next: Some(second) });
    let single: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occupant: c.clone(), next: None });
    s.net.tiles.borrow_mut().insert((3, 3), first);
    s.net.tiles.borrow_mut().insert((4, 4), single);
    s.traffic.put_cursor((2, 3));
    let (_, seen) = sweep(&s);
    assert_eq!(seen, vec![(3, 3, addr(&a)), (3, 3, addr(&b)), (4, 4, addr(&c))]);
}

fn layers(s: &Setup, ids: &[u32]) {
    *s.traffic.layers.borrow_mut() = ids.iter().map(|&layer| LayerUpdate { layer, elapsed: 0.0 }).collect();
}

/// Behaviour: with a layer to populate and a fresh cursor, one call restarts the sweep at the window's top-left,
/// walks the whole window, then resets the cursor to -1 and the layer's elapsed time to 0; cells blocked by an
/// effect spawn nothing. A second call with dt = 0 walks the window again and still spawns nothing.
/// Why: a finished pass starts over on the next call; a cell inside an effect (an accident) must stay free of new
/// traffic.
#[test]
fn populate_visible_area_walks_the_window_and_spawns_nothing_on_blocked_cells() {
    let s = setup(&[]);
    s.net.fill_window();
    block_window(&s);
    layers(&s, &[1]);
    let window: Vec<(i32, i32)> = vec![(2, 3), (3, 3), (4, 3), (2, 4), (3, 4), (4, 4), (2, 5), (3, 5), (4, 5)];
    s.traffic.populate_visible_area(&NoHooks, 7.0);
    assert_eq!(s.net.lookups(), window);
    assert_eq!(s.traffic.rd(|st| st.cursor), (-1, -1));
    assert_eq!(s.traffic.layers.borrow()[0].elapsed, 0.0);
    assert!(s.mgr.dispatched.borrow().is_empty());
    s.net.lookups.borrow_mut().clear();
    s.traffic.populate_visible_area(&NoHooks, 0.0);
    assert_eq!(s.net.lookups(), window);
    assert_eq!(s.traffic.rd(|st| st.cursor), (-1, -1));
    assert!(s.mgr.dispatched.borrow().is_empty());
}

/// Behaviour: every layer's elapsed time grows by dt on each call, and only the layer that was just populated is reset
/// to 0 once its pass is complete; the pass starts on the layer after the current one.
/// Why: the elapsed time of a layer is the time since it last ran, which scales how many cars it adds.
#[test]
fn populate_visible_area_accumulates_elapsed_time_on_the_other_layers() {
    let s = setup(&[]);
    s.net.fill_window();
    block_window(&s);
    layers(&s, &[1, 2]);
    s.traffic.populate_visible_area(&NoHooks, 7.0);
    let l = s.traffic.layers.borrow();
    assert_eq!((l[0].layer, l[0].elapsed), (1, 7.0));
    assert_eq!((l[1].layer, l[1].elapsed), (2, 0.0));
    assert_eq!(s.traffic.rd(|st| st.current_layer), 1);
    assert_eq!(s.net.lookups().len(), 9);
}

/// Behaviour: a layer that is not shown at the current view level is not swept, but the pass still completes: the
/// cursor goes back to -1.
/// Why: layer 1 is a street layer, shown at view level 1 only; at the underground view no street cars are added.
#[test]
fn populate_visible_area_skips_a_layer_hidden_at_this_view_level() {
    let s = setup(&[]);
    s.net.fill_window();
    layers(&s, &[1]);
    s.view.0.set(2);
    s.traffic.populate_visible_area(&NoHooks, 1.0);
    assert!(s.net.lookups().is_empty());
    assert_eq!(s.traffic.rd(|st| st.cursor), (-1, -1));
}

/// Behaviour: a layer whose clock multiplier is (nearly) zero is not swept.
/// Why: a multiplier below 0.001 in absolute value means the layer is switched off for this speed setting.
#[test]
fn populate_visible_area_skips_a_layer_with_a_zero_clock_multiplier() {
    let s = setup(&[]);
    s.net.fill_window();
    layers(&s, &[1]);
    s.mgr.multiplier.set(-0.0005);
    s.traffic.populate_visible_area(&NoHooks, 1.0);
    assert!(s.net.lookups().is_empty());
    assert_eq!(s.traffic.rd(|st| st.cursor), (-1, -1));
}

/// Behaviour: with no layers, or with every layer switched off by the tuning mask, the call changes nothing: no
/// elapsed time is added and the map is not asked for the window.
/// Why: the early return keeps an idle traffic manager free.
#[test]
fn populate_visible_area_without_layers_or_with_a_zero_mask_does_nothing() {
    let s = setup(&[]);
    s.net.fill_window();
    s.traffic.populate_visible_area(&NoHooks, 9.0);
    assert!(s.net.lookups().is_empty());
    layers(&s, &[1]);
    s.base.params.borrow_mut().mask_22c = 0;
    s.traffic.populate_visible_area(&NoHooks, 9.0);
    assert!(s.net.lookups().is_empty());
    assert_eq!(s.traffic.layers.borrow()[0].elapsed, 0.0);
    assert_eq!(s.traffic.rd(|st| st.cursor), (-1, -1));
}

fn target() -> Rc<dyn OccupantInterface> {
    Rc::new(Occ)
}

/// Behaviour: queueing a response needs an occupant; without one nothing is queued and false comes back. With one,
/// the entry keeps the group, count, spawn flag and radius, ORs 0x2000000 into the flags and starts with a zero timer
/// and no failed tries.
/// Why: the entry is the whole job description the per-frame update works from.
#[test]
fn dispatch_response_automata_queues_one_entry() {
    let s = setup(&[]);
    assert!(!s.traffic.dispatch_response_automata(0x4201, None, 2, false, 3, 0x10));
    assert!(s.traffic.responses.borrow().is_empty());
    let t = target();
    assert!(s.traffic.dispatch_response_automata(0x4201, Some(&t), 2, false, 3, 0x10));
    let q = s.traffic.responses.borrow();
    assert_eq!(q.len(), 1);
    let e = &q[0];
    assert_eq!((e.group, e.count, e.spawn, e.search_radius, e.flags), (0x4201, 2, false, 3, 0x0200_0010));
    assert_eq!((e.timer, e.retries), (0.0, 0));
    assert_eq!(addr(&e.occupant), addr(&t));
}

/// Behaviour: an entry whose timer has not run out only has its timer lowered by dt; the map is not asked for roads.
/// Why: a response waits its delay before searching again.
#[test]
fn update_response_list_waits_for_the_timer() {
    let s = setup(&[]);
    let t = target();
    s.traffic.dispatch_response_automata(0x4201, Some(&t), 1, false, 3, 0);
    s.traffic.responses.borrow_mut()[0].timer = 500.0;
    assert!(s.traffic.update_response_list(100.0));
    assert_eq!(s.traffic.responses.borrow()[0].timer, 400.0);
    assert!(s.net.road_queries.borrow().is_empty());
    assert!(s.mgr.dispatched.borrow().is_empty());
}

/// Behaviour: a due dispatch entry for two automata, with three roads around, sends one automaton from each of the
/// two roads the random picks choose (index 1, then index 0 of the roads that are left) to the target, with the
/// entry's group and flags; the roads are searched as (radius + 2, radius) with filter 0xc49; the finished entry is
/// removed.
/// Why: each automaton leaves from a different road, a used road is not picked twice, and an entry with nothing left
/// to send leaves the queue.
#[test]
fn update_response_list_dispatches_from_the_picked_roads_and_removes_the_finished_entry() {
    let s = setup(&[1, 0]);
    let roads: Vec<Rc<Road>> = (0..3).map(|_| Road::new()).collect();
    *s.net.roads.borrow_mut() = roads.iter().map(|r| r.clone() as Rc<dyn NetworkOccupantInterface>).collect();
    let t = target();
    s.traffic.dispatch_response_automata(0x4201, Some(&t), 2, false, 3, 0x10);
    assert!(s.traffic.update_response_list(0.0));
    assert_eq!(*s.net.road_queries.borrow(), vec![(5, 3, 0xc49)]);
    assert_eq!(*s.base.asked.borrow(), vec![3, 2]);
    let want = |r: &Rc<Road>| Dispatched {
        group: 0x4201,
        from: Some(addr(&r.occupant)),
        to: Some(addr(&t)),
        flags: 0x0200_0010,
    };
    assert_eq!(*s.mgr.dispatched.borrow(), vec![want(&roads[1]), want(&roads[0])]);
    assert!(s.traffic.responses.borrow().is_empty());
}

/// Behaviour: a due entry asking for more automata than there are roads sends one per road, stays queued with the
/// remaining count, one failed try and its timer back at 1000.
/// Why: the shortfall is retried a second later, a bounded number of times.
#[test]
fn update_response_list_keeps_the_shortfall_for_a_later_try() {
    let s = setup(&[0, 0]);
    let roads: Vec<Rc<Road>> = (0..2).map(|_| Road::new()).collect();
    *s.net.roads.borrow_mut() = roads.iter().map(|r| r.clone() as Rc<dyn NetworkOccupantInterface>).collect();
    let t = target();
    s.traffic.dispatch_response_automata(0x4201, Some(&t), 3, false, 3, 0);
    s.traffic.update_response_list(0.0);
    assert_eq!(s.mgr.dispatched.borrow().len(), 2);
    assert_eq!(*s.base.asked.borrow(), vec![2, 1]);
    let q = s.traffic.responses.borrow();
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].count, q[0].retries, q[0].timer), (1, 1, 1000.0));
}

/// Behaviour: with no road found the entry is retried every 1000 ms and dropped on the sixth failed try, never
/// sending anything.
/// Why: a response that cannot find a road must not stay in the queue for ever.
#[test]
fn update_response_list_gives_up_after_six_failed_tries() {
    let s = setup(&[]);
    let t = target();
    s.traffic.dispatch_response_automata(0x4201, Some(&t), 1, false, 3, 0);
    for tries in 1..=5u32 {
        s.traffic.update_response_list(1000.0);
        let q = s.traffic.responses.borrow();
        assert_eq!(q.len(), 1, "after try {tries}");
        assert_eq!((q[0].retries, q[0].timer), (tries, 1000.0));
    }
    s.traffic.update_response_list(1000.0);
    assert!(s.traffic.responses.borrow().is_empty());
    assert_eq!(s.net.road_queries.borrow().len(), 6);
    assert!(s.mgr.dispatched.borrow().is_empty());
}

/// Behaviour: a spawn entry searches (1, 0) around its occupant; when the road it picks cannot hold an automaton
/// (no path information) nothing is spawned or dispatched, the count stays and the failure is counted.
/// Why: spawning is the other way to answer a response, and it reports failure without losing the job.
#[test]
fn update_response_list_spawn_entry_searches_one_ring_and_counts_a_failed_spawn() {
    let s = setup(&[0]);
    *s.net.roads.borrow_mut() = vec![Road::new()];
    let t = target();
    s.traffic.dispatch_response_automata(0x4201, Some(&t), 1, true, 3, 0);
    s.traffic.update_response_list(0.0);
    assert_eq!(*s.net.road_queries.borrow(), vec![(1, 0, 0xc49)]);
    assert!(s.mgr.dispatched.borrow().is_empty());
    let q = s.traffic.responses.borrow();
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].count, q[0].retries, q[0].timer), (1, 1, 1000.0));
}
