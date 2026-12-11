use super::*;
use std::rc::Rc;

use framework::Object;

struct Occ;
impl Object for Occ {
    framework::interfaces! { Occ { dyn Object } }
}

#[test]
fn catalog_entry_round_trip() {
    let o: Rc<Occ> = Rc::new(Occ);
    let u: Rc<dyn Object> = o.clone();
    let m = make::<FireSeverity>(&FireSeverity { fire: Some(u.clone()), severity: 3 });
    assert_eq!(m.get_type(), 0x49d15b72);
    let d = receive::<FireSeverity>(&*m).unwrap();
    assert_eq!(d.severity, 3);
    assert!(Rc::ptr_eq(&d.fire.unwrap(), &u));
    assert!(receive::<ZoneChange>(&*m).is_none());
}

/// The catalog's own invariants (docs/ARCHITECTURE-TARGET.md section 3: one ID per name, one
/// name per ID), and the generator's rule on the example of section 3: 0x26d31ec1 has 22 names
/// in the port and takes its sender's, avenue's `MSG_CITY_POST_INIT`.
#[test]
fn catalog_has_one_name_per_id() {
    assert!(CATALOG.len() > 400);
    assert!(CATALOG.windows(2).all(|w| w[0].0 < w[1].0), "ascending, no repeated ID");
    let mut names: Vec<&str> = CATALOG.iter().map(|c| c.1).collect();
    names.sort_unstable();
    assert!(names.windows(2).all(|w| w[0] != w[1]), "no repeated name");
    assert_eq!(<CityPostInit as MessageId>::ID, 0x26d3_1ec1);
    assert_eq!(<OccupantInserted as MessageId>::ID, 0x99ef_1142);
    // the earlier catalog's names stay as aliases while their users migrate
    assert_eq!(<AdvisorSystemA as MessageId>::ID, <CityPostInit as MessageId>::ID);
    assert!(CATALOG.contains(&(0x26d3_1ec1, "CityPostInit")));
}

/// `0x99ef1140` and `0x99ef1141` are an occupant's own Init and Shutdown messages, not the occupant manager's insert and remove messages (`0x99ef1142` and `0x99ef1143`), and the message catalog names them that way.
/// Init is posted to slot 15 for an occupant that was not loaded by Read. Shutdown sends `0x99ef1141`. `InsertOccupant` sends `0x99ef1142`.
/// The generated names collided (`OccupantInserted99ef1140`). A subscriber to the insert message that picked up the Init one would hear every occupant twice and the loaded ones never.
#[test]
fn occupant_init_and_shutdown_are_not_insert_and_remove() {
    assert_eq!(<OccupantInit as MessageId>::ID, 0x99ef_1140);
    assert_eq!(<OccupantShutdown as MessageId>::ID, 0x99ef_1141);
    assert_eq!(<OccupantInserted as MessageId>::ID, 0x99ef_1142);
    assert_eq!(<OccupantRemoved as MessageId>::ID, 0x99ef_1143);
    assert!(CATALOG.contains(&(0x99ef_1140, "OccupantInit")));
    assert!(CATALOG.contains(&(0x99ef_1141, "OccupantShutdown")));
}

/// The reviewed conflicts carry the game's meaning (see CONFLICTS.md).
/// `0xea418d8f` is the utilities' status message, posted with data1 8 by the pollution simulator's end-of-cycle step, the power and plumbing simulators' idle step, and the neighbour-deal simulation (which also reports a deal status). It is not the neighbour deals' alone.
/// `0x06cdb65b` is the view-filter-change message sent when the 3D view's current view filter is set. Pylons, signposts and text decals all follow it.
/// `0xea917750` is the advisor cheat's `-guids` switch, not a suppression.
/// The value `0x1234` used by a particle-effect test is not a game message.
/// The generated names took one sender's or one receiver's view of each constant (`NeighborDealStatus`, `PylonVisibility`, `AdviceSuppress`), and `0x1234` came from a test module.
#[test]
fn reviewed_conflicts_have_the_originals_names_and_no_test_value() {
    for (id, name) in [
        (0xea41_8d8f, "UtilityStatus"),
        (0x06cd_b65b, "ViewFilterChanged"),
        (0xea91_7750, "AdvisorGuids"),
        (0xaa65_0861, "RadioOnDemand"),
        (0x231b_bf91, "PreferencesChanged"),
        (0x68f5_4ce0, "FireProtectionEndOfCycle"),
        (0xa8da_f510, "PoliceEndOfCycle"),
        (0xca56_dd76, "ToolTipTimer"),
        (0x533c_ca1e, "WinToolTipTimer"),
    ] {
        assert!(CATALOG.contains(&(id, name)), "{id:#010x} {name}");
    }
    assert!(CATALOG.iter().all(|&(id, _)| id != 0x1234), "a test value in the production catalog");
}
