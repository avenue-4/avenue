//! Behaviour tests of the advisor base classes (Advisor, AdvisorBase) through the test
//! facade only (docs/CONTRACT-TESTS.md): the real AdvisorBase created by CLSID, the real bus,
//! a `RamSegment` for the save. Inventory: tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{RamSegment, original};

use crate::behaviour_support::*;

fn world() -> World {
    World::builder().classes(av_advisors::CLASSES).bus().advisor_system(FakeAdvisorSystem::rc()).build()
}

fn base(w: &World) -> Rc<dyn AdvisorInterface> {
    w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_BASE).expect("cSC4AdvisorBase by CLSID")
}

/// Behaviour: the re-check triggers message makes an advisor post its self-update message with data1 2 and data2 0 (the kind that re-tests the advices flagged 4096).
/// The self-update is delivered later, outside the sender's stack; data1 2 selects the re-trigger pass of the self-update case.
#[test]
fn the_refresh_message_posts_a_kind_2_self_update() {
    let w = world();
    let fact = original!("cSC4AdvisorBase::DoMessage", "0xc2c09554 is post_self_update(2, 0)");
    let a = base(&w);
    deliver(&a, MSG_ADVISOR_BASE_REFRESH_TRIGGERS, Msg::new());
    let s: Vec<_> = w.sent().into_iter().filter(|s| s.id == MSG_ADVISOR_SELF_UPDATE).collect();
    assert_eq!(s.len(), 1, "{fact}");
    assert!(s[0].posted, "{fact}: posted");
    assert_eq!((s[0].data(1), s[0].data(2)), (2, 0), "{fact}");
}

/// Behaviour: an advisor saves version 3, an integer field, its name and personal name (`Str`), the month count, the day, its ID, the round-robin cursor, its advices and its event queue; Read restores the names and refuses any other version.
/// Why: the advisor window shows the saved names; the month and day counters decide which advices may fire again after a load.
#[test]
fn an_advisor_saves_its_names() {
    let w = world();
    let write = original!("cSC4Advisor::Write", "version 3, +0x28, the two names, four counters, advices, events");
    let read = original!("cSC4Advisor::Read", "version 3 only; the names restored");
    let a = base(&w);
    a.set_name(&EngineString::from_str("Finance"));
    a.set_personal_name(&EngineString::from_str("Ms. Moneybags"));
    let seg = RamSegment::new();
    let ser = |x: &Rc<dyn AdvisorInterface>| w.role::<dyn Serializable, _>(x).unwrap();
    assert!(seg.write(&*ser(&a), 1, 1, 1), "{write}");
    let b = seg.record(1, 1, 1).unwrap();
    assert_eq!(u16::from_le_bytes([b[0], b[1]]), 3, "{write}: version");
    // Each string is its byte count as a 32-bit little-endian word, then its bytes: "Finance" (7), then the
    // personal name.
    assert_eq!(b[6..10], 7u32.to_le_bytes(), "{write}: the name's length");
    assert_eq!(&b[10..17], b"Finance", "{write}");
    assert_eq!(b[17..21], 13u32.to_le_bytes(), "{write}: the personal name's length");
    // After the names: four sint32, the advice count 0 and the event count 0.
    assert_eq!(b.len(), 21 + 13 + 4 * 4 + 4 + 4, "{write}");

    let c = base(&w);
    assert!(seg.read(&*ser(&c), 1, 1, 1), "{read}");
    assert_eq!(
        (c.get_name().as_str().to_string(), c.get_personal_name().as_str().to_string()),
        ("Finance".into(), "Ms. Moneybags".into()),
        "{read}"
    );
    let mut bad = b.clone();
    bad[0] = 4;
    seg.set_record(1, 1, 2, bad);
    assert!(!seg.read(&*ser(&base(&w)), 1, 1, 2), "{read}: version 4 is refused");
}
