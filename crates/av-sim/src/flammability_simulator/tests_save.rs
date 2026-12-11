//! The save record of the flammability simulator.
use super::*;
use ::av_lib::sim_grid::SimGridCity;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_FLAMMABILITY_SIMULATOR, 0, 1);
const GRID_U8_CLSID: u32 = 0x49b9_e602;

struct City4;
impl SimGridCity for City4 {
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(GRID_U8_CLSID, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg
}

fn grid(fill: u8) -> Rc<SimGrid<u8>> {
    let g = SimGrid::<u8>::new();
    g.set_tract_size_on(1, &City4);
    g.set_tract_value(2, 1, fill);
    g
}

fn saved_simulator() -> Rc<FlammabilitySimulator> {
    let sim = FlammabilitySimulator::new();
    *sim.flammability_grid.borrow_mut() = Some(grid(77));
    *sim.raw_grid.borrow_mut() = Some(grid(33));
    sim.put_multiplier(1.25);
    sim.put_average_flammability(42);
    *sim.hotspots.borrow_mut() = vec![Hotspot { x: 3, z: -4, count: 5 }, Hotspot { x: 9, z: 8, count: 16 }];
    sim
}

/// Behaviour: the record starts with the format version 2. Why: the original writes the version as a 16-bit value before anything else.
#[test]
fn record_starts_with_version_two() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    assert_eq!(&bytes[..2], &[2, 0]);
}

/// Behaviour: a saved simulator loads back with the same multiplier, average and hotspots. Why: those are the state the original writes after the two grids.
#[test]
fn round_trip_keeps_scalars_and_hotspots() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let loaded = FlammabilitySimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.multiplier().to_bits(), 1.25f32.to_bits());
    assert_eq!(loaded.average_flammability(), 42);
    assert_eq!(*loaded.hotspots.borrow(), vec![Hotspot { x: 3, z: -4, count: 5 }, Hotspot { x: 9, z: 8, count: 16 }]);
}

/// Behaviour: both grids come back with their cell values, in the same order. Why: the flammability grid is written first and the raw grid second.
#[test]
fn round_trip_keeps_both_grids_in_order() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let loaded = FlammabilitySimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.flam_grid().get_tract_value(2, 1), 77);
    assert_eq!(loaded.raw().get_tract_value(2, 1), 33);
}

/// Behaviour: an empty hotspot list round-trips as empty. Why: the count is written as 0 and no node follows.
#[test]
fn round_trip_with_no_hotspots() {
    let seg = segment();
    let sim = saved_simulator();
    sim.hotspots.borrow_mut().clear();
    assert!(seg.write(&*sim, KEY.0, KEY.1, KEY.2));
    let loaded = FlammabilitySimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert!(loaded.hotspots.borrow().is_empty());
}

/// Behaviour: any version other than 2 is refused and nothing is changed. Why: the original returns false right after reading the version.
#[test]
fn other_versions_are_refused() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let mut bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    bytes[0] = 3;
    seg.set_record(KEY.0, KEY.1, 2, bytes);
    let loaded = FlammabilitySimulator::new();
    loaded.put_average_flammability(9);
    assert!(!seg.read(&*loaded, KEY.0, KEY.1, 2));
    assert_eq!(loaded.average_flammability(), 9);
    assert!(loaded.flammability_grid.borrow().is_none());
}

/// Behaviour: loading appends the saved hotspots to the ones already there. Why: the original pushes each node without clearing the list first.
#[test]
fn read_appends_to_existing_hotspots() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let loaded = FlammabilitySimulator::new();
    *loaded.hotspots.borrow_mut() = vec![Hotspot { x: 1, z: 1, count: 1 }];
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.hotspots.borrow().len(), 3);
    assert_eq!(loaded.hotspots.borrow()[0], Hotspot { x: 1, z: 1, count: 1 });
}

/// Behaviour: a second save of a loaded simulator is byte for byte the first. Why: save files must not change between loads.
#[test]
fn save_after_load_is_identical() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let loaded = FlammabilitySimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    // A save writes into a new segment, which numbers its grids from 1 again.
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.record(KEY.0, KEY.1, KEY.2), again.record(KEY.0, KEY.1, KEY.2));
}

/// Behaviour: a hotspot count larger than the record holds fails the load after the last whole node. Why: the original reads three values per counted node; a corrupt count must not grow the list past the record.
#[test]
fn hotspot_count_past_the_record_fails_the_load() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let mut bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    let at = bytes.len() - (4 + 2 * 12);
    bytes[at..at + 4].copy_from_slice(&1_000_000u32.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let loaded = FlammabilitySimulator::new();
    assert!(!seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(*loaded.hotspots.borrow(), vec![Hotspot { x: 3, z: -4, count: 5 }, Hotspot { x: 9, z: 8, count: 16 }]);
}

/// Behaviour: the number of hotspots is written as a 32-bit count followed by three 32-bit values each. Why: the record ends with the count, then x, z and count of each node.
#[test]
fn hotspot_nodes_are_the_tail_of_the_record() {
    let seg = segment();
    assert!(seg.write(&*saved_simulator(), KEY.0, KEY.1, KEY.2));
    let bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    let tail = &bytes[bytes.len() - (4 + 2 * 12)..];
    let words: Vec<i32> = tail.chunks(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(words, vec![2, 3, -4, 5, 9, 8, 16]);
}
