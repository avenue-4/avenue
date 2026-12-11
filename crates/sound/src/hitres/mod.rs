//! Serializers for the Hit property-set resources: track definitions (legacy text, binary, or XML), register and property-cache sets (binary or XML), the generic binary/XML serializer, the uint32 XML reader, and the any-image wrappers that the sets store.
//! The resource types themselves (query interface, keys, refcount, private copies) and the resource factory live in `hitman`, which reaches the functions here through [`crate::property_set::codec`] (installed by [`install`]).
//! # Resource types
//! | type | class | Read | Write |
//! |------|-------|------|-------|
//! | 0x0B8D821A | track definition | legacy text reader | legacy text writer |
//! | 0x0B9EB87E | track definition | binary or XML serializer | XML writer |
//! | 0xEBFEE345 | register/property-cache set | XML serializer | XML writer |
//! | 0xEBFEE349 | register/property-cache set | binary serializer | binary writer |
//! The "serializer" reads binary or XML according to the first u32 of the data, whatever the resource type, so the XML and binary read entries are the same function. Any other type: Read and Write return false.
//! Track read first stores the record's instance id under the property key below, then dispatches, and returns the reader's result.
//! In the shipped game every track definition is legacy text (869 records of type 0x0B8D821A in Sound.dat). No record of the other three types exists in any .dat/.sc4 of the install, and XML can be written but not read, since no XML parser is implemented (see [`xml`]).

pub mod any;
pub mod binary;
pub mod director;
pub mod legacy;
pub mod serializer;
pub mod stream;
pub mod text;
pub mod xml;
pub mod xml_reader;

use persist::ResourceKey;

use crate::property_set::{self, PropertySet, PropertySetCodec};

use any::AnyValue;

/// Track definitions in the legacy text format (`CreateInstance` case 193823258).
pub const TYPE_TRACK_LEGACY: u32 = 0x0B8D_821A;
/// Track definitions read by the serializer, written as XML (case 194951294).
pub const TYPE_TRACK: u32 = 0x0B9E_B87E;
/// Property sets written as XML (case -335617211; also the property-cache
/// instances and `HitMan`'s register sets).
pub const TYPE_PROPERTY_SET_XML: u32 = 0xEBFE_E345;
/// Property sets written binary (case -335617207).
pub const TYPE_PROPERTY_SET_BINARY: u32 = 0xEBFE_E349;

/// Property key under which the track reader stores the record's instance id (-9464506 as a signed value).
pub const PROP_TRACK_INSTANCE: u32 = 0xFF6F_9546;
/// `CreateInstance` of a track resource: SetValue(-11757634, AnyUint32(-1416611301)).
pub const PROP_PARENT_SET: u32 = 0xFF4C_97BE;
/// The value: the instance of `HitMan`'s track-default set.
pub const PARENT_SET_TRACK_DEFAULTS: u32 = 0xAB90_3A1B;
/// `CreateInstance` of a track resource: SetValue(-14885014, AnyString("Track")).
pub const PROP_CLASS_NAME: u32 = 0xFF1C_DF6A;
/// The value of [`PROP_CLASS_NAME`].
pub const CLASS_NAME_TRACK: &str = "Track";

/// The two values the resource factory in `hitman` puts in a new track resource before any read; the images are those of [`any`].
pub fn init_new_track_set(set: &PropertySet) {
    any::set_value(set, PROP_PARENT_SET, &AnyValue::Uint32(PARENT_SET_TRACK_DEFAULTS));
    any::set_value(set, PROP_CLASS_NAME, &AnyValue::string(CLASS_NAME_TRACK));
}

pub fn track_read(set: &PropertySet, key: &ResourceKey, raw_bytes: &[u8]) -> bool {
    any::set_value(set, PROP_TRACK_INSTANCE, &AnyValue::Uint32(key.instance_id));
    if key.type_id == TYPE_TRACK_LEGACY {
        legacy::read_legacy_format(set, key.instance_id, raw_bytes)
    } else {
        serializer::read(raw_bytes, set)
    }
}

/// Returns `None` when the write fails.
pub fn track_write(set: &PropertySet, key: &ResourceKey) -> Option<Vec<u8>> {
    match key.type_id {
        TYPE_TRACK => {
            let (ok, out) = serializer::write(set, false); // Write_XmlFormat
            ok.then_some(out)
        }
        TYPE_TRACK_LEGACY => Some(legacy::write_old_format(set)),
        _ => None,
    }
}

/// Delegates to the shared serializer, which chooses binary or XML from the data.
pub fn plain_read(set: &PropertySet, key: &ResourceKey, raw_bytes: &[u8]) -> bool {
    match key.type_id {
        TYPE_PROPERTY_SET_XML | TYPE_PROPERTY_SET_BINARY => serializer::read(raw_bytes, set),
        _ => false,
    }
}

/// Writes the set as XML or binary, depending on the resource type.
pub fn plain_write(set: &PropertySet, key: &ResourceKey) -> Option<Vec<u8>> {
    let binary = match key.type_id {
        TYPE_PROPERTY_SET_XML => false,
        TYPE_PROPERTY_SET_BINARY => true,
        _ => return None,
    };
    let (ok, out) = serializer::write(set, binary);
    ok.then_some(out)
}

/// The codec table for `property_set::install_codec`.
pub fn codec() -> PropertySetCodec {
    PropertySetCodec {
        read_track: track_read,
        read_plain: plain_read,
        write_track: track_write,
        write_plain: plain_write,
    }
}

/// Installs the serializers and registers this module's COM class.
pub fn install() {
    property_set::install_codec(codec());
    director::add_classes();
}

#[cfg(test)]
mod tests;
