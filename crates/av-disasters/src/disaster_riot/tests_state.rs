//! Riot instance and manager behaviour that needs no city services: identity, phase bookkeeping, the instance limit, and the save-game stream layout.
use super::*;
use std::cell::Cell as StdCell;

/// A memory stream that is both output and input. Reading past the end sets the error flag.
#[derive(Default)]
struct MemStream {
    buf: RefCell<Vec<u8>>,
    pos: StdCell<usize>,
    error: StdCell<bool>,
}

impl MemStream {
    fn with_bytes(bytes: &[u8]) -> Self {
        Self { buf: RefCell::new(bytes.to_vec()), ..Self::default() }
    }

    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get();
        let got: Option<[u8; N]> = self.buf.borrow().get(p..p + N).and_then(|s| s.try_into().ok());
        match got {
            Some(_) => self.pos.set(p + N),
            None => self.error.set(true),
        }
        got
    }

    fn put(&self, bytes: &[u8]) -> bool {
        self.buf.borrow_mut().extend_from_slice(bytes);
        true
    }
}

impl framework::Object for MemStream {}

impl av_api::FakeOStream for MemStream {
    fn set_uint8(&self, v: u8) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint64(&self, v: u64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
}

impl av_api::FakeIStream for MemStream {
    fn get_uint8(&self, out: &mut u8) -> bool {
        self.take::<1>().map(|b| *out = b[0]).is_some()
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        self.take::<2>().map(|b| *out = u16::from_le_bytes(b)).is_some()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        self.take::<4>().map(|b| *out = u32::from_le_bytes(b)).is_some()
    }
    fn get_sint32(&self, out: &mut i32) -> bool {
        self.take::<4>().map(|b| *out = i32::from_le_bytes(b)).is_some()
    }
    fn get_uint64(&self, out: &mut u64) -> bool {
        self.take::<8>().map(|b| *out = u64::from_le_bytes(b)).is_some()
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
}

/// Behaviour: the instance and the manager both report the riot disaster id. Why: the original `GetID` of each returns -902296826.
#[test]
fn ids_are_the_riot_constant() {
    let i = DisasterInstanceRiot::new();
    let m = DisasterManagerRiot::new();
    assert_eq!(DisasterInstance::get_id(&*i), -902_296_826);
    assert_eq!(DisasterManagerInterface::get_id(&*m), -902_296_826);
}

/// Behaviour: the class ids are fixed, the instance's one above the manager's. Why: the original returns 1245192300 for the manager and 1245192301 for the instance.
#[test]
fn class_ids_are_fixed() {
    let i = DisasterInstanceRiot::new();
    let m = DisasterManagerRiot::new();
    assert_eq!(m.get_gzclsid(), 1_245_192_300);
    assert_eq!(Serializable::get_gzclsid(&*i), 1_245_192_301);
}

/// Behaviour: a riot has no location and no damaged occupants. Why: the original returns 0 from both getters and leaves the location outputs alone.
#[test]
fn constant_getters() {
    let i = DisasterInstanceRiot::new();
    let (mut x, mut z) = (8, 9);
    assert!(!DisasterInstance::get_location(&*i, &mut x, &mut z));
    assert_eq!((x, z), (8, 9));
    assert_eq!(i.get_damaged_occupants_count(), 0);
}

/// Behaviour: a new riot is in phase 0 with no manager, and the phase getter follows the stored phase. Why: the original constructor zeroes both and `GetPhase` returns the phase field itself.
#[test]
fn phase_getter_follows_the_field() {
    let i = DisasterInstanceRiot::new();
    assert_eq!(DisasterInstance::get_phase(&*i), 0);
    assert!(DisasterInstance::get_manager(&*i).is_none());
    i.st.borrow_mut().phase = 3;
    assert_eq!(DisasterInstance::get_phase(&*i), 3);
}

/// Behaviour: with no leaders a waiting riot stays in phase 0. Why: the original `UpdatePhase` returns at once when the leader list is empty.
#[test]
fn phase_zero_without_leaders_stays() {
    let i = DisasterInstanceRiot::new();
    i.update_phase();
    assert_eq!(i.st.borrow().phase, 0);
}

/// Behaviour: a running riot that still has leaders stays in phase 1. Why: the original moves to phase 3 only when the leader list becomes empty.
#[test]
fn phase_one_with_leaders_stays() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().phase = 1;
    i.leaders.borrow_mut().push(RiotLeader::default());
    i.update_phase();
    assert_eq!(i.st.borrow().phase, 1);
}

/// Behaviour: a finished riot (phase 3) is never moved on. Why: the original only handles phases 0 and 1.
#[test]
fn phase_three_is_terminal() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().phase = 3;
    i.update_phase();
    assert_eq!(i.st.borrow().phase, 3);
}

/// Behaviour: the manager never starts a riot without a location. Why: the original `AttemptDisasterStart()` returns 0.
#[test]
fn manager_start_without_location_fails() {
    assert!(!DisasterManagerRiot::new().attempt_disaster_start_impl());
}

/// Behaviour: the manager ignores standard messages. Why: the original `OnStandardMessage` returns 1.
#[test]
fn manager_standard_message_returns_true() {
    use ::av_lib::command::{CommandParameterSet, Message2CommandDispatcherMessage};
    let msg: MessageRef =
        Message2CommandDispatcherMessage::with_sets(1, CommandParameterSet::new(), CommandParameterSet::new());
    assert!(DisasterManagerRiot::new().on_standard_message(&msg));
}

/// Behaviour: no new riot starts while the number of running riots has reached the limit. Why: the original compares the active instance count (phase 1 only) with the riot instance limit and returns without creating anything.
#[test]
fn start_is_refused_at_the_instance_limit() {
    let saved = RIOT_MAX_INSTANCES.swap(1, Ordering::Relaxed);
    let m = DisasterManagerRiot::new();
    let running = DisasterInstanceRiot::new();
    running.st.borrow_mut().phase = 1;
    let as_inst: Rc<dyn DisasterInstance> = running;
    m.add_instance_to_list_concrete(Some(&as_inst));
    assert!(!m.attempt_disaster_start_at_impl(4, 4));
    assert_eq!(m.base.instances.borrow().len(), 1);
    RIOT_MAX_INSTANCES.store(saved, Ordering::Relaxed);
}

/// Behaviour: a limit of zero blocks every start. Why: the original refuses whenever the active count is not below the limit, and 0 is not below 0.
#[test]
fn zero_limit_blocks_every_start() {
    let saved = RIOT_MAX_INSTANCES.swap(0, Ordering::Relaxed);
    let m = DisasterManagerRiot::new();
    assert!(!m.attempt_disaster_start_at_impl(1, 1));
    assert!(m.base.instances.borrow().is_empty());
    RIOT_MAX_INSTANCES.store(saved, Ordering::Relaxed);
}

/// Behaviour: adding a null occupant to the riot set does nothing. Why: the original returns at once on a null occupant.
#[test]
fn adding_null_riot_occupant_is_ignored() {
    let m = DisasterManagerRiot::new();
    m.add_riot_network_occupant(None);
    assert!(m.riot_occupants.borrow().is_empty());
}

/// Behaviour: clearing an empty riot set is harmless. Why: the original walks the set and then empties it, which does nothing for an empty set.
#[test]
fn clearing_empty_riot_set_is_harmless() {
    let m = DisasterManagerRiot::new();
    m.clear_riot_network_occupants();
    assert!(m.riot_occupants.borrow().is_empty());
}

/// Behaviour: shutting down a manager that was never initialised succeeds. Why: the original only clears the riot set when initialised, then runs the base shutdown, which succeeds.
#[test]
fn manager_shutdown_without_init_succeeds() {
    assert!(DisasterManagerRiot::new().shutdown_impl());
}

/// Behaviour: removing a riot from the manager takes it off the list. Why: the original `RemoveInstanceFromList` forwards to the base manager, which erases the entry.
#[test]
fn removing_instance_empties_the_list() {
    let m = DisasterManagerRiot::new();
    let inst = DisasterInstanceRiot::new();
    let as_inst: Rc<dyn DisasterInstance> = inst;
    m.add_instance_to_list_concrete(Some(&as_inst));
    assert_eq!(m.base.instances.borrow().len(), 1);
    assert!(m.remove_instance_from_list_riot(Some(&as_inst)));
    assert!(m.base.instances.borrow().is_empty());
}

/// Behaviour: removing an instance that is not listed reports failure. Why: the original returns the base manager's result, which is 0 when nothing matched.
#[test]
fn removing_unknown_instance_fails() {
    let m = DisasterManagerRiot::new();
    let other: Rc<dyn DisasterInstance> = DisasterInstanceRiot::new();
    assert!(!m.remove_instance_from_list_riot(Some(&other)));
}

/// Behaviour: the saved riot starts with version 2 as a 16-bit value, then the phase. Why: the original Write stores the version, then the phase, as the first fields.
#[test]
fn write_starts_with_version_and_phase() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().phase = 1;
    let s = MemStream::default();
    assert!(i.write_impl(&s));
    let b = s.buf.borrow();
    assert_eq!(&b[0..2], &[2, 0]);
    assert_eq!(&b[2..6], &[1, 0, 0, 0]);
}

/// Behaviour: a riot with no leaders saves exactly 24 bytes ending in two zero words. Why: the original writes version (2), phase (4), the timer (1 + 8 + 1), the next-update word (4) and the leader count (4).
#[test]
fn write_without_leaders_is_24_bytes() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().next_update = 0x0102_0304;
    let s = MemStream::default();
    assert!(i.write_impl(&s));
    let b = s.buf.borrow();
    assert_eq!(b.len(), 24);
    assert_eq!(&b[16..20], &[4, 3, 2, 1]);
    assert_eq!(&b[20..24], &[0, 0, 0, 0]);
}

/// Behaviour: a new riot's timer is saved with units 4. Why: the original constructor creates its timer in unit mode 4 and the save writes the unit byte first.
#[test]
fn write_saves_timer_units() {
    let i = DisasterInstanceRiot::new();
    let s = MemStream::default();
    i.write_impl(&s);
    assert_eq!(s.buf.borrow()[6], 4);
}

/// Behaviour: phase, timer and next-update survive a save and load. Why: the original Read restores the same fields in the order Write stores them.
#[test]
fn save_load_round_trip() {
    let a = DisasterInstanceRiot::new();
    a.st.borrow_mut().phase = 3;
    a.st.borrow_mut().next_update = 98_765;
    {
        let mut t = a.timer.borrow_mut();
        t.stop();
        t.set_elapsed_time(777);
    }
    let s = MemStream::default();
    assert!(a.write_impl(&s));
    let b = DisasterInstanceRiot::new();
    assert!(b.read_impl(&s));
    assert_eq!(b.st.borrow().phase, 3);
    assert_eq!(b.st.borrow().next_update, 98_765);
    assert_eq!(b.timer.borrow().get_elapsed_time(), 777);
    assert!(!b.timer.borrow().is_timer_running());
    assert!(b.leaders.borrow().is_empty());
}

/// Behaviour: loading a stream of another version fails and leaves the instance alone. Why: the original Read returns 0 as soon as the version is not 2.
#[test]
fn read_rejects_other_versions() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().phase = 1;
    let s = MemStream::with_bytes(&[3, 0, 9, 0, 0, 0]);
    assert!(!i.read_impl(&s));
    assert_eq!(i.st.borrow().phase, 1);
}

/// Behaviour: loading a truncated stream reports failure. Why: the original Read returns the inverse of the stream's error flag, which is set by a short read.
#[test]
fn read_of_truncated_stream_fails() {
    let a = DisasterInstanceRiot::new();
    let s = MemStream::default();
    a.write_impl(&s);
    let cut = s.buf.borrow()[..12].to_vec();
    let b = DisasterInstanceRiot::new();
    assert!(!b.read_impl(&MemStream::with_bytes(&cut)));
}

/// Behaviour: a stream that ends right after the version fails to load. Why: the original keeps reading the phase and the rest, and the missing bytes set the error flag.
#[test]
fn read_of_version_only_fails() {
    let i = DisasterInstanceRiot::new();
    assert!(!i.read_impl(&MemStream::with_bytes(&[2, 0])));
}

/// Behaviour: the riot's randomness salt is fixed. Why: the original XORs a constant into the clock-based seed.
#[test]
fn random_seed_salt_is_fixed() {
    assert_eq!(RANDOM_SEED_XOR, 0x4c09_c187);
}

/// Behaviour: a leader count of u32::MAX in a corrupt save makes the read return false instead of allocating it. Why: the count comes from the file and must not size an allocation unchecked.
#[test]
fn corrupt_leader_count_is_refused_without_allocating() {
    let mut bytes = RIOT_STREAM_VERSION.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0u32.to_le_bytes()); // phase
    bytes.extend_from_slice(&[0]); // timer units
    bytes.extend_from_slice(&0u64.to_le_bytes()); // timer elapsed
    bytes.extend_from_slice(&[0]); // timer running
    bytes.extend_from_slice(&0u32.to_le_bytes()); // next update
    bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // leader count
    let i = DisasterInstanceRiot::new();
    assert!(!i.read_impl(&MemStream::with_bytes(&bytes)));
    assert!(i.leaders.borrow().is_empty());
}

/// Behaviour: the plain state is `Send + Sync` and starts at the constructor's values. Why: handles stay outside it, so it can move across threads.
#[test]
fn riot_state_is_send_sync_with_documented_defaults() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RiotState>();
    let i = DisasterInstanceRiot::new();
    let st = i.st.borrow();
    assert_eq!((st.phase, st.next_update, st.level_count, st.level_threshold), (0, 0, 0, 0));
    assert!(!st.initialized);
    assert_eq!(i.timer.borrow().get_units(), timer_units::MILLISECONDS);
    assert!(st.leaders_per_level.is_empty());
}

/// Behaviour: accessors can be chained in one statement without a borrow panic. Why: no guard outlives its expression.
#[test]
fn riot_state_accessors_round_trip_without_borrow_panics() {
    let i = DisasterInstanceRiot::new();
    i.st.borrow_mut().level_count = 6;
    i.st.borrow_mut().leaders_per_level = vec![0, 1, 0];
    assert_eq!(i.st.borrow().level_count, 6);
    assert_eq!(i.st.borrow().leaders_per_level, vec![0, 1, 0]);
    assert_eq!(i.get_phase(), 0);
}

/// Behaviour: the checked reader names the cause of each failure. Why: the legacy reader collapsed them all to `false`.
#[test]
fn read_state_checked_reports_the_cause() {
    let i = DisasterInstanceRiot::new();
    let wrong = MemStream::with_bytes(&[3, 0, 9, 0, 0, 0]);
    assert_eq!(i.read_state_checked(&wrong), Err(LoadError::UnsupportedVersion { expected: 2, got: 3 }));
    let empty = MemStream::default();
    assert_eq!(i.read_state_checked(&empty), Err(LoadError::StreamError));
    let a = DisasterInstanceRiot::new();
    let s = MemStream::default();
    a.write_impl(&s);
    let cut = s.buf.borrow()[..12].to_vec();
    assert!(i.read_state_checked(&MemStream::with_bytes(&cut)).is_err());
    assert_eq!(i.read_state_checked(&s), Ok(()));
}

/// Behaviour: a leader count above the cap is refused. Why: a corrupt save must not allocate a huge list.
#[test]
fn read_state_checked_refuses_an_oversized_leader_count() {
    let a = DisasterInstanceRiot::new();
    let s = MemStream::default();
    a.write_impl(&s);
    let mut bytes = s.buf.borrow().clone();
    bytes[20..24].copy_from_slice(&(MAX_SAVED_RIOT_LEADERS + 1).to_le_bytes());
    let b = DisasterInstanceRiot::new();
    assert_eq!(
        b.read_state_checked(&MemStream::with_bytes(&bytes)),
        Err(LoadError::CountExceedsLimit { count: MAX_SAVED_RIOT_LEADERS + 1, max: MAX_SAVED_RIOT_LEADERS })
    );
}
