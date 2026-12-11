//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` factory functions, registered at startup the same way the avenue com/ tables register them.
//! Used by the test facade via `World::builder().classes(av_networks::CLASSES)` (see docs/CONTRACT-TESTS.md); the game itself does not read it.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // NetworkLotManager
    ComClass::new(0xe9a6cd3b, || -> Rc<dyn Object> { crate::network_lot::NetworkLotManager::new() }),
    // PowerLineOccupant
    ComClass::new(0xc9c05c5d, || -> Rc<dyn Object> { crate::power_line_occupant::PowerLineOccupant::new() }),
    // PowerPoleOccupant
    ComClass::new(0x09c05c6a, || -> Rc<dyn Object> { crate::power_line_occupant::PowerPoleOccupant::new() }),
    // NetworkLayoutCustomView
    ComClass::new(0x4b8ea424, || -> Rc<dyn Object> { crate::network_layout_view::NetworkLayoutCustomView::new() }),
    // Creates the network manager. Construction reloads the network rules through resource loading.
    ComClass::new(0xc990bd46, || -> Rc<dyn Object> { crate::network_manager::NetworkManager::new() }),
    ComClass::new(0x6a19bdd8, || -> Rc<dyn Object> { crate::underground_network_tool::PipeCustomView::new_pipe() }),
    ComClass::new(0x4a19bde3, || -> Rc<dyn Object> { crate::underground_network_tool::SubwayCustomView::new_subway() }),
    // Creates a new network occupant.
    ComClass::new(0xc9c05c6e, || -> Rc<dyn Object> { crate::network_occupant_com::NetworkOccupantCom::new() }),
    ComClass::new(0x49c1a034, || -> Rc<dyn Object> {
        crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_pre_built()
    }),
    ComClass::new(0x49cc1bcd, || -> Rc<dyn Object> {
        crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_bridge()
    }),
    ComClass::new(0x8a4bd52b, || -> Rc<dyn Object> {
        crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom::new_tunnel()
    }),
    ComClass::new(0x49c05b9f, || -> Rc<dyn Object> {
        crate::underground_occupant_com::UndergroundOccupantCom::new_pipe()
    }),
    ComClass::new(0xca16374f, || -> Rc<dyn Object> {
        crate::underground_occupant_com::UndergroundOccupantCom::new_subway()
    }),
    ComClass::new(0xea0a5acf, || -> Rc<dyn Object> {
        crate::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_pipe()
    }),
    ComClass::new(0xca15ed6b, || -> Rc<dyn Object> {
        crate::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_subway()
    }),
];
