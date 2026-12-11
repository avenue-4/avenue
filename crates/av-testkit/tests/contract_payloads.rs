//! Contract tests of the catalog's payloads (crates/av-api/src/msg/catalog.rs, from
//! tools/sc4msgcat.payloads.json): a typed message puts each field in the StandardMessage slot
//! the original's sender writes, so the unmigrated raw readers (`get_data(N)`, the `Object`
//! wrappers) and the raw senders keep meeting the typed side through the bus.

use std::rc::Rc;

use av_testkit::api::msg::{AnimationTick, CityPostInit, CityPreInit, CrimeEvent, OccupantInserted, OccupantRemoved};
use av_testkit::api::*;
use av_testkit::{FakeCity, Msg, World, original};

/// An occupant that only has an identity: interface answers OccupantInterface and Object,
/// so it travels in the typed `Object` slot. The test's own double.
struct Occ;

impl Occ {
    fn rc() -> Rc<Occ> {
        Rc::new(Occ)
    }
}

impl Object for Occ {
    framework::interfaces! { Occ { dyn OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Occ {}

/// `AnimationTick` carries the elapsed time in microseconds in slot 2 and the bits of the float milliseconds in slot 3. A typed post puts them there, and a raw sender's slots read back as those fields.
/// The clamped delta goes in slot 2 and the float delta times 0.001 goes in slot 3, moved bit for bit so the float is not converted. Every animated class reads `GetData2` as its tick length, so a payload that moved it would freeze them all. Read as an integer, the float bits froze the traffic lights.
#[test]
fn animation_tick_carries_the_elapsed_ms_in_slot_2() {
    let ms = original!("cSC4AnimationTickManager::DoAnimationTick", "SetData2 (+0x80) of the elapsed milliseconds");
    let s = original!(
        "cSC4AnimationTickManager::DoAnimationTick",
        "SetData3 (+0xa8) of the bits of the float data2 * 0.001f (movd)"
    );

    let w = World::builder().bus().build();
    let posted = AnimationTick { manager_ptr: 0x1234, elapsed_ms: 1500, elapsed_s: 1.5f32.to_bits(), manager: None };
    assert!(w.ms2().post(&posted, false));
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, 0x86ad_10ee);
    assert_eq!(sent[0].data(2), 1500, "{ms}");
    assert_eq!(sent[0].data(3), u64::from(1.5f32.to_bits()), "{s}");
    assert_eq!(sent[0].data(1), 0x1234, "SetVoid1(this) of Init");

    // a raw sender (the port's tick manager today) read as the typed payload
    w.send(0x86ad_10ee, Msg::new().data(1, 0x1234).data(2, 33_000).data(3, u64::from(33.0f32.to_bits())));
    let back = w.sent()[1].take::<AnimationTick>().expect("the type is 0x86ad10ee");
    assert_eq!((back.elapsed_ms, f32::from_bits(back.elapsed_s)), (33_000, 33.0), "{ms}");
}

/// The city messages carry the city in the `Object` slot and the new-city flag in slot 2. `CityPreInit` and `CityPostInit` for a new city have data 2 = 1, and the city can be read from the typed message.
/// The city is set after the void slot, and the flag is 1 for a new city and 0 for a loaded one. `CityPostInit` receivers take the city from the message, so a message typed with another interface would give them none.
#[test]
fn city_messages_carry_the_city_and_the_new_city_flag() {
    let city = original!("cSC4App::PostCityMessage", "SetIGZUnknown (+0x108) of the city");
    let flag = original!("cSC4App::PostCityMessage", "SetData2 (+0x80) of the new-city argument");

    let w = World::builder().bus().build();
    let c: Rc<dyn CityInterface> = FakeCity::new().rc();
    w.ms2().send(&CityPreInit { city: Some(c.clone()), new_city: 1, ..Default::default() });
    w.ms2().post(&CityPostInit { city: Some(c.clone()), new_city: 1, ..Default::default() }, false);
    let sent = w.sent();
    assert_eq!(sent.iter().map(|s| s.id).collect::<Vec<_>>(), vec![0x26d3_1ec0, 0x26d3_1ec1]);
    for s in &sent {
        assert_eq!(s.data(2), 1, "{flag}");
        assert!(Rc::ptr_eq(&s.unknown::<dyn CityInterface>().expect("the city"), &c), "{city}");
    }
    let back = sent[1].take::<CityPostInit>().unwrap();
    assert!(back.city.is_some_and(|b| Rc::ptr_eq(&b, &c)), "{city}");
    assert_eq!(back.new_city, 1, "{flag}");
}

/// The occupant manager's messages carry the occupant in the `Object` slot, its type in slot 3 and the caller's data in slot 4. Inserted and removed messages have the same layout.
/// Slot 2 holds whether flag 4 is set on the occupant. About thirty simulators filter `OccupantInserted` and `OccupantRemoved` by `GetData3` (the occupant type) before they touch the occupant, so these slots are their contract.
#[test]
fn occupant_messages_carry_the_occupant_its_type_and_the_data() {
    let unknown = original!("cSC4Occupant::PostOccupantMessage", "SetIGZUnknown (+0x108) of the occupant");
    let data = original!("cSC4Occupant::PostOccupantMessage", "SetData4 (+0xd0) of the caller's data");

    let w = World::builder().bus().build();
    let occ = Occ::rc();
    let o: Rc<dyn OccupantInterface> = occ.clone();
    let payload = |d| OccupantInserted {
        occupant_ptr: Rc::as_ptr(&occ).cast::<u8>() as u64,
        occupant: Some(o.clone()),
        flag4: false,
        occupant_type: 0x278128a0,
        data: d,
    };
    w.ms2().post(&payload(7), false);
    let p = payload(9);
    let removed = OccupantRemoved {
        occupant_ptr: p.occupant_ptr,
        occupant: p.occupant,
        flag4: p.flag4,
        occupant_type: p.occupant_type,
        data: p.data,
    };
    w.ms2().post(&removed, false);
    let sent = w.sent();
    assert_eq!((sent[0].id, sent[1].id), (0x99ef_1142, 0x99ef_1143));
    assert_eq!((sent[0].data(3), sent[0].data(4)), (0x278128a0, 7), "{data}");
    assert_eq!(sent[1].data(4), 9, "{data}");
    for s in &sent {
        assert!(Rc::ptr_eq(&s.unknown::<dyn OccupantInterface>().expect("the occupant"), &o), "{unknown}");
    }
    let back = sent[0].take::<OccupantInserted>().unwrap();
    assert_eq!((back.occupant_type, back.data), (0x278128a0, 7), "{data}");
}

/// `CrimeEvent` carries its text in the message's string slot, next to the date in slot 1 and the lot in the `Object` slot. A message without text has no string.
/// The string slot has no other model; the crime map's readers take the event's text from it.
#[test]
fn crime_event_carries_its_text_in_the_string_slot() {
    let text = original!("cSC4CrimeSimulator::AddCrimeEvent", "SetString (+0xf0) of the event's text");
    let date = original!("cSC4CrimeSimulator::AddCrimeEvent", "SetData1 (+0x58) of the event's date");

    let w = World::builder().bus().build();
    w.ms2().post(&CrimeEvent { date: 730_120, lot: None, text: Some("Mugging".into()) }, false);
    w.ms2().post(&CrimeEvent { date: 1, lot: None, text: None }, false);
    let sent = w.sent();
    assert_eq!(sent[0].string().as_deref(), Some("Mugging"), "{text}");
    assert_eq!(sent[0].data(1), 730_120, "{date}");
    assert_eq!(sent[1].string(), None, "{text}");
    let back = sent[0].take::<CrimeEvent>().unwrap();
    assert_eq!((back.date, back.text.as_deref()), (730_120, Some("Mugging")), "{text}");
}
