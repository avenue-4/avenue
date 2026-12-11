//! `is_occupant_group` runs for every occupant every occupant filter looks at (the default filter asks
//! it for each excluded group), so a city-wide bounding-box query calls it hundreds of thousands of
//! times. These tests pin its answers and that it reads the group list in place, with no heap copy.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use super::*;

thread_local! {
    /// The heap allocations this thread has made so far ([`CountingAllocator`]).
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// The allocator of this crate's unit tests: the system's, counting each thread's allocations.
struct CountingAllocator;

// SAFETY: every call goes to the system allocator unchanged; the counter is a const thread-local, which
// never allocates, and is skipped while the thread's locals are torn down.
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

/// The heap allocations the calling thread makes while `f` runs (other threads' are not counted).
fn allocations_during<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = ALLOCATIONS.with(Cell::get);
    let r = f();
    (r, ALLOCATIONS.with(Cell::get) - before)
}

/// An occupant whose group property holds `groups`.
fn occupant_with_groups(groups: &[u32]) -> Rc<OccupantObject> {
    let o = OccupantObject::new();
    let h = OccupantInterface::as_property_holder(&*o).expect("an occupant is its own property holder");
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_OCCUPANT_GROUPS, groups);
    o
}

/// Behaviour: an occupant belongs to exactly the groups its group property lists, the value 0 included
/// when it is listed, and to none when the property is missing. Why: the original scans the property's
/// value array for an equal entry and answers false when the holder has no such property.
#[test]
fn group_membership_follows_the_listed_values() {
    let o = occupant_with_groups(&[0x1000, 0, 0xffff_ffff, 0x1001]);
    for (g, want) in [(0x1000, true), (0x1001, true), (0, true), (0xffff_ffff, true), (0x1002, false), (1, false)] {
        assert_eq!(OccupantInterface::is_occupant_group(&*o, g), want, "group {g:#x}");
    }
    let bare = OccupantObject::new();
    assert!(!OccupantInterface::is_occupant_group(&*bare, 0));
    assert!(!OccupantInterface::is_occupant_group(&*bare, 0x1000));
    let empty = occupant_with_groups(&[]);
    assert!(!OccupantInterface::is_occupant_group(&*empty, 0));
}

/// Behaviour: a group property stored as a single value (not an array) lists no group, so no value
/// matches, not even the stored one; membership answers exactly what a copy of the array would.
/// Why: the original reads the property's array pointer and count, and a scalar has no array.
#[test]
fn a_scalar_group_property_lists_no_group() {
    let o = OccupantObject::new();
    let h = OccupantInterface::as_property_holder(&*o).expect("an occupant is its own property holder");
    PropertyHelp::set_property_value_uint32(&*h, PROP_OCCUPANT_GROUPS, 0x1000);
    let copied = h.get_property(PROP_OCCUPANT_GROUPS).expect("stored").get_property_value().uint32_values();
    for g in [0x1000, 0, 1] {
        assert_eq!(OccupantInterface::is_occupant_group(&*o, g), copied.contains(&g), "group {g:#x}");
        assert!(!OccupantInterface::is_occupant_group(&*o, g));
    }
}

/// Behaviour: asking an occupant whether it is in a group makes no heap allocation, found or not.
/// Why: every occupant filter calls it once per candidate group for every occupant in its query
/// box; a copy of the group list per call made it a top entry of a large city's live profile.
#[test]
fn group_membership_reads_the_list_without_allocating() {
    let o = occupant_with_groups(&[0x1000, 0x2000, 0x3000, 0x4000, 0x5000]);
    let (hit, n) = allocations_during(|| OccupantInterface::is_occupant_group(&*o, 0x4000));
    assert!(hit);
    assert_eq!(n, 0, "a found group allocates nothing");
    let (miss, n) = allocations_during(|| OccupantInterface::is_occupant_group(&*o, 0x6000));
    assert!(!miss);
    assert_eq!(n, 0, "a missing group allocates nothing");
}
