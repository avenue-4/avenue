//! Behaviours of the network occupant's cell flags and costs (NetworkOccupant), through the
//! test facade only (docs/CONTRACT-TESTS.md, tests/BEHAVIOURS.md section 2).

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};

/// Class ID of a network occupant, used when it is created through the component factory.
const CLSID_NETWORK_OCCUPANT: u32 = 0xc9c0_5c6e;

fn occupant(w: &World) -> Rc<dyn NetworkOccupantInterface> {
    w.create::<dyn NetworkOccupantInterface>(CLSID_NETWORK_OCCUPANT).expect("cISC4NetworkOccupant")
}

/// Class ID of a tunnel occupant, which is also the interface ID it answers to.
const CLSID_TUNNEL_OCCUPANT: u32 = 0x8a4b_d52b;

/// The data address of an interface pointer, to tell whether two faces are one object.
fn addr<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

/// Behaviour: a tunnel piece answers its class IID `0x8a4b_d52b` with itself. The other end stored by `SetOtherEndOccupant` is what `GetOtherEndOccupant` returns, and none at first. A plain network piece does not answer `0x8a4b_d52b`.
/// Why: the network tool's resolve queues the other end of a destroyed tunnel through this interface, the traffic simulator links the two ends, and vehicles test it to drive through a tunnel.
#[test]
fn a_tunnel_answers_its_class_face_with_its_other_end() {
    let qi = original!("cSC4NetworkTunnelOccupant::InterfaceLookup", "0x8a4bd52b answers this");
    let other_end = original!("cSC4NetworkTunnelOccupant::GetOtherEndOccupant", "+0x230, set by SetOtherEndOccupant");
    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    let tunnel = w.create::<dyn NetworkOccupantInterface>(CLSID_TUNNEL_OCCUPANT).expect("cISC4NetworkOccupant");
    let face = w.role::<dyn NetworkTunnelOccupantInterface, _>(&tunnel).unwrap_or_else(|| panic!("{qi}"));
    assert_eq!(addr(&face), addr(&tunnel), "{qi}");
    assert!(face.get_other_end_occupant().is_none(), "{other_end}");
    let far = w.create::<dyn NetworkOccupantInterface>(CLSID_TUNNEL_OCCUPANT).expect("cISC4NetworkOccupant");
    face.set_other_end_occupant(Some(&far));
    assert_eq!(face.get_other_end_occupant().as_ref().map(addr), Some(addr(&far)), "{other_end}");
    let plain = occupant(&w);
    assert!(w.role::<dyn NetworkTunnelOccupantInterface, _>(&plain).is_none(), "{qi}");
}

/// Behaviour: an occupant is of network type `t` exactly when its network flag has bit `1 << t` set (Road 0 .. `GroundHighway` 12). A cell with both road and rail bits is of both types.
/// Why: the tools, the traffic map and the lot manager ask `IsOfType` for the network kind of a cell, and the flags are the only record of it.
#[test]
fn is_of_type_is_the_type_bit() {
    let of_type = original!("cSC4NetworkOccupant::IsOfType", "HasNetworkFlag(kFlagForNetworkType[t])");
    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    for t in 0..13u32 {
        let o = occupant(&w);
        assert!(!o.is_of_type(NetworkManager_eNetworkType(t)), "{of_type}: fresh occupant, type {t}");
        o.set_network_flag(1 << t);
        for u in 0..13u32 {
            assert_eq!(o.is_of_type(NetworkManager_eNetworkType(u)), u == t, "{of_type}: flag of {t}, type {u}");
        }
    }
    let o = occupant(&w);
    o.set_network_flag(0b11);
    assert!(o.is_of_type(NetworkManager_eNetworkType(0)) && o.is_of_type(NetworkManager_eNetworkType(1)), "{of_type}");
}

/// Behaviour: `HasNetworkFlag` requires every bit in the mask, `HasAnyNetworkFlag` requires one of them. `ClearNetworkFlag` removes only its bits, and `GetNetworkFlag` returns the whole word.
/// Why: a cell with a road and a rail answers `HasNetworkFlag(road | rail)` only when it has both, which is how the tools tell a multi-type intersection from a plain piece.
#[test]
fn has_network_flag_wants_every_bit() {
    let all = original!("cSC4NetworkOccupant::HasNetworkFlag", "all the bits of the mask");
    let any = original!("cSC4NetworkOccupant::HasAnyNetworkFlag", "any bit of the mask");
    let clear = original!("cSC4NetworkOccupant::ClearNetworkFlag", "and-not of the mask");
    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    let o = occupant(&w);
    o.set_network_flag(0x1 | 0x40);
    assert!(o.has_network_flag(0x1) && o.has_network_flag(0x41), "{all}");
    assert!(!o.has_network_flag(0x3), "{all}");
    assert!(o.has_any_network_flag(0x3), "{any}");
    assert!(!o.has_any_network_flag(0x6), "{any}");
    o.clear_network_flag(0x1);
    assert_eq!(o.get_network_flag() & 0x41, 0x40, "{clear}");
}

/// Usable and immovable are network flags: `SetUsable`/`IsUsable` use flag `0x1000_0000`, and `SetImmovable`/`IsImmovable` use flag 0x400000. Each setter sets and clears only its own bit.
/// Why: `CheckForReservedTiles` refuses an immovable network of another kind, and the traffic map only routes over usable pieces (`MarkOccupantsUsable` after a placement).
#[test]
fn usable_and_immovable_are_network_flags() {
    let usable = original!("cSC4NetworkOccupant::SetUsable", "Set/ClearNetworkFlag(0x1000_0000)");
    let immovable = original!("cSC4NetworkOccupant::SetImmovable", "Set/ClearNetworkFlag(0x400000)");
    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    let o = occupant(&w);
    let before = o.get_network_flag();
    o.set_usable(true);
    assert!(o.is_usable() && o.has_network_flag(0x1000_0000), "{usable}");
    assert_eq!(o.get_network_flag(), before | 0x1000_0000, "{usable}");
    o.set_immovable(true);
    assert!(o.is_immovable() && o.has_network_flag(0x40_0000), "{immovable}");
    o.set_usable(false);
    assert!(!o.is_usable() && o.is_immovable(), "{usable}");
    o.set_immovable(false);
    assert!(!o.is_immovable(), "{immovable}");
    assert_eq!(o.get_network_flag(), before, "{immovable}");
}

/// Behaviour: the cost of demolition is the 64-bit signed value stored by `SetCostOfDemolition`, which is 0 for a new occupant. Creation stores the network type's demolition cost.
/// Why: `DemolishRegion` sums these into the bulldozer's cost, at 5 per road or avenue piece. The `Avenue.straight_x` case, 66 pieces, costs 330.
#[test]
fn the_cost_of_demolition_is_stored() {
    let set = original!("cSC4NetworkOccupant::SetCostOfDemolition", "stores the long long");
    let get = original!("cSC4NetworkOccupant::GetCostOfDemolition", "the stored value");
    let w = World::builder().classes(av_networks::CLASSES).bus().build();
    let o = occupant(&w);
    assert_eq!(o.get_cost_of_demolition(), 0, "{get}");
    o.set_cost_of_demolition(5);
    assert_eq!(o.get_cost_of_demolition(), 5, "{set}");
    o.set_cost_of_demolition(-(1i64 << 40));
    assert_eq!(o.get_cost_of_demolition(), -(1i64 << 40), "{set}");
}
