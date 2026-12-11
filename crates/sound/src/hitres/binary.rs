//! Binary serializer for a property set keyed by `u32`. Layout (little-endian):
//!
//! ```text
//! u32 magic = 0x2BEA4862
//! u16 version = 1            (Read accepts 0 and 1)
//! u32 count
//! count x { u32 TypeID, u32 key, value }
//!   AnyBoolean 0xCBA908E1: u8 (Read: != 0)
//!   AnyUint32  0xEB61E4F7: u32
//!   AnyFloat32 0xABC78708: f32
//!   AnyString  0x0B8BEA18: u32 length + bytes (SetFieldString)
//! ```
//!
//! Read behaviour:
//! - A wrong magic, a failed read or a version > 1 fails.
//! - An entry of any other `TypeID` (`AnySint32` included) is skipped without reading a value, so the next entry is read from where the value would have started.
//! - A string that cannot be read fails; values already stored stay stored.
//!
//! Write behaviour:
//! - An empty set writes nothing and fails.
//! - A value of another type (`AnySint32` included) fails after its `TypeID` and key were written.
//! - Entries are written in key order.

use crate::property_set::PropertySet;

use super::any::{self, AnyValue};
use super::stream::{RecordReader, RecordWriter};

/// The magic number written and checked in both directions.
pub const MAGIC: u32 = 0x2BEA_4862;
/// The version written on output; reading accepts this version and older (0 and 1).
pub const VERSION: u16 = 1;

/// Read(stream, set), from the current position of `rec`.
pub fn read(rec: &mut RecordReader, set: &PropertySet) -> bool {
    if rec.get_u32() != Some(MAGIC) {
        return false;
    }
    // Reads a 16-bit unsigned integer from the serializer's input into the version field.
    let Some(version) = rec.get_u16() else { return false };
    if version > 1 {
        return false;
    }
    let Some(count) = rec.get_u32() else { return false };
    for _ in 0..count {
        let Some(type_id) = rec.get_u32() else { return false };
        let Some(key) = rec.get_u32() else { return false };
        let v = match type_id {
            any::TYPE_ID_BOOLEAN => {
                let Some(b) = rec.get_u8() else { return false };
                AnyValue::Boolean(b != 0)
            }
            any::TYPE_ID_UINT32 => {
                let Some(v) = rec.get_u32() else { return false };
                AnyValue::Uint32(v)
            }
            any::TYPE_ID_FLOAT32 => {
                let Some(v) = rec.get_f32() else { return false };
                AnyValue::Float32(v)
            }
            any::TYPE_ID_STRING => {
                let Some(s) = rec.get_gz_str() else { return false };
                AnyValue::String(s)
            }
            _ => continue,
        };
        any::set_value(set, key, &v);
    }
    true
}

/// Write(stream, set, _): the result and the bytes written (also on failure).
pub fn write(set: &PropertySet) -> (bool, Vec<u8>) {
    let mut w = RecordWriter::new();
    let Some((mut key, mut img)) = set.first_key_and_value() else {
        return (false, w.data);
    };
    w.set_u32(MAGIC);
    w.set_u16(VERSION);
    w.set_u32(set.num_values());
    loop {
        let v = AnyValue::from_image(&img);
        w.set_u32(v.type_id());
        w.set_u32(key);
        match v {
            AnyValue::Boolean(b) => w.set_u8(u8::from(b)),
            AnyValue::Uint32(x) => w.set_u32(x),
            AnyValue::Float32(f) => w.set_f32(f),
            AnyValue::String(s) => w.set_gz_str(&s),
            AnyValue::Sint32(_) => return (false, w.data),
        };
        match set.next_key_and_value() {
            Some((k, i)) => {
                key = k;
                img = i;
            }
            None => return (true, w.data),
        }
    }
}

#[cfg(test)]
mod tests;
