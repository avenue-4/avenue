//! The dynamic-element lists of the quad grid: the fast walk must visit exactly the elements, in exactly the order,
//! that a full scan of each quadrant's list keeps (every element outside the backing store, plus every overlay),
//! whatever happened to the grid and to the elements' flags in between.

use super::*;
use std::cell::Cell;

/// A grid element that counts how often its base is read, to prove the fast walk leaves static elements alone.
#[derive(Default)]
struct Counted {
    base: GridElementBase,
    reads: Cell<u32>,
}

impl GridElement for Counted {
    fn grid_element(&self) -> &GridElementBase {
        self.reads.set(self.reads.get() + 1);
        &self.base
    }
}

/// A small linear congruential generator: the same operation sequence on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

fn addr(e: &GridElementRef) -> usize {
    Rc::as_ptr(e).cast::<()>() as usize
}

fn element(flags: u16, rect: [i32; 4]) -> GridElementRef {
    let e: Rc<GridElementBase> = Rc::new(GridElementBase::default());
    e.set_flags(flags);
    e.x1.set(rect[0]);
    e.y1.set(rect[1]);
    e.x2.set(rect[2]);
    e.y2.set(rect[3]);
    e
}

/// The full scan the dynamic view used to do: every element of the quadrant, keeping those it draws.
fn full_scan(g: &QuadGrid, x: usize, y: usize) -> Vec<usize> {
    g.quadrants[x][y].elements().iter().filter(|e| is_dynamic_listed(e.grid_element().flags())).map(addr).collect()
}

fn fast_walk(g: &mut QuadGrid, x: usize, y: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let n = g.for_each_dynamic_element(x, y, |e| out.push(addr(e)));
    assert_eq!(n, out.len(), "the visit count is the number of elements visited");
    out
}

fn assert_walks_match(g: &mut QuadGrid, step: usize) {
    let n = g.quadrants_per_side.wrap::<usize>();
    for x in 0..n {
        for y in 0..n {
            let want = full_scan(g, x, y);
            assert_eq!(fast_walk(g, x, y), want, "quadrant ({x}, {y}) after step {step}");
        }
    }
}

/// Flags that mix the two class bits (8 static, 0x80 overlay) with bits that do not change the class.
fn random_flags(rng: &mut Lcg) -> u16 {
    const BITS: [u16; 6] = [0, 8, 0x80, 0x88, 0x10, 0x101];
    BITS[rng.below(6) as usize] | if rng.below(2) == 0 { 4 } else { 0 }
}

fn random_rect(rng: &mut Lcg, n: i32) -> GridRect<f32> {
    // World coordinates in quadrant units of 32, with a margin outside the grid to exercise the clamp.
    let x1 = rng.below((n + 2) as u32) as f32 * 32.0 - 32.0;
    let y1 = rng.below((n + 2) as u32) as f32 * 32.0 - 32.0;
    let w = rng.below(3) as f32 * 32.0;
    let h = rng.below(3) as f32 * 32.0;
    GridRect { x1, y1, x2: x1 + w, y2: y1 + h }
}

#[test]
fn fast_walk_matches_full_scan_across_adds_removes_moves_and_flag_changes() {
    let mut g = QuadGrid::new(256.0, 32.0);
    let n = g.quadrants_per_side;
    assert_eq!(n, 8);
    let mut rng = Lcg(0x5eed);
    let mut live: Vec<GridElementRef> = Vec::new();
    for step in 0..3000 {
        match rng.below(10) {
            0..=2 => {
                let e = element(random_flags(&mut rng), [0, 0, 0, 0]);
                g.set_grid_rect_for_element(&random_rect(&mut rng, n), e.grid_element());
                if g.add_element(&e, 1) {
                    live.push(e);
                }
            }
            3 if !live.is_empty() => {
                let e = live.swap_remove(rng.below(live.len() as u32) as usize);
                assert!(g.remove_element(&e));
            }
            4 | 5 if !live.is_empty() => {
                let e = live[rng.below(live.len() as u32) as usize].clone();
                let rect = random_rect(&mut rng, n);
                if !g.move_element(&e, &rect, 1) {
                    live.retain(|x| !Rc::ptr_eq(x, &e));
                }
            }
            6..=8 if !live.is_empty() => {
                let e = &live[rng.below(live.len() as u32) as usize];
                e.grid_element().set_flags(random_flags(&mut rng));
            }
            9 if step % 7 == 0 => {
                let mut out = vec![None; 4];
                let mut count = 4;
                g.get_all_elements(&mut out, &mut count);
            }
            _ => {}
        }
        // Check on most steps so that the lists are usually warm when the next change arrives (the incremental
        // upkeep), and skip some so that several changes pile up between two walks.
        if rng.below(4) != 0 {
            assert_walks_match(&mut g, step);
        }
    }
    assert_walks_match(&mut g, usize::MAX);
}

#[test]
fn flag_changes_beyond_the_log_capacity_still_refresh_every_list() {
    let mut g = QuadGrid::new(256.0, 32.0);
    let mut all = Vec::new();
    for i in 0..64 {
        let e = element(if i % 2 == 0 { 8 } else { 0 }, [i % 8, i / 8, i % 8, i / 8]);
        assert!(g.add_element(&e, 1));
        all.push(e);
    }
    assert_walks_match(&mut g, 0);
    // Far more class changes than the log keeps, between two walks.
    for round in 0..40 {
        for (i, e) in all.iter().enumerate() {
            e.grid_element().set_flags(if (i + round) % 3 == 0 { 8 } else { 0x80 | 8 * u16::from(round % 2 == 0) });
        }
    }
    assert_walks_match(&mut g, 1);
}

#[test]
fn class_changes_on_another_grid_do_not_disturb_this_one() {
    let mut a = QuadGrid::new(256.0, 32.0);
    let mut b = QuadGrid::new(256.0, 32.0);
    let ea = element(0, [1, 1, 2, 2]);
    let eb = element(8, [1, 1, 2, 2]);
    assert!(a.add_element(&ea, 1));
    assert!(b.add_element(&eb, 1));
    assert_walks_match(&mut a, 0);
    assert_walks_match(&mut b, 0);
    eb.grid_element().set_flags(0);
    ea.grid_element().set_flags(8);
    // Each grid sees the other's change in the shared log; both stay exact.
    assert_walks_match(&mut a, 1);
    assert_walks_match(&mut b, 1);
    assert_eq!(fast_walk(&mut a, 1, 1), Vec::<usize>::new());
    assert_eq!(fast_walk(&mut b, 1, 1), vec![addr(&eb)]);
}

#[test]
fn static_elements_are_not_read_once_the_list_is_warm() {
    let mut g = QuadGrid::new(256.0, 32.0);
    let mut statics = Vec::new();
    for _ in 0..50 {
        let s = Rc::new(Counted::default());
        s.base.set_flags(8);
        let r: GridElementRef = s.clone();
        assert!(g.add_element(&r, 1));
        statics.push(s);
    }
    let dynamic = Rc::new(Counted::default());
    let dr: GridElementRef = dynamic.clone();
    assert!(g.add_element(&dr, 1));
    // The first walk builds the list (one read per element).
    assert_eq!(fast_walk(&mut g, 0, 0), vec![addr(&dr)]);
    for s in &statics {
        s.reads.set(0);
    }
    for _ in 0..10 {
        assert_eq!(fast_walk(&mut g, 0, 0), vec![addr(&dr)]);
    }
    assert!(statics.iter().all(|s| s.reads.get() == 0), "a warm walk skips static elements without reading them");
}

#[test]
fn removal_keeps_list_order_after_the_last_element_moves_into_the_gap() {
    let mut g = QuadGrid::new(256.0, 32.0);
    let es: Vec<GridElementRef> = [0u16, 8, 0, 0x88, 8, 0].iter().map(|&f| element(f, [3, 3, 3, 3])).collect();
    for e in &es {
        assert!(g.add_element(e, 1));
    }
    assert_eq!(fast_walk(&mut g, 3, 3), vec![addr(&es[0]), addr(&es[2]), addr(&es[3]), addr(&es[5])]);
    // The original's removal moves the last entry into the vacated slot: [e0, e5, e2, e3, e4].
    assert!(g.remove_element(&es[1]));
    assert_eq!(fast_walk(&mut g, 3, 3), vec![addr(&es[0]), addr(&es[5]), addr(&es[2]), addr(&es[3])]);
    assert_eq!(fast_walk(&mut g, 3, 3), full_scan(&g, 3, 3));
    // Removing the last entry itself.
    assert!(g.remove_element(&es[4]));
    assert_eq!(fast_walk(&mut g, 3, 3), full_scan(&g, 3, 3));
    g.remove_all_elements();
    assert_eq!(fast_walk(&mut g, 3, 3), Vec::<usize>::new());
}

#[test]
fn set_flags_keeps_every_bit() {
    let e = GridElementBase::default();
    e.set_flags(0x4abc);
    assert_eq!(e.flags(), 0x4abc);
    e.set_flags(0);
    assert_eq!(e.flags(), 0);
}
