//! Prop occupants answer their base occupant's creation serial, so the maps the game keys by
//! occupant pointer can be walked in creation order (owner decision, B0619).

use av_iface::OccupantInterface;

use super::{
    AutomataControllerObject, BurntBuildingObject, PropOccupantObject, TerrainDecalObject, VisualEffectObject,
};

/// Behaviour: every kind of prop occupant answers the serial of its base occupant through the
/// occupant interface, and one built later answers a larger one. Why: the automata controller
/// manager walks its occupant tables in an order that follows heap addresses in the game, which the
/// port replaces with creation order; a prop that answered 0 would not take its place in it.
#[test]
fn prop_occupants_answer_their_creation_serial() {
    let prop = PropOccupantObject::new();
    let decal = TerrainDecalObject::new();
    let burnt = BurntBuildingObject::new();
    let effect = VisualEffectObject::new();
    let controller = AutomataControllerObject::new();
    let serials = [
        (OccupantInterface::creation_serial(&*prop), prop.prop.occ.creation_serial()),
        (OccupantInterface::creation_serial(&*decal), decal.decal.prop.occ.creation_serial()),
        (OccupantInterface::creation_serial(&*burnt), burnt.burnt.prop.occ.creation_serial()),
        (OccupantInterface::creation_serial(&*effect), effect.effect.prop.occ.creation_serial()),
        (OccupantInterface::creation_serial(&*controller), controller.controller.prop.occ.creation_serial()),
    ];
    let mut last = 0;
    for (i, (answered, base)) in serials.into_iter().enumerate() {
        assert_eq!(answered, base, "prop kind {i}");
        assert!(answered > last, "prop kind {i}: {answered} after {last}");
        last = answered;
    }
}
