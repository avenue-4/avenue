//! Tests of the pollution simulator's save record: the version, the field order and the round trip of the counters a reloaded city must keep.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (0x8990_c065, 0, 1);

/// Sets every counter the record carries to a distinct value.
fn filled() -> Rc<PollutionSimulator> {
    let s = PollutionSimulator::new();
    s.set_cell_x(14);
    s.set_cell_z(6);
    s.set_recycling_center_count(0);
    s.set_average_air_value(1111);
    s.set_average_water_value(2222);
    s.set_air_sum(-3);
    s.set_water_sum(44);
    s.set_water_demand_sum(555);
    s.set_water_treated_sum(666);
    s.set_prev_water_demand_sum(777);
    s.set_prev_water_treated_sum(888);
    s.set_sample_count(9);
    s.set_average_garbage_value(65_001);
    s.set_monthly_incinerator_capacity(12_000);
    s.set_monthly_waste_to_energy_capacity(3_400);
    s.set_recycling_center_effect(0.375);
    s.set_garbage_uncollected(1);
    s.set_total_garbage_uncollected(70_000);
    s.set_value_2d0(-5_000_000_000);
    s.set_sanitation_expense(123_456_789_012);
    s.set_garbage_abducted_prev_month(21);
    s.set_garbage_produced_prev_month(1_000_000_000_001);
    s.set_garbage_imported_prev_month(2);
    s.set_garbage_exported_prev_month(3);
    s.set_garbage_recycled_prev_month(4.5);
    s.set_garbage_incinerated_prev_month(5);
    s.set_garbage_converted_to_energy_prev_month(6);
    s.set_garbage_landfilled_prev_month(7);
    s.set_garbage_produced(8);
    s.set_garbage_imported(9);
    s.set_garbage_exported(10);
    s.set_garbage_recycled(11.25);
    s.set_garbage_incinerated(12);
    s.set_garbage_converted_to_energy(13);
    s.set_garbage_landfilled(14);
    s.set_garbage_abducted(15);
    s.set_garbage_export_capacity(-16);
    s.set_active_landfill_count(17);
    s.set_cells_per_day(18);
    for (i, f) in s.st.borrow_mut().flags.iter_mut().enumerate() {
        *f = u8::from(i % 2 == 0);
    }
    s.set_funding_effect(0.8125);
    s.set_garbage_supply(19);
    s.set_garbage_capacity(20);
    s
}

/// Everything the record holds, as one comparable value.
fn snapshot(s: &PollutionSimulator) -> Vec<u64> {
    let mut v: Vec<u64> = vec![
        u64::from(s.cell_x()),
        u64::from(s.cell_z()),
        s.recycling_center_count().cast_unsigned().into(),
        s.average_air_value().cast_unsigned().into(),
        s.average_water_value().cast_unsigned().into(),
        s.air_sum().cast_unsigned().into(),
        s.water_sum().cast_unsigned().into(),
        s.water_demand_sum().cast_unsigned().into(),
        s.water_treated_sum().cast_unsigned().into(),
        s.prev_water_demand_sum().cast_unsigned().into(),
        s.prev_water_treated_sum().cast_unsigned().into(),
        u64::from(s.sample_count()),
        u64::from(s.average_garbage_value()),
        s.monthly_incinerator_capacity().cast_unsigned().into(),
        s.monthly_waste_to_energy_capacity().cast_unsigned().into(),
        u64::from(s.recycling_center_effect().to_bits()),
        u64::from(s.garbage_uncollected()),
        s.total_garbage_uncollected().cast_unsigned().into(),
        s.value_2d0().cast_unsigned(),
        s.sanitation_expense().cast_unsigned(),
        u64::from(s.garbage_abducted_prev_month()),
        s.garbage_produced_prev_month().cast_unsigned(),
        s.garbage_imported_prev_month().cast_unsigned(),
        s.garbage_exported_prev_month().cast_unsigned(),
        s.garbage_recycled_prev_month().to_bits(),
        s.garbage_incinerated_prev_month().cast_unsigned(),
        s.garbage_converted_to_energy_prev_month().cast_unsigned(),
        s.garbage_landfilled_prev_month().cast_unsigned(),
        s.garbage_produced().cast_unsigned(),
        s.garbage_imported().cast_unsigned(),
        s.garbage_exported().cast_unsigned(),
        s.garbage_recycled().to_bits(),
        s.garbage_incinerated().cast_unsigned(),
        s.garbage_converted_to_energy().cast_unsigned(),
        s.garbage_landfilled().cast_unsigned(),
        u64::from(s.garbage_abducted()),
        s.garbage_export_capacity().cast_unsigned().into(),
        u64::from(s.active_landfill_count()),
        s.cells_per_day().cast_unsigned().into(),
        u64::from(s.funding_effect().to_bits()),
        s.garbage_supply().cast_unsigned().into(),
        s.garbage_capacity().cast_unsigned().into(),
    ];
    v.extend(s.st.borrow().flags.iter().map(|f| u64::from(*f)));
    v
}

/// Behaviour: a record starts with the version 4 as a 16-bit value, and the writer reports success. Why: the original writes version 4 first and always answers true.
#[test]
fn write_starts_with_version_four() {
    let seg = RamSegment::new();
    let s = filled();
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &4u16.to_le_bytes());
}

/// Behaviour: reading marks the simulator as loaded, so `Init` keeps what was read. Why: `Read` sets the loaded byte, and `Init` skips its grid creation and counter reset when it is set.
#[test]
fn read_marks_the_simulator_as_loaded() {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let b = PollutionSimulator::new();
    assert!(!b.loaded());
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.loaded());
}

/// Behaviour: a record with a version above 4 is refused and nothing is read. Why: the original returns false when the version is greater than 4.
#[test]
fn read_refuses_a_newer_version() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, 5u16.to_le_bytes().to_vec());
    let b = PollutionSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded());
    assert_eq!(b.sample_count(), 0);
}

/// Behaviour: the class id of the saved object is `0x8990c065`. Why: the saved game finds the simulator again by this id.
#[test]
fn class_id_is_the_saved_one() {
    let s = PollutionSimulator::new();
    assert_eq!(Serializable::get_gzclsid(&*s), 0x8990_c065);
}

/// Behaviour: the garbage grid of a city survives a reload: its tract size and values come back. Why: the record holds the eight grids in order (the four auxiliary ones, then the four pollution ones), each written as a serialized object.
#[test]
fn grids_survive_a_round_trip() {
    use ::av_lib::sim_grid::SimGridCity;
    struct C;
    impl SimGridCity for C {
        fn cell_count_x(&self) -> i32 {
            16
        }
        fn cell_count_z(&self) -> i32 {
            16
        }
        fn cell_width_x(&self) -> f32 {
            16.0
        }
        fn cell_width_z(&self) -> f32 {
            16.0
        }
    }
    let grid_clsid = {
        let g = SimGrid::<i16>::new();
        Serializable::get_gzclsid(&*g)
    };
    let seg = RamSegment::new();
    seg.register_class(grid_clsid, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    let a = PollutionSimulator::new();
    for i in 0..4usize {
        let g = SimGrid::<i16>::new();
        g.set_tract_size_on(2, &C);
        let g: Rc<dyn SimGridInterface<i16>> = g;
        g.set_instance_id(0x300 + i.trunc::<u32>());
        g.set_tract_value(i.trunc::<i32>(), 1, 100 + i16::try_from(i).unwrap());
        *a.pollution_grids[i].borrow_mut() = Some(g);
    }
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = PollutionSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    for i in 0..4usize {
        let g = b.pollution_grids[i].borrow().clone().expect("grid read back");
        assert_eq!(g.get_instance_id(), 0x300 + i.trunc::<u32>());
        assert_eq!(g.get_tract_count_x(), 8);
        assert_eq!(g.get_tract_value(i.trunc::<i32>(), 1), 100 + i16::try_from(i).unwrap());
    }
}

/// Sets the daily iterator to distinct values so its bytes can be told apart.
fn set_iterator(s: &PollutionSimulator) {
    let mut it_st = s.st.borrow_mut();
    let it = &mut it_st.iterator;
    it.valid = 2;
    it.flags = 3;
    it.state = 4;
    it.rect.left = 5;
    it.rect.top = 6;
    it.rect.right = 7;
    it.rect.bottom = 8;
    it.modulus = 9;
    it.cells = vec![0x0a0b, 0x0c0d];
    it.counter_30 = 10;
    it.current = 11;
    it.step = 12;
}

/// The bytes the original's Write produces for `filled()` with `set_iterator`, field by field (little endian).
fn golden_record() -> Vec<u8> {
    let mut e: Vec<u8> = Vec::new();
    let u32le = |e: &mut Vec<u8>, v: u32| e.extend_from_slice(&v.to_le_bytes());
    let i32le = |e: &mut Vec<u8>, v: i32| e.extend_from_slice(&v.to_le_bytes());
    let i64le = |e: &mut Vec<u8>, v: i64| e.extend_from_slice(&v.to_le_bytes());
    e.extend_from_slice(&4u16.to_le_bytes()); // version
    for _ in 0..8 {
        u32le(&mut e, 0); // the eight grids (four auxiliary, four pollution): null objects
    }
    u32le(&mut e, 14); // cell x
    u32le(&mut e, 6); // cell z
    for _ in 0..4 {
        u32le(&mut e, 0); // water treatment, incinerator, waste-to-energy, recycling lists: empty
    }
    u32le(&mut e, 0); // recycling center count
    u32le(&mut e, 1111); // average air value
    u32le(&mut e, 2222); // average water value
    i32le(&mut e, -3); // air sum
    i32le(&mut e, 44); // water sum
    i32le(&mut e, 555); // water demand sum
    i32le(&mut e, 666); // water treated sum
    i32le(&mut e, 777); // previous water demand sum
    i32le(&mut e, 888); // previous water treated sum
    u32le(&mut e, 9); // sample count
    e.extend_from_slice(&65_001u16.to_le_bytes()); // average garbage value (16 bits)
    u32le(&mut e, 12_000); // monthly incinerator capacity
    u32le(&mut e, 3_400); // monthly waste-to-energy capacity
    e.extend_from_slice(&0.375f32.to_le_bytes()); // recycling center effect
    e.push(1); // garbage uncollected flag
    u32le(&mut e, 70_000); // total garbage uncollected
    i64le(&mut e, -5_000_000_000); // 64-bit value at 0x2d0
    i64le(&mut e, 123_456_789_012); // sanitation expense
    u32le(&mut e, 21); // garbage abducted previous month
    i64le(&mut e, 1_000_000_000_001); // garbage produced previous month
    i64le(&mut e, 2); // garbage imported previous month
    i64le(&mut e, 3); // garbage exported previous month
    e.extend_from_slice(&4.5f64.to_le_bytes()); // garbage recycled previous month
    i64le(&mut e, 5); // garbage incinerated previous month
    i64le(&mut e, 6); // garbage converted to energy previous month
    i64le(&mut e, 7); // garbage landfilled previous month
    i64le(&mut e, 8); // garbage produced
    i64le(&mut e, 9); // garbage imported
    i64le(&mut e, 10); // garbage exported
    e.extend_from_slice(&11.25f64.to_le_bytes()); // garbage recycled
    i64le(&mut e, 12); // garbage incinerated
    i64le(&mut e, 13); // garbage converted to energy
    i64le(&mut e, 14); // garbage landfilled
    u32le(&mut e, 15); // garbage abducted
    i32le(&mut e, -16); // garbage export capacity
    u32le(&mut e, 17); // active landfill count
    u32le(&mut e, 18); // cells per day
    e.extend_from_slice(&[2, 3, 4]); // iterator: signed byte, signed byte, unsigned byte
    for v in [5, 6, 7, 8, 9] {
        i32le(&mut e, v); // iterator rect (left, top, right, bottom), then modulus
    }
    u32le(&mut e, 2); // iterator element count
    e.extend_from_slice(&0x0a0bu16.to_le_bytes());
    e.extend_from_slice(&0x0c0du16.to_le_bytes());
    for v in [10, 11, 12] {
        i32le(&mut e, v); // iterator f30, current, f38
    }
    e.extend_from_slice(&[1, 0, 1, 0]); // the four flag bytes
    e.extend_from_slice(&0.8125f32.to_le_bytes()); // funding effect
    i32le(&mut e, 19); // garbage supply
    i32le(&mut e, 20); // garbage capacity
    u32le(&mut e, 0); // budget: null object
    e
}

/// Behaviour: the record is written field by field in the original's order, with the eight grids first and the budget last.
/// Why: the original Write emits the grids, the position, the four occupant lists, the counters, the 64-bit totals, the daily iterator, the flags, the funding effect, the garbage supply and capacity, then the budget.
#[test]
fn write_matches_original_byte_layout() {
    let seg = RamSegment::new();
    let s = filled();
    set_iterator(&s);
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.record(KEY.0, KEY.1, KEY.2).unwrap(), golden_record());
}

/// Behaviour: a record that ends inside the daily iterator's cell list fails the read and the simulator is not marked as loaded. Why: the original reads one cell per counted element, so a count the record cannot supply is a broken record.
#[test]
fn read_fails_when_the_record_cannot_supply_the_iterator() {
    let seg = RamSegment::new();
    let s = filled();
    set_iterator(&s);
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    // Keeps the first of the two cells: drops the second, the iterator tail and everything after it.
    rec.truncate(rec.len() - 34);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = PollutionSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded());
}

/// Behaviour: a record cut short in its trailing fields fails the read and the simulator is not marked as loaded. Why: the original writes the garbage supply, capacity and budget last, so a record without them is broken.
#[test]
fn read_fails_on_a_record_cut_in_the_trailing_fields() {
    for cut in [1, 6, 10] {
        let mut rec = golden_record();
        rec.truncate(rec.len() - cut);
        let seg = RamSegment::new();
        seg.set_record(KEY.0, KEY.1, KEY.2, rec);
        let b = PollutionSimulator::new();
        assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2), "cut {cut}");
        assert!(!b.loaded());
    }
}

/// Behaviour: an occupant list count above 9,999,999 fails the read and the simulator is not marked as loaded. Why: no save holds such a list, so the record is broken.
#[test]
fn read_fails_on_a_refused_occupant_list_count() {
    let mut rec = golden_record();
    // The first list count follows the version, the eight null grids and the cell position.
    rec[42..46].copy_from_slice(&10_000_000u32.to_le_bytes());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = PollutionSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded());
}

/// Behaviour: the file's program-start generator is seeded with the local time as seconds counted from Julian day 0, xor the salt. Why: the original builds the generator in a static initializer, which runs before the time module sets its reference date.
#[test]
fn static_generator_seed_counts_from_julian_day_zero() {
    use ::av_lib::lot_base_texture_occupant::{local_time_random_seed, static_random_seed};
    let now = framework::class_registry::LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };
    assert_eq!(seed_at(now), static_random_seed(now, RANDOM_SEED_XOR));
    assert_ne!(seed_at(now), local_time_random_seed(now, RANDOM_SEED_XOR));
}

/// Behaviour: a record laid out like the original's Write fills every field from its own position.
/// Why: the original Read consumes the bytes in the order its Write produced them.
#[test]
fn read_of_original_byte_layout_fills_fields() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, golden_record());
    let b = PollutionSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(snapshot(&b), snapshot(&filled()));
    let it_st = b.st.borrow();
    let it = &it_st.iterator;
    assert_eq!((it.valid, it.flags, it.state), (2, 3, 4));
    assert_eq!((it.rect.left, it.rect.top, it.rect.right, it.rect.bottom), (5, 6, 7, 8));
    assert_eq!(it.modulus, 9);
    assert_eq!(it.cells, vec![0x0a0b, 0x0c0d]);
    assert_eq!((it.counter_30, it.current, it.step), (10, 11, 12));
}

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell, so the state can move between threads and be compared as plain data.
#[test]
fn pollution_state_is_send_and_sync() {
    assert_send_sync::<PollutionState>();
}

/// Reads a record through `read_state_checked` and keeps the typed result.
struct Probe {
    sim: Rc<PollutionSimulator>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.sim.read_state_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    fn get_gzclsid(&self) -> u32 {
        KEY.0
    }
}

fn probe(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let p = Probe { sim: PollutionSimulator::new(), result: RefCell::new(None) };
    seg.read(&p, KEY.0, KEY.1, KEY.2);
    p.result.borrow_mut().take().expect("the probe was read")
}

fn written() -> (Rc<RamSegment>, Vec<u8>) {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let record = seg.record(KEY.0, KEY.1, KEY.2).expect("the simulator record");
    (seg, record)
}

/// Behaviour: a record newer than version 4 is refused with the version it carries.
/// Why: the original returns false when the version is greater than 4.
#[test]
fn newer_version_is_a_typed_error() {
    let (seg, _) = written();
    assert_eq!(probe(&seg, 5u16.to_le_bytes().to_vec()), Err(LoadError::UnsupportedVersion { expected: 4, got: 5 }));
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let (seg, record) = written();
    for cut in 0..record.len() {
        let r = probe(&seg, record[..cut].to_vec());
        assert!(r.is_err(), "a record cut at {cut} of {} bytes must not load", record.len());
    }
    assert_eq!(probe(&seg, record), Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let (seg, record) = written();
    let loaded = PollutionSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(snapshot(&loaded), snapshot(&filled()));
    let again = RamSegment::new();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
}
