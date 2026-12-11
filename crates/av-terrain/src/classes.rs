//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` constructors, registered with the director when it is constructed. They are the same CLSIDs that avenue's com/ tables register. Used by the test facade (`World::builder().classes(av_terrain::CLASSES)`, docs/CONTRACT-TESTS.md).

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // SurfaceWater (COM_cSTESurfaceWaterCLSID)
    ComClass::new(0x0b8da7db, || -> Rc<dyn Object> { crate::surface_water::SurfaceWater::new() }),
    // Terrain (COM_cSTETerrainCLSID)
    ComClass::new(0xe98f9525, || -> Rc<dyn Object> { crate::terrain::Terrain::new_rc() }),
    // TerrainView3D (COM_cSTETerrainView3DCLSID)
    ComClass::new(0xc9b84e10, || -> Rc<dyn Object> { crate::terrain_view3_d::TerrainView3DCom::new() }),
];
