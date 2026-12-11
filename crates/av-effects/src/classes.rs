//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` constructors, the entries registered with the class director at construction (the same list the avenue crate's com tables register).
//! For the test facade (`World::builder().classes(av_effects::CLASSES)`, docs/CONTRACT-TESTS.md); the game does not read it.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // EffectsParser
    ComClass::new(0xa956ad14, || -> Rc<dyn Object> { crate::effects_parser::EffectsParser::new() }),
    // EffectsManager
    ComClass::new(0x49822f75, || -> Rc<dyn Object> { crate::effects_manager::EffectsManager::new() }),
    // EffectsResource
    ComClass::new(0x2a5118ad, || -> Rc<dyn Object> { crate::effects_resource::EffectsResource::new() }),
    // EffectsResourceFactory
    ComClass::new(0xea5118b5, || -> Rc<dyn Object> { crate::effects_resource::EffectsResourceFactory::new() }),
];
