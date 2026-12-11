//! A property set keyed by `u32`, used by `HitMan` for its registers and track definitions and by the sound property cache for per-instance properties.
//! Each key maps to a 16-byte object image: the value's member data first, then a type tag identifying the stored [`AnyValue`] type (layout as in [`crate::hitres::any`]).
//! Typed reads check the stored type and fail on a mismatch, so a `f32` value cannot be read as `u32`.
//! An untagged value (raw bytes from `set_raw`) reads as an `AnyUint32`.
//! Keys iterate in ascending unsigned order.
//! Typed reads never read wider than the stored type; only raw `set_raw` bytes shorter than 4 read their missing bytes as zero.

use crate::hitres::any::{self, AnyValue};
use framework::cast::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// PropertySetT<u32> (IID -340718371 through the interface lookup).
#[derive(Debug, Default)]
pub struct PropertySet {
    values: RefCell<BTreeMap<u32, Vec<u8>>>,
    /// Iterator kept by FirstKeyAndValue/NextKeyAndValue (the key it is on).
    cursor: RefCell<Option<u32>>,
}

impl Clone for PropertySet {
    fn clone(&self) -> Self {
        Self { values: RefCell::new(self.values.borrow().clone()), cursor: RefCell::new(None) }
    }
}

impl PropertySet {
    pub fn new() -> Self {
        Self::default()
    }

    /// SetValue(key, any): replaces the bytes stored under `key`.
    pub fn set_raw(&self, key: u32, bytes: &[u8]) -> bool {
        self.values.borrow_mut().insert(key, bytes.to_vec());
        true
    }

    /// The raw bytes stored under `key`.
    pub fn value_raw(&self, key: u32) -> Option<Vec<u8>> {
        self.values.borrow().get(&key).cloned()
    }

    /// ClearValue(key).
    pub fn clear_value(&self, key: u32) -> bool {
        self.values.borrow_mut().remove(&key).is_some()
    }

    /// `ClearAll()`.
    pub fn clear_all(&self) {
        self.values.borrow_mut().clear();
        *self.cursor.borrow_mut() = None;
    }

    /// HasValue(key).
    pub fn has_value(&self, key: u32) -> bool {
        self.values.borrow().contains_key(&key)
    }

    /// `NumValues()`.
    pub fn num_values(&self) -> u32 {
        self.values.borrow().len().trunc::<u32>()
    }

    /// Keys in iteration order.
    pub fn keys(&self) -> Vec<u32> {
        self.values.borrow().keys().copied().collect()
    }

    /// All (key, bytes) pairs in iteration order.
    pub fn entries(&self) -> Vec<(u32, Vec<u8>)> {
        self.values.borrow().iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    /// `FirstKeyAndValue`: positions the internal iterator on the first key.
    pub fn first_key_and_value(&self) -> Option<(u32, Vec<u8>)> {
        let first = self.values.borrow().iter().next().map(|(k, v)| (*k, v.clone()));
        *self.cursor.borrow_mut() = first.as_ref().map(|(k, _)| *k);
        first
    }

    /// `NextKeyAndValue`: advances the internal iterator.
    pub fn next_key_and_value(&self) -> Option<(u32, Vec<u8>)> {
        let cur = (*self.cursor.borrow())?;
        let next = self
            .values
            .borrow()
            .range((std::ops::Bound::Excluded(cur), std::ops::Bound::Unbounded))
            .next()
            .map(|(k, v)| (*k, v.clone()));
        *self.cursor.borrow_mut() = next.as_ref().map(|(k, _)| *k);
        next
    }

    // -- typed access (the Any<T> wrappers) ------------------------------

    /// Value(key, AnyUint32): `None` when absent or stored with another type.
    pub fn value_u32(&self, key: u32) -> Option<u32> {
        match any::value(self, key, any::TYPE_ID_UINT32)? {
            AnyValue::Uint32(v) => Some(v),
            _ => None,
        }
    }

    /// Value(key, `AnySint32`).
    pub fn value_i32(&self, key: u32) -> Option<i32> {
        match any::value(self, key, any::TYPE_ID_SINT32)? {
            AnyValue::Sint32(v) => Some(v),
            _ => None,
        }
    }

    /// Value(key, `AnyFloat32`).
    pub fn value_f32(&self, key: u32) -> Option<f32> {
        match any::value(self, key, any::TYPE_ID_FLOAT32)? {
            AnyValue::Float32(v) => Some(v),
            _ => None,
        }
    }

    /// SetValue(key, AnyUint32(v)).
    pub fn set_u32(&self, key: u32, v: u32) -> bool {
        any::set_value(self, key, &AnyValue::Uint32(v))
    }

    /// SetValue(key, AnySint32(v)).
    pub fn set_i32(&self, key: u32, v: i32) -> bool {
        any::set_value(self, key, &AnyValue::Sint32(v))
    }

    /// SetValue(key, AnyFloat32(v)).
    pub fn set_f32(&self, key: u32, v: f32) -> bool {
        any::set_value(self, key, &AnyValue::Float32(v))
    }
}

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// Serializer hook
// ---------------------------------------------------------------------------

/// Serializers for the hit property set and track resources (binary, XML and legacy text formats), implemented in the `hitres` module.
/// They are reached from `hitman` through this table so the two modules do not depend on each other at compile time. `hitres::install()` fills in the table.
#[derive(Clone, Copy)]
pub struct PropertySetCodec {
    /// `cHitPropertySetTrackResource::Read(stream)`: fills `set` from a track
    /// definition record (legacy "TKDT", binary or XML), `key` = the
    /// resource key of the record.
    pub read_track: fn(set: &PropertySet, key: &persist::ResourceKey, data: &[u8]) -> bool,
    /// `cHitPropertySetResource::Read(stream)` (binary or XML).
    pub read_plain: fn(set: &PropertySet, key: &persist::ResourceKey, data: &[u8]) -> bool,
    /// `cHitPropertySetTrackResource::Write` (format chosen as the original does).
    pub write_track: fn(set: &PropertySet, key: &persist::ResourceKey) -> Option<Vec<u8>>,
    /// `cHitPropertySetResource::Write`.
    pub write_plain: fn(set: &PropertySet, key: &persist::ResourceKey) -> Option<Vec<u8>>,
}

thread_local! {
    static CODEC: std::cell::Cell<Option<PropertySetCodec>> = const { std::cell::Cell::new(None) };
}

/// Installs the serializers (called by `hitres::install`).
pub fn install_codec(c: PropertySetCodec) {
    CODEC.with(|x| x.set(Some(c)));
}

/// The installed serializers, if any.
pub fn codec() -> Option<PropertySetCodec> {
    CODEC.with(std::cell::Cell::get)
}

// PropertySetT<u32> (IID -340718371): the set's own face (it has no
// ported trait; the set is the only implementation).
crate::concrete_face!(PropertySet = crate::ids::IID_IGZPROPERTYSET_U32);
