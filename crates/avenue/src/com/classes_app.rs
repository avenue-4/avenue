//! COMDirector factories for the classes of this group (sheet J1-F-app). Same format as
//! `classes.rs`: `CLSID => com_factory!(<port's ctor>)`.

use framework::class_registry::ClassObjectFactory;

use ::av_lib::sim_grid::SimGrid;

use crate::com_factory;

/// The factory of a ported class of this group, `None` for the others.
pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Factory for the model maker component, whose `new` constructor builds a 0x180-byte object.
        0xa9c741b3 => com_factory!(crate::model_maker::ModelMaker::new_rc()),
        // Factory for the terrain component.
        0xe98f9525 => com_factory!(::av_terrain::terrain::Terrain::new_rc()),
        // Factory for the 3D terrain view component.
        0xc9b84e10 => com_factory!(::av_terrain::terrain_view3_d::TerrainView3DCom::new()),
        // Factory for the city detail manager component.
        0xead4ba36 => com_factory!(crate::city_detail_manager::CityDetailManager::new()),
        // Factory for the landfill occupant component.
        0x8a22bebe => com_factory!(::av_sim::landfill_occupant::LandfillOccupant::new_com()),
        // Builds a sim grid over element type `T`.
        // Two early fields are zeroed, the CLSID of `T` is stored in a later field,
        // another field is zeroed, and the row vector is zeroed.
        // The bool variant builds an unsigned-byte grid identical to the u8 variant, with CLSID 0x49b9e602
        // stored in one of the zeroed fields.
        0x49b9e601 => com_factory!(SimGrid::<u8>::new()),
        0x49b9e602 => com_factory!(SimGrid::<u8>::new()),
        // Factory for an `i8` sim grid.
        0x49b9e603 => com_factory!(SimGrid::<i8>::new()),
        // Factory for a `u16` sim grid.
        0x49b9e604 => com_factory!(SimGrid::<u16>::new()),
        // Factory for an `i16` sim grid.
        0x49b9e605 => com_factory!(SimGrid::<i16>::new()),
        // Factory for a `u32` sim grid.
        0x49b9e606 => com_factory!(SimGrid::<u32>::new()),
        // Factory for an `i32` sim grid.
        0x49b9e607 => com_factory!(SimGrid::<i32>::new()),
        // Factory for a `u64` sim grid.
        0x49b9e608 => com_factory!(SimGrid::<u64>::new()),
        // Factory for an `i64` sim grid.
        0x49b9e609 => com_factory!(SimGrid::<i64>::new()),
        // Factory for an `f32` sim grid.
        0x49b9e60a => com_factory!(SimGrid::<f32>::new()),
        // Factory for an `f64` sim grid.
        0x49b9e60b => com_factory!(SimGrid::<f64>::new()),
        _ => return None,
    })
}
