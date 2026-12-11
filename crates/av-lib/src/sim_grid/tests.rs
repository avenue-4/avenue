//! SimGrid<T>: the COM handles the simulators pass around.
use super::*;
use framework::object::RoleLookup;
use std::cell::RefCell;
use std::collections::VecDeque;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    static Q: RefCell<VecDeque<u64>> = const { RefCell::new(VecDeque::new()) };
}

/// `Rc/query_rc`: the handles the simulators pass around (`framework::qi`).
#[test]
fn query_rc_hands_out_the_interfaces() {
    let g = SimGrid::<u8>::new();
    assert!(g.role::<dyn SimGridInterface<u8>>().is_some());
    assert!(g.role::<dyn Serializable>().is_some());
    assert!(g.clone().by_id(0x12345).is_none());
}

/// Builds the serialized bytes of a version 1 grid header with the given tract counts and no cells.
fn grid_bytes(count_x: i32, count_z: i32) -> Vec<u8> {
    let mut b = 1u16.to_le_bytes().to_vec();
    b.push(1);
    for v in [0u32, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [16i32, 4, count_x, count_z] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for _ in 0..4 {
        b.extend_from_slice(&1.0f32.to_le_bytes());
    }
    b
}

/// A corrupt tract count (negative or far beyond any real city) is rejected instead of driving a huge allocation.
#[test]
fn read_rejects_corrupt_tract_counts() {
    for (x, z) in [(-1, 4), (4, -1), (i32::MAX, 4), (4, i32::MAX), (1025, 1), (1, 1025)] {
        let seg = av_testkit::ram::RamSegment::new();
        seg.set_record(1, 2, 3, grid_bytes(x, z));
        let g = SimGrid::<u8>::new();
        assert!(!seg.read(&*g, 1, 2, 3), "counts {x}x{z}");
    }
}

/// Counts within the limit still load.
#[test]
fn read_accepts_empty_grid_counts() {
    let seg = av_testkit::ram::RamSegment::new();
    seg.set_record(1, 2, 3, grid_bytes(0, 0));
    let g = SimGrid::<u8>::new();
    assert!(seg.read(&*g, 1, 2, 3));
}
