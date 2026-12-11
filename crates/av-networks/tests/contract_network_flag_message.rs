//! Contract tests of the network occupant's 0x89d3e9f3 message (SetNetworkFlag/ClearNetworkFlag),
//! through the test facade only (docs/CONTRACT-TESTS.md). Bug B0303.

use std::rc::Rc;

use av_testkit::World;
use av_testkit::api::*;
use av_testkit::original;

/// NetworkOccupant's CLSID (COMDirector table, `COM_CreateNetworkOccupant`).
const CLSID_NETWORK_OCCUPANT: u32 = 0xc9c0_5c6e;
/// The network flag whose change posts 0x89d3e9f3.
const FLAG_10000000: u32 = 0x1000_0000;

/// The data address of an interface pointer, to tell whether two faces are one object.
fn addr<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

/// Setting network flag `0x1000_0000` on an occupant whose occupant flags have bit 0 set posts one `0x89d3e9f3` message. Its `Object` slot is the occupant itself, as its network-occupant interface, and data 1 is 1. Clearing the flag posts the same message with data 1 = 0. Setting a flag that is already set, or clearing one that is already clear, posts nothing.
/// Why: the receivers read the slot as a network occupant. The water surface updates the bodies of water from it, the network lot manager queries it through the network-occupant interface, and the traffic network map calls `AsOccupant` on it directly. If the slot is empty, all of them return immediately, so the water never followed a dam or a bridge.
#[test]
fn network_flag_10000000_posts_the_occupant_as_its_network_face() {
    let set = original!(
        "cSC4NetworkOccupant::SetNetworkFlag",
        "SetIGZUnknown(this): the message carries the occupant as cISC4NetworkOccupant"
    );
    let on = original!("cSC4NetworkOccupant::SetNetworkFlag", "setting the flag: SetData1(1)");
    let off = original!("cSC4NetworkOccupant::ClearNetworkFlag", "clearing the flag: SetData1(0)");
    let once =
        original!("cSC4NetworkOccupant::SetNetworkFlag", "the flag already set (byte +0x18b bit 0x10) posts nothing");

    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    let net = w.create::<dyn NetworkOccupantInterface>(CLSID_NETWORK_OCCUPANT).expect("cISC4NetworkOccupant");
    let occ = w.role::<dyn OccupantInterface, _>(&net).expect("cISC4Occupant");
    occ.set_flag(1);

    net.set_network_flag(FLAG_10000000);
    let sent = w.sent();
    assert_eq!(sent.len(), 1, "{set}");
    assert!(sent[0].posted && sent[0].id == 0x89d3_e9f3, "{set}");
    let got = sent[0].unknown::<dyn NetworkOccupantInterface>().unwrap_or_else(|| panic!("{set}"));
    assert_eq!(addr(&got), addr(&net), "{set}");
    let m = sent[0].take::<msg::NetworkOccupantChanged>().expect("the type is 0x89d3e9f3");
    assert_eq!(m.occupant.as_ref().map(addr), Some(addr(&net)), "{set}");
    assert!(m.flag_set, "{on}");
    assert_eq!(sent[0].data(1), 1, "{on}");

    w.clear_sent();
    net.set_network_flag(FLAG_10000000);
    assert!(w.sent().is_empty(), "{once}");

    net.clear_network_flag(FLAG_10000000);
    let sent = w.sent();
    assert_eq!(sent.len(), 1, "{off}");
    let m = sent[0].take::<msg::NetworkOccupantChanged>().expect("the type is 0x89d3e9f3");
    assert_eq!(m.occupant.as_ref().map(addr), Some(addr(&net)), "{set}");
    assert!(!m.flag_set, "{off}");
    assert_eq!(sent[0].data(1), 0, "{off}");

    w.clear_sent();
    net.clear_network_flag(FLAG_10000000);
    assert!(w.sent().is_empty(), "{once}");
}
