//! The plain-data state of the police simulator: thread-safety, checked loading and the save round trip.

use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (K_GZCLSID, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn police_state_is_send_and_sync() {
    assert_send_sync::<PoliceState>();
}

fn filled() -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    p.set_jail_capacity(1);
    p.set_jail_population(2);
    p.set_criminal_count(3);
    p.set_last_month_arrests(4);
    p.set_arrests(5);
    p.set_unsolved_crimes(6);
    p.set_last_month_crimes(7);
    p.set_crimes(8);
    p.base.put_flag_e8(true);
    p.base.put_value_ec(2_450_000);
    p
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<PoliceSimulator>,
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
        /// The police simulator's class.
        return K_GZCLSID
    }
}

fn probe_result(record: Vec<u8>) -> (Result<(), LoadError>, bool) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: PoliceSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.loaded())
}

fn written() -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a record newer than version 8 is refused with the version it carries, and the loaded flag stays clear.
/// Why: the original returns false before it reads anything else.
#[test]
fn newer_version_is_a_typed_error() {
    let _s = Setup::new();
    assert_eq!(
        probe_result(9u16.to_le_bytes().to_vec()),
        (Err(LoadError::UnsupportedVersion { expected: 8, got: 9 }), false)
    );
}

/// Behaviour: an occupant list count above the limit is refused without panic, and the loaded flag is still set.
/// Why: the original sets the flag once the base was read, even when a list then fails.
#[test]
fn oversized_list_count_fails_but_marks_loaded() {
    let _s = Setup::new();
    let mut rec = written();
    let at = rec.len() - 44;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    assert_eq!(probe_result(rec), (Err(LoadError::StreamError), true));
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let _s = Setup::new();
    let rec = written();
    for cut in 0..rec.len() {
        assert!(
            probe_result(rec[..cut].to_vec()).0.is_err(),
            "a record cut at {cut} of {} bytes must not load",
            rec.len()
        );
    }
    assert_eq!(probe_result(rec).0, Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let _s = Setup::new();
    let rec = written();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    let loaded = PoliceSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    let again = RamSegment::new();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), rec);
}

/// Behaviour: the getters and setters of the plain fields share one state, curves included.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let p = PoliceSimulator::new();
    p.set_arrest_threshold(16);
    p.set_max_funding(Percentage(1.2));
    assert_eq!((p.st.borrow().arrest_threshold, p.st.borrow().max_funding), (16, Percentage(1.2)));
    p.st.borrow_mut()
        .strike_curve
        .set_response_curve_data(&[GridPoint { x: 0.0, y: 7.0 }, GridPoint { x: 100.0, y: 7.0 }]);
    assert_eq!(p.st.borrow().strike_curve.get_output_value(50.0), 7.0);
}
