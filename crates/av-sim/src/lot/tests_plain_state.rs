//! The plain-data state of the lot: thread-safety, typed load errors and the save round trip.
use super::*;
use av_testkit::ram::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (1, 2, 3);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the lot's state holds no `Cell`, `RefCell` or COM pointer.
/// Why: the shell keeps all of it behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn lot_state_is_send_and_sync() {
    assert_send_sync::<LotState>();
}

/// A lot with distinct values in every saved field and two population maps.
fn filled() -> Rc<LotImpl> {
    let lot = LotImpl::new_default();
    lot.put_rect([5, 6, 9, 10]);
    lot.put_location([9, 6]);
    lot.put_size([5, 5]);
    lot.put_altitude(12.5);
    lot.put_slope(0.25);
    lot.put_slope_at_construction(0.5);
    lot.put_lot_configuration_id(0);
    lot.put_flags(0x38);
    lot.put_facing(2);
    lot.put_state(2);
    lot.put_condition(3);
    lot.put_zone_type(4);
    lot.put_wealth(2);
    lot.put_state_change_day(77);
    lot.put_building_type(0x1234);
    lot.put_vacate_reason(1);
    lot.put_traffic_random(42);
    *lot.populations_mut() = vec![[(0x1010u32, 7u16), (0x1020, 3)].into_iter().collect(), BTreeMap::new()];
    lot.travel_populations_mut().insert(0x4100, 9);
    lot.travel_jobs.set([1.0, 2.0, 3.0]);
    lot
}

fn written(lot: &LotImpl) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(lot, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    lot: Rc<LotImpl>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.lot.read_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    framework::gzclsid! {
        /// The probe's class.
        return 0x1234_5678
    }
}

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<LotImpl>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { lot: LotImpl::new_default(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.lot.clone())
}

/// Behaviour: a record of a version above 9 is refused with the version it carries.
/// Why: the original rejects any version it does not know.
#[test]
fn newer_versions_are_a_typed_error() {
    let (r, _) = probe(10u16.to_le_bytes().to_vec());
    assert_eq!(r, Err(LoadError::UnsupportedVersion { expected: u32::from(LOT_VERSION_WIDE), got: 10 }));
}

/// Behaviour: a trip count above the accepted limit is refused with the count and the limit, and no trip is read.
/// Why: the count comes from the file and must not drive an unbounded loop.
#[test]
fn oversized_trip_count_is_a_typed_error() {
    let mut rec = written(&filled());
    // The trip count is the u32 just before the final traffic-random byte.
    let at = rec.len() - 1 - 4;
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let (r, lot) = probe(rec);
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_SAVED_TRIPS }));
    assert!(lot.trip_data.borrow().is_empty());
}

/// Behaviour: a record cut short anywhere is a stream error, never a panic.
/// Why: a damaged save must fail the load cleanly.
#[test]
fn truncated_record_is_a_stream_error_at_every_length() {
    let full = written(&filled());
    for len in 0..full.len() {
        let (r, _) = probe(full[..len].to_vec());
        assert_eq!(r, Err(LoadError::StreamError), "cut at {len} of {}", full.len());
    }
}

/// Behaviour: save, load, save gives the same bytes, and every accessor of the loaded lot matches the original.
/// Why: the save format is the original's and the state must come back whole.
#[test]
fn save_load_save_is_byte_identical_with_accessor_parity() {
    let a = filled();
    let bytes = written(&a);
    let (r, b) = probe(bytes.clone());
    assert_eq!(r, Ok(()));
    assert_eq!(written(&b), bytes);
    assert_eq!(b.rect(), a.rect());
    assert_eq!(b.location(), a.location());
    assert_eq!(b.size(), a.size());
    assert_eq!(b.altitude(), a.altitude());
    assert_eq!(b.slope(), a.slope());
    assert_eq!(b.slope_at_construction(), a.slope_at_construction());
    assert_eq!(b.flags(), a.flags());
    assert_eq!(b.facing(), a.facing());
    assert_eq!(b.state(), a.state());
    assert_eq!(b.condition(), a.condition());
    assert_eq!(b.zone_type(), a.zone_type());
    assert_eq!(b.wealth(), a.wealth());
    assert_eq!(b.state_change_day(), a.state_change_day());
    assert_eq!(b.building_type(), a.building_type());
    assert_eq!(b.vacate_reason(), a.vacate_reason());
    assert_eq!(b.traffic_random(), a.traffic_random());
    assert_eq!(b.travel_jobs.get(), a.travel_jobs.get());
    assert_eq!(*b.populations(), *a.populations());
    assert_eq!(*b.travel_populations(), *a.travel_populations());
}
