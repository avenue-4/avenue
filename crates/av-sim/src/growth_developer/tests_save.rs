//! The growth developer's save record.
use super::tests_support::*;
use super::*;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_GROWTH_DEVELOPER, 0, 1);

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(0x49b9_e602, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg.register_class(0x49b9_e605, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    seg.register_class(0x49b9_e604, || SimGrid::<u16>::new() as Rc<dyn Serializable>);
    seg
}

fn saved() -> Rc<GrowthDeveloper> {
    let d = developer(1, 2);
    d.set_last_population_demand(-17);
    d.set_total_capacity(1234);
    d.zoned_cell_count_map.borrow().as_ref().unwrap().set_tract_value(1, 0, 3);
    d.desirability_map.borrow().as_ref().unwrap().set_tract_value(0, 1, -9);
    d.population_map.borrow().as_ref().unwrap().set_tract_value(1, 1, 55);
    d.capacity_map.borrow().as_ref().unwrap().set_tract_value(0, 0, 400);
    d.max_capacity_map.borrow().as_ref().unwrap().set_tract_value(1, 0, 800);
    d
}

/// Behaviour: the record opens with version 1, the last population demand and the total capacity. Why: the original writes a `u16` 1, a signed 32-bit value and an unsigned 32-bit value before the grids.
#[test]
fn record_starts_with_version_demand_and_capacity() {
    let seg = segment();
    assert!(seg.write(&*saved(), KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &1u16.to_le_bytes());
    assert_eq!(&rec[2..6], &(-17i32).to_le_bytes());
    assert_eq!(&rec[6..10], &1234u32.to_le_bytes());
}

/// Behaviour: loading a saved city restores the demand, the capacity and the five saved grids. Why: the original reads them back in the order it wrote them.
#[test]
fn round_trip_restores_the_grids() {
    let seg = segment();
    assert!(seg.write(&*saved(), KEY.0, KEY.1, KEY.2));
    let b = GrowthDeveloper::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!((b.last_population_demand(), b.total_capacity()), (-17, 1234));
    assert_eq!(b.zoned_cell_count_map.borrow().as_ref().unwrap().get_tract_value(1, 0), 3);
    assert_eq!(b.desirability_map.borrow().as_ref().unwrap().get_tract_value(0, 1), -9);
    assert_eq!(b.population_map.borrow().as_ref().unwrap().get_tract_value(1, 1), 55);
    assert_eq!(b.capacity_map.borrow().as_ref().unwrap().get_tract_value(0, 0), 400);
    assert_eq!(b.max_capacity_map.borrow().as_ref().unwrap().get_tract_value(1, 0), 800);
    assert!(b.working_desirability_map.borrow().is_none(), "the working map is not saved");
}

/// Behaviour: a record of another version is refused and nothing changes. Why: the original returns false unless the version is 1.
#[test]
fn another_version_is_refused() {
    let seg = segment();
    let mut rec = 2u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&[0u8; 8]);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = GrowthDeveloper::new();
    b.set_total_capacity(7);
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.total_capacity(), 7);
}
