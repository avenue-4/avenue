//! The signal tick's walk of the visible intersections: it must tick exactly the intersections the walk of
//! every visible cell would, in the same order, while visiting only the cells that hold one.
use super::*;
use framework::complexity::{assert_linear, grows_linearly};
use std::cell::Cell;

thread_local! {
    /// Cells whose tile chain the signal tick walked since the last reset.
    static CELLS: Cell<u64> = const { Cell::new(0) };
    /// The intersections the signal tick ticked, by address, in order.
    static TICKED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Records one cell walk of the signal tick.
pub(super) fn cell_visited() {
    CELLS.with(|c| c.set(c.get() + 1));
}

/// Records one intersection ticked by the signal tick.
pub(super) fn ticked(occ: &Rc<dyn NetworkOccupantInterface>) {
    TICKED.with(|t| t.borrow_mut().push(addr(occ)));
}

struct Net;
impl Object for Net {}
impl av_iface::FakeNetworkOccupantInterface for Net {}

fn net() -> Rc<dyn NetworkOccupantInterface> {
    Rc::new(Net)
}

fn addr(occ: &Rc<dyn NetworkOccupantInterface>) -> usize {
    Rc::as_ptr(occ).cast::<()>().addr()
}

fn map(w: i32, h: i32) -> Rc<TrafficNetworkMap> {
    let m = TrafficNetworkMap::new();
    m.st.borrow_mut().cell_count_x = w;
    m.st.borrow_mut().cell_count_z = h;
    *m.tiles.borrow_mut() = Some(vec![None; usize::try_from(w * h).unwrap()]);
    m
}

fn view(m: &TrafficNetworkMap, x1: i32, z1: i32, x2: i32, z2: i32) {
    let mut st = m.st.borrow_mut();
    (st.visible_x1, st.visible_z1, st.visible_x2, st.visible_z2) = (x1, z1, x2, z2);
}

/// What the walk of every visible cell ticks: row by row, cell by cell, each chain in order, every tile whose
/// occupant is in the intersection map.
fn every_cell_walk(m: &TrafficNetworkMap) -> Vec<usize> {
    let (x1, z1, x2, z2) = {
        let st = m.st.borrow();
        (st.visible_x1, st.visible_z1, st.visible_x2, st.visible_z2)
    };
    let mut out = Vec::new();
    for z in z1..=z2 {
        for x in x1..=x2 {
            let mut cur = m.get_tile_info_at_cell_rc(x, z);
            while let Some(ti) = cur {
                if let Some(o) = ti.occupant.borrow().as_ref()
                    && m.intersections.borrow().get(&ByAddress(o.clone())).is_some()
                {
                    out.push(addr(o));
                }
                cur = ti.next.borrow().clone();
            }
        }
    }
    out
}

/// What the signal tick ticks, and how many cells it walked.
fn tick(m: &TrafficNetworkMap) -> (Vec<usize>, u64) {
    TICKED.with(|t| t.borrow_mut().clear());
    CELLS.with(|c| c.set(0));
    m.tick_visible_intersections(0.001);
    (TICKED.with(RefCell::take), CELLS.with(Cell::get))
}

/// Builds test inputs only (xorshift64).
struct Gen(u64);
impl Gen {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).unwrap()).unwrap()
    }
}

/// Behaviour: through a long random run of tiles laid and unlinked, intersections added and removed and the
/// map cleared, the signal tick ticks the same intersections in the same order as a walk of every visible cell,
/// including occupants with several tiles, tiles outside the view and occupants that stop being intersections.
/// Why: the original ticks the signals by walking every visible cell's chain; the order is kept because the
/// ticks of one intersection can reach props the next one reads.
#[test]
fn the_tick_follows_the_walk_of_every_visible_cell() {
    let (w, h) = (24, 20);
    let m = map(w, h);
    view(&m, 3, 2, 18, 15);
    let pool: Vec<_> = (0..40).map(|_| net()).collect();
    let mut tiles_of: Vec<Vec<usize>> = vec![Vec::new(); pool.len()];
    let mut g = Gen(0x1ce_5eed);
    for step in 0..3000 {
        let o = g.below(pool.len());
        match g.below(20) {
            0..=7 => {
                let idx = g.below(usize::try_from(w * h).unwrap());
                m.push_tile(idx, &pool[o]);
                tiles_of[o].push(idx);
            }
            8..=11 => {
                m.insert_intersection(&pool[o]);
            }
            12..=14 => m.remove_intersection(&pool[o]),
            15..=18 => {
                if !tiles_of[o].is_empty() {
                    let idx = tiles_of[o][g.below(tiles_of[o].len())];
                    m.unlink_occupant_tiles(idx, &pool[o]);
                    tiles_of[o].retain(|&i| i != idx);
                }
            }
            _ if step % 7 == 0 => m.clear_intersection_map(),
            _ => {}
        }
        assert_eq!(tick(&m).0, every_cell_walk(&m), "step {step}");
    }
}

/// Behaviour: after the tile table is cleared and rebuilt, nothing from before is ticked. Why: clearing the
/// tile chains releases every tile, so no cell holds an intersection until tiles are laid again.
#[test]
fn a_cleared_tile_table_ticks_nothing() {
    let m = map(8, 8);
    view(&m, 0, 0, 7, 7);
    let a = net();
    m.push_tile(9, &a);
    m.insert_intersection(&a);
    assert_eq!(tick(&m).0, [addr(&a)]);
    m.clear_network_tile_info();
    *m.tiles.borrow_mut() = Some(vec![None; 64]);
    assert_eq!(tick(&m), (Vec::new(), 0));
    m.push_tile(10, &a);
    assert_eq!(tick(&m).0, [addr(&a)]);
}

/// `n` intersections on the diagonal of an `n` x `n` map, all in view. Returns the cells the tick walked.
fn cells_walked_for_a_diagonal(n: usize) -> u64 {
    let side = i32::try_from(n).unwrap();
    let m = map(side, side);
    view(&m, 0, 0, side - 1, side - 1);
    let nets: Vec<_> = (0..n).map(|_| net()).collect();
    for (i, o) in nets.iter().enumerate() {
        m.push_tile(i * n + i, o);
        m.insert_intersection(o);
    }
    let (ticked, cells) = tick(&m);
    assert_eq!(ticked.len(), n);
    cells
}

/// Behaviour: the signal tick walks a number of cells proportional to the intersections in view, not to the
/// cells in view. Why: the cells holding an intersection are indexed, so the tick visits only those.
#[test]
fn the_tick_scales_with_the_intersections_in_view() {
    let ratio =
        assert_linear("cells walked", 100, cells_walked_for_a_diagonal(100), 2000, cells_walked_for_a_diagonal(2000));
    assert!(ratio <= 20.0 * framework::complexity::SLACK, "ratio {ratio}");
}

/// Behaviour (negative control): a view whose every cell holds an intersection makes the walked cells grow with
/// the square of its side, and the guardrail sees it. Why: a guardrail that cannot fail proves nothing.
#[test]
fn the_tick_guardrail_rejects_a_walk_of_every_cell() {
    let walked = |side: i32| {
        let m = map(side, side);
        view(&m, 0, 0, side - 1, side - 1);
        for idx in 0..usize::try_from(side * side).unwrap() {
            let o = net();
            m.push_tile(idx, &o);
            m.insert_intersection(&o);
        }
        tick(&m).1
    };
    let (small, large) = (walked(10), walked(200));
    assert!(!grows_linearly(10, small, 200, large), "{small} -> {large}");
}
