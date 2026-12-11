//! This module's part of the hit-manager director is registering the uint32 property-set XML reader class. The director's other classes and its start, init, and shutdown hooks are handled in the `hitman` module.

use std::rc::Rc;

use crate::com::{self, Object};

use super::xml_reader::{CLSID_PROPERTY_SET_UINT32_XML_READER, PropertySetUint32XmlReader};

/// Registers the uint32 property-set XML reader class with the director's class table, keyed by class ID `-1415549196`, using its `Create` function as the factory.
pub fn add_classes() {
    com::register_class(CLSID_PROPERTY_SET_UINT32_XML_READER, || PropertySetUint32XmlReader::new() as Rc<dyn Object>);
}
