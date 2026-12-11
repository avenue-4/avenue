//! The version 4 save record of the plumbing simulator.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

pub(super) const KEY: (u32, u32, u32) = (CLSID_PLUMBING_SIMULATOR, 0, 1);

pub(super) fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(SIM_GRID_U8_CLSID, || ::av_lib::sim_grid::SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg
}

pub(super) fn saved(r: &Rig) -> Rc<RamSegment> {
    // The fake department cannot be serialized.
    *r.s.department.borrow_mut() = None;
    r.set_cell(0, 0, 0x10);
    r.set_cell(31, 31, 0x75);
    r.s.grid58().set_tract_value(2, 3, 9);
    r.s.set_cycle_count(17);
    r.s.set_average_pollution(23);
    r.s.set_upkeep_total(1 << 40);
    r.s.set_num_polluted_water_sources(2);
    r.s.set_water_demand(5000);
    r.s.set_num_distressed_pipes(4);
    r.s.set_num_burst_pipes(1);
    r.s.set_water_production_capacity(11);
    r.s.set_water_consumed(12);
    r.s.set_water_imported(13);
    r.s.set_water_exported(14);
    for (x, capacity, production) in [(5, 100, 90), (6, 200, 150)] {
        r.s.producers.borrow_mut().push(Rc::new(RefCell::new(WaterProducer {
            x,
            z: x + 1,
            lot_min_x: x,
            lot_min_z: x + 1,
            lot_max_x: x + 2,
            lot_max_z: x + 3,
            capacity,
            production,
            efficiency: 0.9,
            polluted: 1,
            ..WaterProducer::default()
        })));
    }
    // A reload restores the current producer as the first one with the same occupant, and these
    // producers have none: start from that state so a second save can match the first.
    let first = r.s.producers.borrow()[0].clone();
    *r.s.current_producer.borrow_mut() = Some(first);
    let seg = segment();
    assert!(seg.write(&*r.s, KEY.0, KEY.1, KEY.2));
    seg
}

/// Behaviour: the save record starts with version 4. Why: the original writes it first and refuses
/// to read any other.
#[test]
fn record_starts_with_version_four() {
    let r = rig();
    let seg = saved(&r);
    let rec = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    assert_eq!(&rec[..2], &4u16.to_le_bytes());
}

/// Behaviour: a record of another version is rejected. Why: Read returns false without loading.
#[test]
fn other_versions_are_rejected() {
    let r = rig();
    let seg = saved(&r);
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    rec[0] = 3;
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = PlumbingSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.grids_ready());
}

/// Behaviour: reloading a city restores the water map, the counters and the sources in order.
/// Why: Read mirrors Write, appends the producers and restarts the state machine at 0.
#[test]
fn reload_restores_the_water_state() {
    let r = rig();
    let seg = saved(&r);
    let b = PlumbingSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!((b.cell_count_x(), b.cell_count_z(), b.bitmap_size()), (SIDE, SIDE, SIDE));
    assert_eq!(b.st.borrow().cells.as_ref(), r.s.st.borrow().cells.as_ref());
    assert_eq!(b.grid58().get_tract_value(2, 3), 9);
    assert_eq!((b.cycle_count(), b.average_pollution(), b.upkeep_total()), (17, 23, 1 << 40));
    assert_eq!(b.num_polluted_water_sources(), 2);
    assert_eq!(b.water_demand(), 5000);
    assert_eq!((b.num_distressed_pipes(), b.num_burst_pipes()), (4, 1));
    let s = &*b;
    assert_eq!(PlumbingSimulatorInterface::get_water_production_capacity(s), 11);
    assert_eq!(PlumbingSimulatorInterface::get_water_consumed(s), 12);
    assert_eq!(PlumbingSimulatorInterface::get_water_imported(s), 13);
    assert_eq!(PlumbingSimulatorInterface::get_water_exported(s), 14);
    let p: Vec<WaterProducer> = b.producers.borrow().iter().map(|p| p.borrow().clone()).collect();
    assert_eq!(p.len(), 2);
    assert_eq!((p[0].x, p[0].z, p[0].lot_max_x, p[0].lot_max_z, p[0].capacity, p[0].production), (5, 6, 7, 8, 100, 90));
    assert_eq!((p[1].x, p[1].capacity, p[1].production), (6, 200, 150));
    assert_eq!((b.idle_state(), b.grids_ready()), (0, true));
}

/// Behaviour: efficiency and the pollution mark are recomputed after a load, not saved. Why: the
/// writer skips both and the reader zeroes them.
#[test]
fn efficiency_and_pollution_mark_are_not_saved() {
    let r = rig();
    let seg = saved(&r);
    let b = PlumbingSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    for p in b.producers.borrow().iter() {
        assert_eq!((p.borrow().efficiency, p.borrow().polluted), (0.0, 0));
    }
}

/// Offset of the two cell counts: version, then the two grids' object references.
const CELL_COUNTS_AT: usize = 2 + 4 + 4;
/// Offset of the producer count: the cell counts, the 32 x 32 map, the cycle count, the average
/// pollution and the 64-bit upkeep total.
const PRODUCER_COUNT_AT: usize = CELL_COUNTS_AT + 8 + 32 * 32 + 4 + 4 + 8;

/// Saves the rig, edits the record, and reads it into a new simulator: the read's result and the
/// simulator.
fn read_edited(edit: impl FnOnce(&mut Vec<u8>)) -> (bool, Rc<PlumbingSimulator>) {
    let r = rig();
    let seg = saved(&r);
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    edit(&mut rec);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = PlumbingSimulator::new();
    (seg.read(&*b, KEY.0, KEY.1, KEY.2), b)
}

/// Behaviour: cell counts that no city has (negative, or a side past the vector limit) fail the
/// load before the map is allocated. Why: Write stores the city's own cell counts, so any other
/// value is a corrupt record; sizing the map from it would allocate gigabytes.
#[test]
fn cell_counts_past_the_limit_fail_without_allocating() {
    for (cx, cz) in [(2000u32, 2000u32), (u32::MAX, 1)] {
        let (ok, b) = read_edited(|rec| {
            rec[CELL_COUNTS_AT..CELL_COUNTS_AT + 4].copy_from_slice(&cx.to_le_bytes());
            rec[CELL_COUNTS_AT + 4..CELL_COUNTS_AT + 8].copy_from_slice(&cz.to_le_bytes());
        });
        assert!(!ok, "{cx} x {cz}");
        assert!(b.st.borrow().cells.is_none(), "{cx} x {cz}");
    }
}

/// Behaviour: a map already allocated smaller than the record's cell counts fails the load instead
/// of writing past its end. Why: the reader only allocates a missing map.
#[test]
fn cell_map_smaller_than_the_record_fails_the_load() {
    let r = rig();
    let seg = saved(&r);
    let b = PlumbingSimulator::new();
    b.st.borrow_mut().cells = Some(vec![0u8; 4]);
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
}

/// Behaviour: a producer count the record cannot supply fails the load and adds no producer. Why:
/// each producer is at least 40 bytes, so the stream runs out; the old loop kept pushing default
/// producers for the whole stored count.
#[test]
fn producer_count_past_the_record_adds_nothing() {
    let (ok, b) = read_edited(|rec| {
        assert_eq!(rec[PRODUCER_COUNT_AT..PRODUCER_COUNT_AT + 4], 2u32.to_le_bytes(), "the producer count");
        rec[PRODUCER_COUNT_AT..PRODUCER_COUNT_AT + 4].copy_from_slice(&100_000u32.to_le_bytes());
        rec.truncate(PRODUCER_COUNT_AT + 8);
    });
    assert!(!ok);
    assert!(b.producers.borrow().is_empty());
}

/// Behaviour: a pipe count the record cannot supply fails the load and adds no pipe. Why: as for the
/// producers; the old loop pushed a null pipe for every stored count.
#[test]
fn pipe_count_past_the_record_adds_nothing() {
    let (ok, b) = read_edited(|rec| {
        // The record ends with the three pipe counters, no pipes, a null department and four totals.
        let at = rec.len() - 32 - 4 - 12;
        assert_eq!(rec[at..at + 4], [0; 4], "the pipe count");
        rec[at..at + 4].copy_from_slice(&100_000u32.to_le_bytes());
        rec.truncate(at + 12);
    });
    assert!(!ok);
    assert!(b.pipes.borrow().is_empty());
}

/// Behaviour: a record cut in its last total fails the load. Why: the totals are part of the record
/// Write produces, so a short one is corrupt.
#[test]
fn record_cut_in_the_last_total_fails_the_load() {
    assert!(!read_edited(|rec| rec.truncate(rec.len() - 1)).0);
}

/// Behaviour: saving a reloaded city gives the same record. Why: nothing is lost or reordered; the
/// current producer is found again as the first one with the same (here absent) occupant.
#[test]
fn reloaded_state_saves_the_same_bytes() {
    let r = rig();
    let seg = saved(&r);
    let b = PlumbingSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let again = segment();
    assert!(again.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2), seg.record(KEY.0, KEY.1, KEY.2));
}
