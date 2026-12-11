//! The plain-data state of the lot developer: thread-safety, typed load errors and the save round trip.
use super::*;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (0xa990_bfe0, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn lot_developer_state_is_send_and_sync() {
    assert_send_sync::<LotDeveloperState>();
}

/// A developer with distinct values in the saved fields and two null buildings.
fn filled() -> Rc<LotDeveloper> {
    let d = LotDeveloper::new();
    d.set_terrain_vertices_x(257);
    d.set_terrain_size_x(4096.0);
    d.set_terrain_size_z(2048.0);
    d.buildings.borrow_mut().push_back(None);
    d.buildings.borrow_mut().push_back(None);
    d.set_buildings_cursor(Some(1));
    d.set_night_change_mode(2);
    d.set_buildings_lit(true);
    d
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<LotDeveloper>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.sim.read_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    framework::gzclsid! {
        /// The probe's class.
        return 0x1234_5678
    }
}

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<LotDeveloper>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: LotDeveloper::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.clone())
}

fn written() -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a record of any version other than 1 is refused with the version it carries.
/// Why: the original proceeds only for version 1.
#[test]
fn other_versions_are_a_typed_error() {
    assert_eq!(probe(2u16.to_le_bytes().to_vec()).0, Err(LoadError::UnsupportedVersion { expected: 1, got: 2 }));
}

/// Behaviour: a building count above the accepted limit is refused with the count and the limit, and no building
/// slot is allocated. Why: the count comes from the file and must not size an allocation.
#[test]
fn oversized_building_count_is_a_typed_error() {
    let mut rec = 1u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&0i32.to_le_bytes());
    rec.extend_from_slice(&1f32.to_le_bytes());
    rec.extend_from_slice(&1f32.to_le_bytes());
    rec.extend_from_slice(&(MAX_SAVED_BUILDINGS + 1).to_le_bytes());
    let (r, d) = probe(rec);
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: MAX_SAVED_BUILDINGS + 1, max: MAX_SAVED_BUILDINGS }));
    assert!(d.buildings.borrow().is_empty());
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let rec = written();
    for cut in 0..rec.len() {
        assert!(probe(rec[..cut].to_vec()).0.is_err(), "a record cut at {cut} of {} bytes must not load", rec.len());
    }
    assert_eq!(probe(rec).0, Ok(()));
}

/// Behaviour: every saved scalar is stored back into the state by a load, and the tick length is reset to 0.
/// Why: the typed reader must not drop a field that the plain read stored.
#[test]
fn load_restores_every_saved_field() {
    let (r, d) = probe(written());
    assert_eq!(r, Ok(()));
    assert_eq!(d.terrain_vertices_x(), 257);
    assert_eq!(d.terrain_size_x(), 4096.0);
    assert_eq!(d.terrain_size_z(), 2048.0);
    assert_eq!(d.buildings.borrow().len(), 2);
    assert_eq!(d.buildings_cursor(), Some(1));
    assert_eq!(d.night_change_mode(), 2);
    assert!(d.buildings_lit());
    assert_eq!(d.animation_tick_ms(), 0);
}

/// Behaviour: writing a loaded developer reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let rec = written();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    let loaded = LotDeveloper::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    let again = RamSegment::new();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), rec);
}

/// Behaviour: the getters and setters of the plain fields and the scoped views share one state.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let d = LotDeveloper::new();
    d.set_flat_tolerance(0.75);
    d.response_curve_mut().set_response_curve_data(&[GridPoint { x: 0.0, y: 7.0 }, GridPoint { x: 100.0, y: 7.0 }]);
    assert_eq!(d.st.borrow().flat_tolerance, 0.75);
    assert_eq!(d.st.borrow().response_curve.get_output_value(50.0), 7.0);
}
