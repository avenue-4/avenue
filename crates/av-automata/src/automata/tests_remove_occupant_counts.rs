//! Removing an occupant subtracts one from the source building count of each tracked group the
//! occupant is in. Every vehicle, pedestrian, aircraft and watercraft manager hears every occupant
//! removal of the city, so this path must stay cheap: no heap allocation, and work that does not
//! grow with the city.
use super::*;
use av_iface::{FakeAutomataManagerInterface, FakeOccupantInterface};
use av_testkit::occupants::FakeOccupant;
use std::alloc::{GlobalAlloc, Layout, System};

thread_local! {
    /// The heap allocations this thread has made so far ([`CountingAllocator`]).
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    /// The `IsOccupantGroup` calls made on [`CountingOccupant`]s so far.
    static GROUP_QUERIES: Cell<u64> = const { Cell::new(0) };
}

/// The allocator of this crate's unit tests: the system's, counting each thread's allocations.
struct CountingAllocator;

// SAFETY: every call goes to the system allocator unchanged; the counter is a const thread-local,
// which never allocates, and is skipped while the thread's locals are torn down.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller keeps `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller keeps `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: `ptr` came from this allocator (so from `System`) with `layout`; the caller keeps the contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator (so from `System`) with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The heap allocations the calling thread makes while `f` runs.
fn allocations_during<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = ALLOCATIONS.with(Cell::get);
    let r = f();
    (r, ALLOCATIONS.with(Cell::get) - before)
}

/// A manager handle for the removal, which only uses it for network pieces.
struct Mgr;
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {}

/// A building in `groups` whose group queries are counted.
fn building(groups: &[u32]) -> Rc<dyn OccupantInterface> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, 0, 0).in_groups(groups).occupant()
}

/// A manager tracking `counts` (group, source building count), in that insertion order.
fn manager_with_counts(counts: &[(u32, u32)]) -> AutomataManager {
    let m = AutomataManager::new();
    {
        let mut map = m.source_building_counts.borrow_mut();
        for &(g, n) in counts {
            map.insert(g, n);
        }
    }
    m.nonzero_source_buildings.set(counts.iter().filter(|&&(_, n)| n != 0).count());
    m
}

fn counts(m: &AutomataManager) -> Vec<(u32, u32)> {
    let mut v: Vec<(u32, u32)> = m.source_building_counts.borrow().iter().map(|(&k, &v)| (k, v)).collect();
    v.sort_unstable();
    v
}

/// Behaviour: removing an occupant subtracts one from every nonzero count of a group it is in,
/// leaves zero counts and other groups alone, and keeps the nonzero tally in step. Why: the original
/// walks its count table and decrements each nonzero entry whose group the occupant belongs to.
#[test]
fn removal_decrements_each_nonzero_group_of_the_occupant_once() {
    let m = manager_with_counts(&[(0x10, 3), (0x20, 0), (0x30, 1), (0x40, 5)]);
    let occ = building(&[0x10, 0x20, 0x30, 0x30, 0x99]);
    assert!(m.handle_remove_occupant(&Mgr, Some(&occ)));
    assert_eq!(counts(&m), vec![(0x10, 2), (0x20, 0), (0x30, 0), (0x40, 5)]);
    assert_eq!(m.nonzero_source_buildings.get(), 2);
    let other = building(&[0x40]);
    assert!(m.handle_remove_occupant(&Mgr, Some(&other)));
    assert_eq!(counts(&m), vec![(0x10, 2), (0x20, 0), (0x30, 0), (0x40, 4)]);
    assert_eq!(m.nonzero_source_buildings.get(), 2);
}

/// Behaviour: with live tracked buildings, an occupant removal makes no heap allocation.
/// Why: every automata manager hears every removal in the city (a bulldozed block sends thousands),
/// and the live profile of a large city showed the per-removal key list among the top entries.
#[test]
fn removal_with_live_buildings_does_not_allocate() {
    let m = manager_with_counts(&[(0x10, 3), (0x20, 0), (0x30, 1), (0x40, 5)]);
    let occ = building(&[0x10, 0x40]);
    let other = building(&[0x77]);
    let ((), n) = allocations_during(|| {
        m.handle_remove_occupant(&Mgr, Some(&occ));
        m.handle_remove_occupant(&Mgr, Some(&other));
    });
    assert_eq!(n, 0);
    assert_eq!(counts(&m), vec![(0x10, 2), (0x20, 0), (0x30, 1), (0x40, 4)]);
}

/// An occupant whose `IsOccupantGroup` calls are counted.
struct CountingOccupant(Rc<FakeOccupant>);
impl Object for CountingOccupant {
    framework::interfaces! { CountingOccupant { dyn OccupantInterface, dyn Object } }
}
impl FakeOccupantInterface for CountingOccupant {
    fn get_type(&self) -> u32 {
        OCCUPANT_TYPE_BUILDING
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        GROUP_QUERIES.with(|n| n.set(n.get() + 1));
        self.0.groups.borrow().contains(&group)
    }
}

/// The group queries made removing `n` buildings from a manager tracking eight groups.
fn group_queries_removing(n: u32) -> u64 {
    let tracked: Vec<(u32, u32)> = (1..=8).map(|g| (g, u32::MAX)).collect();
    let m = manager_with_counts(&tracked);
    let buildings: Vec<Rc<dyn OccupantInterface>> = (0..n)
        .map(|i| {
            let o: Rc<dyn OccupantInterface> =
                Rc::new(CountingOccupant(FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, 0, 0).in_groups(&[1 + i % 8])));
            o
        })
        .collect();
    let before = GROUP_QUERIES.with(Cell::get);
    for b in &buildings {
        m.handle_remove_occupant(&Mgr, Some(b));
    }
    GROUP_QUERIES.with(Cell::get) - before
}

/// Guardrail: removing N buildings costs work linear in N (a fixed number of group queries per
/// removal, set by the tracked groups and not by the city). Measured at N = 100 and N = 2000.
#[test]
fn removing_buildings_scales_linearly() {
    let (small, large) = (group_queries_removing(100), group_queries_removing(2000));
    let ratio = framework::complexity::assert_linear("group queries", 100, small, 2000, large);
    assert_eq!(ratio, 20.0, "{small} -> {large}");
}

/// Negative control: the same guardrail fails a removal that walks every earlier removal again
/// (a per-removal scan of a list that grows with the city).
#[test]
fn removing_buildings_guardrail_rejects_a_quadratic_walk() {
    let quadratic = |n: u64| (0..n).map(|i| 8 + i).sum::<u64>();
    assert!(!framework::complexity::grows_linearly(100, quadratic(100), 2000, quadratic(2000)));
}
