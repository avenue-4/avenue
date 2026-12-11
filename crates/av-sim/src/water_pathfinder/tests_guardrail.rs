//! How the boat path search scales: the open set must cost about `log n` comparisons per node and never
//! walk a list, and every cell lookup must be one probe, so a crossing of a big lake is not quadratic.
use super::*;
use av_testkit::api::{FakeSurfaceWaterInterface, FakeTerrainInterface, FakeTerrainMapInterface};
use av_testkit::{FakeCity, World};
use framework::complexity::{assert_linear, assert_n_log_n, grows_linearly};
use std::cell::Cell;

thread_local! {
    static COMPARED: Cell<u64> = const { Cell::new(0) };
    static LIST_STEPS: Cell<u64> = const { Cell::new(0) };
    static PROBES: Cell<u64> = const { Cell::new(0) };
}

/// Records one comparison of two queued entries.
pub(super) fn compared() {
    COMPARED.with(|c| c.set(c.get() + 1));
}

/// Records one step of a walk of the queue's list.
pub(super) fn list_step() {
    LIST_STEPS.with(|c| c.set(c.get() + 1));
}

/// Records one lookup of a cell's search node.
pub(super) fn probed() {
    PROBES.with(|c| c.set(c.get() + 1));
}

/// The work a step did: (comparisons, list steps, node probes).
fn work_of(f: impl FnOnce()) -> (u64, u64, u64) {
    for c in [&COMPARED, &LIST_STEPS, &PROBES] {
        c.with(|c| c.set(0));
    }
    f();
    (COMPARED.with(Cell::get), LIST_STEPS.with(Cell::get), PROBES.with(Cell::get))
}

/// Open water everywhere, all one body.
struct Lake(Rc<dyn SimGridInterface<u16>>);
impl Object for Lake {}
impl FakeSurfaceWaterInterface for Lake {
    fn is_navigable(&self, _x: i32, _z: i32, _n: i32, _lot: Option<&Rc<dyn LotInterface>>) -> bool {
        true
    }
    fn get_water_depth_for_cell(&self, _x: i32, _z: i32) -> f32 {
        0.0
    }
    fn get_body_of_water_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        Some(self.0.clone())
    }
}

struct Terrain;
impl Object for Terrain {}
impl FakeTerrainInterface for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn cell_has_water(&self, _x: u32, _z: u32) -> bool {
        true
    }
}

/// Crosses a `side` x `side` square of deep water corner to corner on a 64-cell city. Returns the search's
/// work and checks the route reached the far corner.
fn crossing(side: i32) -> (u64, u64, u64) {
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(1024.0, 1024.0).rc();
    let bodies = SimGrid::<u16>::new();
    bodies.set_tract_size_on(1, &*city);
    bodies.set_tract_values(1);
    let _w = World::builder().bus().city(city).surface_water(Rc::new(Lake(bodies))).terrain(Rc::new(Terrain)).build();
    let p = WaterPathFinder::new();
    assert!(p.init());
    let grid = p.depth_map.borrow().clone().expect("depth map");
    for z in 0..side {
        for x in 0..side {
            grid.set_tract_value(x, z, 200);
        }
    }
    p.dirty.set(false);
    let (mut count, mut fwd) = (0, Vec::new());
    let (found, work) = {
        let mut found = false;
        let work = work_of(|| found = p.find_path(0, 0, side - 1, side - 1, &mut count, Some(&mut fwd), None));
        (found, work)
    };
    assert!(found, "a route across the {side} x {side} lake");
    assert_eq!(count, 2 * side - 1, "a shortest route");
    work
}

/// Behaviour: crossing a lake twenty times bigger costs about `n log n` queue comparisons, no list walk at all,
/// and a number of node lookups proportional to the cells. Why: the open set is a binary heap of (estimate,
/// arrival) entries and the node table is a direct lookup; the original's sorted list (kept only for NaN
/// estimates) would walk the queue on every insert.
#[test]
fn crossing_a_lake_scales_as_n_log_n() {
    let (small_cmp, small_list, small_probes) = crossing(10);
    let (large_cmp, large_list, large_probes) = crossing(45);
    let cmp_ratio = assert_n_log_n("queue comparisons", 100, small_cmp, 2025, large_cmp);
    assert_eq!((small_list, large_list), (0, 0));
    let probe_ratio = assert_linear("node lookups", 100, small_probes, 2025, large_probes);
    eprintln!(
        "cmp {small_cmp} -> {large_cmp} ({cmp_ratio:.2}), probes {small_probes} -> {large_probes} ({probe_ratio:.2})"
    );
}

/// Queues `n` nodes with equal estimates after a NaN estimate put the queue into its list form. Returns the
/// list steps it took.
fn list_steps_for(n: u32) -> u64 {
    let (mut m, mut q) = (WaterNodeHashMap::new(), WaterNodePriorityQueue::default());
    let first = m.get_node(0);
    m.node_mut(first).f = f32::NAN;
    q.push(&mut m, first);
    work_of(|| {
        for k in 1..=n {
            let id = m.get_node(k);
            m.node_mut(id).f = 1.0;
            q.push(&mut m, id);
        }
    })
    .1
}

/// Behaviour (negative control): the list form walks the queue on every insert, and the list-step count
/// sees that growth. Why: a guardrail that cannot fail proves nothing; the crossing above must report zero
/// of these steps because it never leaves the heap.
#[test]
fn crossing_guardrail_rejects_a_list_walk_per_insert() {
    let (small, large) = (list_steps_for(100), list_steps_for(2000));
    eprintln!("list steps {small} -> {large}");
    assert!(!grows_linearly(100, small, 2000, large), "{small} -> {large}");
}
