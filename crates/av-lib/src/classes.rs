//! `CLASSES`: the CLSIDs of this crate's classes paired with their `gzcom_create` constructors, i.e. the entries the director registers at startup.
//! The same list is registered by the application's COM tables (the four lot occupants here, the rest in `classes_lib.rs`).
//! Used by the test facade (`World::builder().classes(av_lib::CLASSES)`, docs/CONTRACT-TESTS.md); the game itself does not read it.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

use crate::occupant_filter as filters;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // ConstructionOccupant
    ComClass::new(0xa97f909e, || -> Rc<dyn Object> { crate::construction_occupant::ConstructionOccupant::new() }),
    // FoundationOccupant
    ComClass::new(0x49c05c8f, || -> Rc<dyn Object> { crate::foundation_occupant::FoundationOccupant::new() }),
    // LotBaseTextureOccupant
    ComClass::new(0xc97f987c, || -> Rc<dyn Object> { crate::lot_base_texture_occupant::LotBaseTextureOccupant::new() }),
    // LotRetainingWallOccupant
    ComClass::new(0x49c05c9f, || -> Rc<dyn Object> {
        crate::lot_retaining_wall_occupant::LotRetainingWallOccupant::new()
    }),
    // COM factory for the demand class.
    ComClass::new(0x8990c12d, || -> Rc<dyn Object> { crate::demand::Demand::gzcom_create() }),
    // COM factory for the occupant class.
    ComClass::new(0xa9bc9ab6, || -> Rc<dyn Object> { crate::occupant::OccupantObject::new() }),
    // COM factory for the prop occupant class.
    ComClass::new(0x2977aa47, || -> Rc<dyn Object> { crate::prop_occupant::PropOccupantObject::new() }),
    // COM factory for the terrain decal prop occupant class.
    ComClass::new(0x2977aa48, || -> Rc<dyn Object> { crate::prop_occupant::TerrainDecalObject::new() }),
    // COM factory for the visual effect prop occupant class.
    ComClass::new(0x2977aa49, || -> Rc<dyn Object> { crate::prop_occupant::VisualEffectObject::new() }),
    // COM factory for the automata controller prop occupant class.
    ComClass::new(0x2a4017a0, || -> Rc<dyn Object> { crate::prop_occupant::AutomataControllerObject::new() }),
    // COM factory for the burnt building prop occupant class.
    ComClass::new(0xc9efb016, || -> Rc<dyn Object> { crate::prop_occupant::BurntBuildingObject::new() }),
    // TextDecalOccupant
    ComClass::new(0x8b79c707, || -> Rc<dyn Object> { crate::text_decal_occupant::TextDecalOccupantObject::new() }),
    // SignpostOccupant
    ComClass::new(0xab72fbb3, || -> Rc<dyn Object> { crate::signpost_occupant::SignpostOccupantObject::new() }),
    // COM factory for the occupant filters.
    ComClass::new(0xa9c74dc9, || -> Rc<dyn Object> { filters::OccupantFilter::gzcom_create() }),
    ComClass::new(0xc9c75eae, || -> Rc<dyn Object> { filters::DefaultOccupantFilter::gzcom_create() }),
    ComClass::new(0xe9c75ed1, || -> Rc<dyn Object> { filters::OccupantTypeFilter::gzcom_create() }),
    ComClass::new(0xe9c75ee8, || -> Rc<dyn Object> { filters::OccupantTypesFilter::gzcom_create() }),
    ComClass::new(0xaa25cb90, || -> Rc<dyn Object> { filters::OccupantTypesFilterHashed::gzcom_create() }),
    ComClass::new(0x8a7a1c2c, || -> Rc<dyn Object> { filters::RealisticOccupantFilter::gzcom_create() }),
    ComClass::new(0xeac3a3d2, || -> Rc<dyn Object> { filters::NetworkOccupantFilter::gzcom_create() }),
    ComClass::new(0xaac3c01d, || -> Rc<dyn Object> { filters::ViewLevelOccupantFilter::gzcom_create() }),
    ComClass::new(0x0bceb6c2, || -> Rc<dyn Object> { filters::StringSpecificationOccupantFilter::gzcom_create() }),
    // COM factory for the pylon occupant class.
    ComClass::new(0x49b6d69b, || -> Rc<dyn Object> { crate::pylon_occupant_com::PylonOccupantObject::new() }),
];
