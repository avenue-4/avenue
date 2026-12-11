//! `CLASSES`: CLSIDs of this crate's classes and their `COM_Create<Class>` constructors, registered at startup the same way the director registers them (the same CLSIDs avenue's com/classes.rs registers). For the test facade (`World::builder().classes(av_ui::CLASSES)`, docs/CONTRACT-TESTS.md). Only the classes a contract test creates so far are listed.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`).
pub const CLASSES: &[ComClass] =
    &[ComClass::new(crate::simulator::CLSID_SIMULATOR, || -> Rc<dyn Object> { crate::simulator::Simulator::new() })];
