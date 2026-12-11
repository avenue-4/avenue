//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` constructors. These are the entries registered when the director is constructed, the same list avenue's com/ tables register.
//! For the test facade (`World::builder().classes(av_disasters::CLASSES)`, docs/CONTRACT-TESTS.md); the game does not read it.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // FireOccupant
    ComClass::new(0x29d25f1d, || -> Rc<dyn Object> { crate::fire_occupant::FireOccupant::new() }),
    // DisasterLayer
    ComClass::new(0x61f6abf5, || -> Rc<dyn Object> { crate::disaster_layer::DisasterLayer::new() }),
    // DisasterManagerFire
    ComClass::new(0x69c1718e, || -> Rc<dyn Object> { crate::disaster_manager_fire::DisasterManagerFire::new() }),
    // DisasterInstanceFire
    ComClass::new(0x69c1718f, || -> Rc<dyn Object> { crate::disaster_manager_fire::DisasterInstanceFire::new() }),
    // DisasterManagerEarthquake
    ComClass::new(0x0a086bd3, || -> Rc<dyn Object> { crate::disaster_earthquake::DisasterManagerEarthquake::new() }),
    // DisasterInstanceEarthquake
    ComClass::new(0xaa086d86, || -> Rc<dyn Object> { crate::disaster_earthquake::DisasterInstanceEarthquake::new() }),
    // DisasterManagerPipeBurst
    ComClass::new(0x4a132fdf, || -> Rc<dyn Object> { crate::disaster_pipe_burst::DisasterManagerPipeBurst::new() }),
    // DisasterInstancePipeBurst
    ComClass::new(0x0a133012, || -> Rc<dyn Object> { crate::disaster_pipe_burst::DisasterInstancePipeBurst::new() }),
    // DisasterManagerVolcano
    ComClass::new(0xa9b5ab9f, || -> Rc<dyn Object> { crate::disaster_volcano::DisasterManagerVolcano::new() }),
    // DisasterInstanceVolcano
    ComClass::new(0x29b5ab89, || -> Rc<dyn Object> { crate::disaster_volcano::DisasterInstanceVolcano::new() }),
    // DisasterManagerRiot
    ComClass::new(0x4a38206c, || -> Rc<dyn Object> { crate::disaster_riot::DisasterManagerRiot::new() }),
    // DisasterInstanceRiot
    ComClass::new(0x4a38206d, || -> Rc<dyn Object> { crate::disaster_riot::DisasterInstanceRiot::new() }),
    // DisasterManagerEffect
    ComClass::new(0x6a7b3e9b, || -> Rc<dyn Object> { crate::disaster_effect::DisasterManagerEffect::new() }),
    // DisasterManagerToxic
    ComClass::new(0xebfb0402, || -> Rc<dyn Object> { crate::disaster_toxic::DisasterManagerToxic::new() }),
];
