//! Availability flips of an ordinance that is on, with the money booked and the messages posted in the original's
//! order (`OrdinanceSimulator::SetOrdinanceAvailable` and `SetOrdinanceOn`).
use super::*;
use av_testkit::World;
use av_testkit::api::FakeOrdinance;

const MSG_AVAILABLE: u32 = 0xa2d1_c5b9;
const MSG_ON: u32 = 0xc2c0_9554;

/// An ordinance with the simple ordinance's flag rule: it is on only while available.
struct Ord {
    available: Cell<bool>,
    on_flag: Cell<bool>,
}

impl Object for Ord {}
impl FakeOrdinance for Ord {
    fn init(&self) -> bool {
        true
    }
    fn get_id(&self) -> u32 {
        6
    }
    fn get_enactment_income(&self) -> i64 {
        -300
    }
    fn get_retracment_income(&self) -> i64 {
        -70
    }
    fn is_available(&self) -> bool {
        self.available.get()
    }
    fn is_on(&self) -> bool {
        self.available.get() && self.on_flag.get()
    }
    fn check_conditions(&self) -> bool {
        false
    }
    fn set_available(&self, available: bool) -> bool {
        self.available.set(available);
        true
    }
    fn set_on(&self, on: bool) -> bool {
        self.on_flag.set(on);
        true
    }
}

/// The simulator with one available ordinance that is on, its money and messages cleared.
fn enacted(w: &World) -> (Rc<OrdinanceSimulator>, Rc<Ord>) {
    let o = Rc::new(Ord { available: Cell::new(false), on_flag: Cell::new(false) });
    let s = OrdinanceSimulator::new();
    let d: Rc<dyn Ordinance> = o.clone();
    assert!(s.add_ordinance(Some(&d)));
    assert!(s.set_ordinance_available(6, true));
    assert!(s.set_ordinance_on(6, true));
    s.pending_income.set(0);
    w.clear_sent();
    (s, o)
}

/// (message id, ordinance id, flag) of every message posted since the last clear.
fn posted(w: &World) -> Vec<(u32, u64, u64)> {
    w.sent()
        .iter()
        .map(|m| {
            assert!(m.posted, "the original posts these messages, it does not send them");
            (m.id, m.data(2), m.data(3))
        })
        .collect()
}

/// Behaviour: an ordinance that is on and becomes unavailable is first repealed (its retraction money booked and an
/// "on = false" message posted), then marked unavailable with an "available = false" message.
/// Why: `SetOrdinanceAvailable(false)` calls `SetOrdinanceOn(id, false)` while the ordinance is on, which adds the
/// retraction income to the pending money and posts its message, before `SetAvailable(false)` and the availability
/// message.
#[test]
fn becoming_unavailable_while_on_books_the_retraction_first() {
    let w = World::builder().bus().build();
    let (s, o) = enacted(&w);
    assert!(s.set_ordinance_available(6, false));
    assert_eq!(s.pending_income.get(), -70);
    assert!(!o.on_flag.get());
    assert_eq!(posted(&w), [(MSG_ON, 6, 0), (MSG_AVAILABLE, 6, 0)]);
}

/// Behaviour: an ordinance still flagged on that becomes available again is announced as available, then re-enacted:
/// its enactment money is booked again and an "on = true" message follows.
/// Why: after the availability message `SetOrdinanceAvailable(true)` sees `IsOn`, clears the flag with `SetOn(false)`
/// and calls `SetOrdinanceOn(id, true)`, which books the enactment income and posts the on message.
#[test]
fn becoming_available_while_flagged_on_books_the_enactment_again() {
    let w = World::builder().bus().build();
    let (s, o) = enacted(&w);
    o.available.set(false);
    assert!(s.set_ordinance_available(6, true));
    assert_eq!(s.pending_income.get(), -300);
    assert!(s.is_ordinance_on(6));
    assert_eq!(posted(&w), [(MSG_AVAILABLE, 6, 1), (MSG_ON, 6, 1)]);
}

/// Behaviour: a full flip (unavailable, then available again) of an ordinance that is on books only the retraction
/// and leaves it off.
/// Why: the repeal inside `SetOrdinanceAvailable(false)` goes through `SetOrdinanceOn(id, false)`, which clears the on
/// flag with `SetOn(false)`, so the later `SetOrdinanceAvailable(true)` finds it off and does not re-enact it.
#[test]
fn a_full_flip_leaves_a_repealed_ordinance_off() {
    let w = World::builder().bus().build();
    let (s, _o) = enacted(&w);
    assert!(s.set_ordinance_available(6, false));
    assert!(s.set_ordinance_available(6, true));
    assert_eq!(s.pending_income.get(), -70);
    assert!(!s.is_ordinance_on(6));
    assert_eq!(posted(&w), [(MSG_ON, 6, 0), (MSG_AVAILABLE, 6, 0), (MSG_AVAILABLE, 6, 1)]);
}
