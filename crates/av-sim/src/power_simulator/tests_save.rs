//! The power simulator's save record.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

fn filled() -> Rig {
    let r = Rig::new();
    let s = &r.sim;
    *s.department.borrow_mut() = None;
    *s.powered_grid.borrow_mut() = None;
    s.set_month_index(7);
    s.set_grid_production(1000);
    s.set_grid_consumption(900);
    s.set_shortfall_ratio(f32::from_bits(0x1234_5678));
    s.set_consumer_count(12);
    s.set_powered_consumer_count(10);
    s.set_unpowered_consumer_count(2);
    s.set_monthly_requirement(950);
    s.set_infrastructure_cost(0x1_0000_0005);
    s.set_monthly_demand(-4);
    s.st.borrow_mut().consumption_map[63][1] = -321;
    s.st.borrow_mut().monthly_production_by_type[11][9] = 55;
    s.st.borrow_mut().annual_consumption_by_type[3] = 66;
    s.st.borrow_mut().plant_count_by_type[2] = 4;
    r.wire_row(60, 63, 63);
    r.set_powered(0, 0);
    s.set_strike_start_date(17);
    s.set_byte_3a8(1);
    s.set_needs_restart(1);
    s.set_needs_aging(1);
    s.set_idle_state(3);
    r
}

/// Behaviour: one leftover flag byte is not restored. Why: Read zeroes it right after reading it.
#[test]
fn load_clears_the_spare_flag() {
    let r = filled();
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let b = PowerSimulator::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.byte_3a8(), 0);
}

/// Behaviour: a save from a newer version is refused. Why: versions above 6 are rejected.
#[test]
fn newer_version_is_refused() {
    let r = filled();
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    rec[..2].copy_from_slice(&7u16.to_le_bytes());
    seg.set_record(1, 2, 3, rec);
    let b = PowerSimulator::new();
    assert!(!seg.read(&*b, 1, 2, 3));
    assert_eq!(b.month_index(), 0);
}

/// Behaviour: old saves stored the shortfall as hundredths. Why: before version 6 the field is a signed integer multiplied by 0.01.
#[test]
fn version_5_shortfall_is_in_hundredths() {
    let r = filled();
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    let marker = 0x1234_5678u32.to_le_bytes();
    let at = rec.windows(4).position(|w| w == marker).expect("the shortfall in the record");
    rec[at..at + 4].copy_from_slice(&(-50i32).to_le_bytes());
    rec[..2].copy_from_slice(&5u16.to_le_bytes());
    seg.set_record(1, 2, 3, rec);
    let b = PowerSimulator::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.shortfall_ratio(), -50.0f32 * 0.01);
    assert_eq!(b.consumer_count(), 12);
}

/// Marks cells and bitmap words so a swapped field or a transposed table shows up in the bytes.
fn mark_extras(r: &Rig) {
    let s = &r.sim;
    s.set_monthly_production(11);
    s.set_monthly_consumption(12);
    s.set_monthly_import(13);
    s.set_monthly_export(14);
    s.set_power_plant_count(5);
    s.set_byte_350(1);
    s.st.borrow_mut().consumption_map[2][3] = 7;
    s.st.borrow_mut().consumption_map[3][2] = 9;
    let st = &mut *s.st.borrow_mut();
    for (bits, at, v) in [
        (&mut st.bits_328, 0, 0x0328_0328),
        (&mut st.bits_330, 1, 0x0330_0000),
        (&mut st.bits_348, 2, 0x0348_0000),
        (&mut st.bits_340, 3, 0x0340_0340),
    ] {
        let b = bits.as_mut().unwrap();
        b.fill(0);
        b[at] = v;
    }
}

/// The bytes the original's Write produces for `filled()` plus `mark_extras`, field by field (little endian).
fn golden_record() -> Vec<u8> {
    golden_record_with_plant_count(5)
}

/// [`golden_record`] with `plants` as the power plant count. The Write takes the plant entries from the list (empty
/// here) but stores the count field, while Read loops over that count: only a count of 0 makes a record Read can
/// walk without plant entries.
fn golden_record_with_plant_count(plants: i32) -> Vec<u8> {
    let mut e: Vec<u8> = Vec::new();
    let i32le = |e: &mut Vec<u8>, v: i32| e.extend_from_slice(&v.to_le_bytes());
    let u32le = |e: &mut Vec<u8>, v: u32| e.extend_from_slice(&v.to_le_bytes());
    e.extend_from_slice(&6u16.to_le_bytes()); // version
    u32le(&mut e, 0); // department budget: null object
    i32le(&mut e, 7); // month index
    i32le(&mut e, 1000); // grid production
    i32le(&mut e, 900); // grid consumption
    e.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // shortfall ratio (float bits)
    i32le(&mut e, 12); // consumer count
    i32le(&mut e, 10); // powered consumer count
    i32le(&mut e, 2); // unpowered consumer count
    i32le(&mut e, 950); // monthly requirement
    e.extend_from_slice(&0x1_0000_0005i64.to_le_bytes()); // infrastructure cost (64 bits)
    i32le(&mut e, 11); // monthly production
    i32le(&mut e, 12); // monthly consumption
    i32le(&mut e, 13); // monthly import
    i32le(&mut e, 14); // monthly export
    i32le(&mut e, -4); // monthly demand
    u32le(&mut e, 0); // powered grid: null object
    u32le(&mut e, 64); // consumption map: outer size
    u32le(&mut e, 64); // consumption map: inner size
    for i in 0..64usize {
        for j in 0..64usize {
            let v: i16 = match (i, j) {
                (63, 1) => -321,
                (2, 3) => 7,
                (3, 2) => 9,
                _ => 0,
            };
            e.extend_from_slice(&v.to_le_bytes()); // consumption map cell, outer index first
        }
    }
    for row in 0..12usize {
        for col in 0..10usize {
            i32le(&mut e, if (row, col) == (11, 9) { 55 } else { 0 }); // monthly production by type
        }
    }
    for k in 0..10usize {
        i32le(&mut e, if k == 3 { 66 } else { 0 }); // annual consumption by type
    }
    i32le(&mut e, plants); // power plant count
    for k in 0..10usize {
        i32le(&mut e, if k == 2 { 4 } else { 0 }); // plant count by type
    }
    u32le(&mut e, 0); // power pole count (the plant list has no entries and no count)
    u32le(&mut e, 0); // distressed pole count
    u32le(&mut e, 128); // bitmap word count
    let bitmap = |at: usize, v: u32| {
        let mut w = vec![0u32; 128];
        w[at] = v;
        w
    };
    let first = bitmap(0, 0x0328_0328);
    let wired = bitmap(1, 0x0330_0000);
    let powered = bitmap(2, 0x0348_0000);
    let running = bitmap(3, 0x0340_0340);
    for words in [first, wired, powered, running] {
        // Order: the bitmap, then wired, powered, and running.
        for w in words {
            u32le(&mut e, w);
        }
    }
    e.push(1); // byte at +0x350
    e.push(1); // byte at +0x3a8
    i32le(&mut e, 17); // strike start date
    e.push(1); // needs restart
    e.push(1); // needs aging
    u32le(&mut e, 3); // idle state
    e
}

/// Behaviour: the record is written in the original game's field order, with the four bitmaps
/// in the order bitmap, wired, powered, running.
/// Why: writing emits the budget, the monthly figures, the consumption map, the per-type tables,
/// the plants and poles, the bitmaps, then the trailing flags.
#[test]
fn write_matches_original_byte_layout() {
    let r = filled();
    mark_extras(&r);
    assert_eq!(r.sim.bit_words(), 128);
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let rec = seg.record(1, 2, 3).unwrap();
    let want = golden_record();
    assert_eq!(rec.len(), want.len());
    assert!(rec == want, "record differs from the original layout");
}

/// Behaviour: a record laid out like the original's Write fills every field from its own position.
/// Why: the original Read consumes the bytes in the order its Write produced them.
#[test]
fn read_of_original_byte_layout_fills_fields() {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, golden_record_with_plant_count(0));
    let b = PowerSimulator::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!((b.month_index(), b.grid_production(), b.grid_consumption()), (7, 1000, 900));
    assert_eq!(b.shortfall_ratio().to_bits(), 0x1234_5678);
    assert_eq!((b.consumer_count(), b.powered_consumer_count(), b.unpowered_consumer_count()), (12, 10, 2));
    assert_eq!(b.monthly_requirement(), 950);
    assert_eq!(b.infrastructure_cost(), 0x1_0000_0005);
    assert_eq!(
        (b.monthly_production(), b.monthly_consumption(), b.monthly_import(), b.monthly_export()),
        (11, 12, 13, 14)
    );
    assert_eq!(b.monthly_demand(), -4);
    let map_st = b.st.borrow();
    let map = &map_st.consumption_map;
    assert_eq!((map[63][1], map[2][3], map[3][2]), (-321, 7, 9));
    assert_eq!(b.st.borrow().monthly_production_by_type[11][9], 55);
    assert_eq!(b.st.borrow().annual_consumption_by_type[3], 66);
    assert_eq!(b.power_plant_count(), 0);
    assert_eq!(b.st.borrow().plant_count_by_type[2], 4);
    assert_eq!(b.bit_words(), 128);
    assert_eq!(b.st.borrow().bits_328.as_ref().unwrap()[0], 0x0328_0328);
    assert_eq!(b.st.borrow().bits_330.as_ref().unwrap()[1], 0x0330_0000);
    assert_eq!(b.st.borrow().bits_348.as_ref().unwrap()[2], 0x0348_0000);
    assert_eq!(b.st.borrow().bits_340.as_ref().unwrap()[3], 0x0340_0340);
    assert_eq!((b.byte_350(), b.strike_start_date(), b.needs_restart(), b.needs_aging()), (1, 17, 1, 1));
    assert_eq!(b.idle_state(), 3);
}

/// Behaviour: a pole count beyond any real city refuses the record instead of allocating or looping on it. Why: the count comes straight from the save and sizes the pole list.
#[test]
fn corrupt_pole_count_is_refused() {
    let r = filled();
    r.sim.set_power_pole_count(0);
    r.sim.set_distressed_pole_count(0xDEAD_BEEF);
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    let needle = [0u8, 0, 0, 0, 0xEF, 0xBE, 0xAD, 0xDE];
    let at = rec.windows(8).position(|w| w == needle).expect("pole counts in record");
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    seg.set_record(1, 2, 3, rec);
    let b = PowerSimulator::new();
    assert!(!seg.read(&*b, 1, 2, 3));
}

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell, so the state can move between threads and be compared as plain data.
#[test]
fn power_state_is_send_and_sync() {
    assert_send_sync::<PowerState>();
}

/// Reads a record through `read_state_checked` and keeps the typed result.
struct Probe {
    sim: Rc<PowerSimulator>,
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
        POWER_SIMULATOR_CLSID
    }
}

fn probe(record: Vec<u8>) -> Result<(), LoadError> {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, record);
    let p = Probe { sim: PowerSimulator::new(), result: RefCell::new(None) };
    seg.read(&p, 1, 2, 3);
    p.result.borrow_mut().take().expect("the probe was read")
}

fn written_record() -> Vec<u8> {
    let r = filled();
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    seg.record(1, 2, 3).unwrap()
}

/// Behaviour: a record newer than the current version is refused with the version it carries.
/// Why: versions above 6 are rejected before anything else is read.
#[test]
fn newer_version_is_a_typed_error() {
    let mut rec = written_record();
    rec[..2].copy_from_slice(&7u16.to_le_bytes());
    assert_eq!(probe(rec), Err(LoadError::UnsupportedVersion { expected: u32::from(SAVE_VERSION), got: 7 }));
}

/// Behaviour: a pole count beyond any real city is reported with the count and the limit.
/// Why: the count comes straight from the save and sizes the pole list.
#[test]
fn corrupt_pole_count_is_a_typed_error() {
    let r = filled();
    r.sim.set_power_pole_count(0);
    r.sim.set_distressed_pole_count(0xDEAD_BEEF);
    let seg = RamSegment::new();
    assert!(seg.write(&*r.sim, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    let needle = [0u8, 0, 0, 0, 0xEF, 0xBE, 0xAD, 0xDE];
    let at = rec.windows(8).position(|w| w == needle).expect("pole counts in record");
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        probe(rec),
        Err(LoadError::CountExceedsLimit { count: u32::MAX, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT })
    );
}

/// Behaviour: a record cut short at any byte never panics, and the whole record still loads.
/// Why: the original Read answers true after the last field, so the cut ones are only required to stay safe.
#[test]
fn every_truncated_record_loads_without_panic() {
    let rec = written_record();
    for cut in 0..rec.len() {
        let _ = probe(rec[..cut].to_vec());
    }
    assert_eq!(probe(rec), Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout. The spare flag is
/// zeroed by every load, so the first record is written with it already clear.
#[test]
fn save_load_save_is_byte_identical() {
    let r = filled();
    r.sim.set_byte_3a8(0);
    let first = RamSegment::new();
    assert!(first.write(&*r.sim, 1, 2, 3));
    let rec = first.record(1, 2, 3).unwrap();
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, rec.clone());
    let loaded = PowerSimulator::new();
    assert!(seg.read(&*loaded, 1, 2, 3));
    let again = RamSegment::new();
    assert!(again.write(&*loaded, 1, 2, 3));
    assert_eq!(again.record(1, 2, 3).unwrap(), rec);
}

/// Behaviour: a loaded simulator is ready to take a new plant at once: its grids are marked ready and no wire
/// area is left pending, so the first insertion after a reload marks its own dirty area and restarts the cycle.
/// Why: the record carries neither the pending wire rectangle nor its flag, and `Init` skips the reset of a
/// simulator whose grids came from a save.
#[test]
fn a_reloaded_simulator_has_no_pending_wire_area() {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, written_record());
    let b = PowerSimulator::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.dirty_rect_valid(), 0);
    assert!(b.grids_ready());
    assert_eq!((b.needs_restart(), b.idle_state()), (1, 3));
    b.add_dirty_rect(&GridRect { x1: 4, y1: 5, x2: 6, y2: 7 });
    assert_eq!((b.dirty_rect_valid(), b.needs_restart()), (1, 1));
    assert_eq!(b.rect_3b4(), GridRect { x1: 4, y1: 5, x2: 6, y2: 7 });
}
