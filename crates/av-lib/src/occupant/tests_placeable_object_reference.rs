//! The occupant holds a reference on its placeable object. Creating the object adds a reference before storing it, and replacing it adds a reference to the new object and releases the old one.
//! A balanced add/release from elsewhere, such as a visual effect that picks up the occupant's model when a bulldozer or meteor makes the demolition effect, leaves the object and its models alone.
//! Without the occupant's reference, that release would free the object, which drops every model. The renderer would keep drawing them, and the removal and destroy paths would find nothing to remove, so a demolished building would stay on screen.
use super::*;
use crate::foundation_occupant::FoundationOccupant;
use av_iface::ModelInstanceInterface;

#[test]
fn a_balanced_addref_release_keeps_the_occupants_models() {
    let occ = FoundationOccupant::new();
    let po = occ.get_or_create_placeable_object().expect("GetOrCreatePlaceableObject");
    let m: Rc<dyn ModelInstanceInterface> = crate::foundation_model::FoundationModelCom::new();
    po.add_model(Some(&m));
    assert_eq!(po.get_model_count(), 1);
    // SetModelFromOccupant: GetPlaceableObject, AddRef, GetModels, Release.
    // (PlaceableObject3D is a counted class: its last Release runs FinalRelease.)
    framework::refcount::add_ref(&*po);
    framework::refcount::release(&*po);
    assert_eq!(po.get_model_count(), 1, "the effect's Release must not reach FinalRelease");
    // The same through a second GetOrCreatePlaceableObject (the stored object, no new one).
    let again = occ.get_or_create_placeable_object().expect("stored");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&po), Rc::as_ptr(&again)));
    framework::refcount::add_ref(&*again);
    framework::refcount::release(&*again);
    assert_eq!(po.get_model_count(), 1);
}
