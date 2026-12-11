//! Typed wrappers that the Hit property sets store their values with: `AnyUint32`, `AnySint32`,
//! `AnyFloat32`, `AnyBoolean` and `AnyString`.
//! # What is stored
//! Every wrapper reports a `DataSize()` of 16 and writes a complete 16-byte image: the value first,
//! then padding, with a type identifier. Storing a value under an existing key first destroys the
//! image already there. The vector is resized to `DataSize()` and filled by `CopyTo`.
//! `AnyUint32` and `AnySint32` hold a 32-bit integer followed by 4 bytes of padding.
//! `AnyFloat32` holds the f32 bits followed by 4 bytes of padding. `AnyBoolean` holds a bool byte
//! followed by 7 bytes of padding. `AnyString` holds a reference-counted string pointer, with its
//! reference count incremented.
//! `CopyTo` never writes the padding bytes. A fresh vector is zeroed, while an overwritten one keeps
//! the previous image's bytes there.
//! Reading a value checks the requested wrapper's type identifier against the stored image's and
//! fails on a mismatch. So a value stored as `AnyFloat32` cannot be read as `AnyUint32`.
//! Key iteration hands out the stored image itself as a generic any value, which is how serializers
//! learn each value's type.
//! # The image kept here
//! Rust cannot store a vtable pointer, so the image kept in `PropertySet` holds the value first
//! (little-endian, zero-padded to 8 bytes), followed by an 8-byte type tag that identifies the
//! wrapper type.
//! `AnyString` keeps the string's bytes instead of a pointer, followed by the tag. The image is
//! then `len + 8` bytes. The string is copied rather than shared through a reference count.
//! The typed accessors on `PropertySet` (`set_u32`, `value_u32`, and so on) go through [`set_value`]
//! and [`value`]. So they write tagged images and check the type when reading.
//! Only raw bytes stored with `PropertySet::set_raw` can lack a tag. Such a value is taken as an
//! `AnyUint32` image whose value is its first 4 bytes, with missing bytes read as 0.
//! Unlike the original game, overwriting a value does not preserve the padding bytes of the
//! previous image. Only a comparison of raw images could observe them.

use crate::property_set::PropertySet;
use framework::cast::*;

/// Type ID of the `AnyUint32` wrapper.
pub const TYPE_ID_UINT32: u32 = 0xEB61_E4F7;
/// Type ID of the `AnySint32` wrapper.
pub const TYPE_ID_SINT32: u32 = 0x0C26_4712;
/// Type ID of the `AnyFloat32` wrapper.
pub const TYPE_ID_FLOAT32: u32 = 0xABC7_8708;
/// Type ID of the `AnyBoolean` wrapper.
pub const TYPE_ID_BOOLEAN: u32 = 0xCBA9_08E1;
/// Type ID of the `AnyString` wrapper.
pub const TYPE_ID_STRING: u32 = 0x0B8B_EA18;

/// Vtable tag written into `AnyUint32` images: the class's vtable address plus 0x10.
pub const VTBL_UINT32: u64 = 0x1_00B0_A730;
/// Vtable tag written into `AnySint32` images: the class's vtable address plus 0x10.
pub const VTBL_SINT32: u64 = 0x1_00B0_B538;
/// Vtable tag written into `AnyFloat32` images: the class's vtable address plus 0x10.
pub const VTBL_FLOAT32: u64 = 0x1_00B0_A878;
/// Vtable tag written into `AnyBoolean` images: the class's vtable address plus 0x10.
pub const VTBL_BOOLEAN: u64 = 0x1_00B0_B358;
/// Vtable tag written into `AnyString` images: the class's vtable address plus 0x10.
pub const VTBL_STRING: u64 = 0x1_00B0_A7D8;

/// `DataSize()` of every wrapper (16: vtable + member data).
pub const DATA_SIZE: u32 = 16;
/// `MemberDataSize()` = `DataSize()` - 8.
pub const MEMBER_DATA_SIZE: u32 = DATA_SIZE - 8;

/// An Any value: the wrapper class and its member.
#[derive(Clone, Debug, PartialEq)]
pub enum AnyValue {
    Uint32(u32),
    Sint32(i32),
    Float32(f32),
    Boolean(bool),
    /// The bytes of the EngineString the `AnyString` points to.
    String(Vec<u8>),
}

impl AnyValue {
    /// `AnyString` from text.
    pub fn string(s: &str) -> Self {
        AnyValue::String(s.as_bytes().to_vec())
    }

    /// `TypeID()`.
    pub fn type_id(&self) -> u32 {
        match self {
            AnyValue::Uint32(_) => TYPE_ID_UINT32,
            AnyValue::Sint32(_) => TYPE_ID_SINT32,
            AnyValue::Float32(_) => TYPE_ID_FLOAT32,
            AnyValue::Boolean(_) => TYPE_ID_BOOLEAN,
            AnyValue::String(_) => TYPE_ID_STRING,
        }
    }

    /// Address of the class vtable (what `CopyTo` writes at image offset 0).
    pub fn vtable(&self) -> u64 {
        match self {
            AnyValue::Uint32(_) => VTBL_UINT32,
            AnyValue::Sint32(_) => VTBL_SINT32,
            AnyValue::Float32(_) => VTBL_FLOAT32,
            AnyValue::Boolean(_) => VTBL_BOOLEAN,
            AnyValue::String(_) => VTBL_STRING,
        }
    }

    /// `DataSize()` (16 for every wrapper).
    pub fn data_size(&self) -> u32 {
        DATA_SIZE
    }

    /// Size of the member data: `DataSize()` minus the 8-byte type tag.
    pub fn member_data_size(&self) -> u32 {
        MEMBER_DATA_SIZE
    }

    /// The 8 member bytes of a scalar image (value little-endian, zero
    /// padding); for `AnyString` the string bytes.
    pub fn member_bytes(&self) -> Vec<u8> {
        let mut m = vec![0u8; 8];
        match self {
            AnyValue::Uint32(v) => m[..4].copy_from_slice(&v.to_le_bytes()),
            AnyValue::Sint32(v) => m[..4].copy_from_slice(&v.to_le_bytes()),
            AnyValue::Float32(v) => m[..4].copy_from_slice(&v.to_bits().to_le_bytes()),
            AnyValue::Boolean(b) => m[0] = u8::from(*b),
            AnyValue::String(s) => return s.clone(),
        }
        m
    }

    /// `CopyTo`: the image stored in the property set (see the module doc).
    pub fn image(&self) -> Vec<u8> {
        let mut img = self.member_bytes();
        img.extend_from_slice(&self.vtable().to_le_bytes());
        img
    }

    /// The object a stored image is (what calling `TypeID()` through the
    /// image's vtable tells). An untagged image is an `AnyUint32`.
    pub fn from_image(img: &[u8]) -> AnyValue {
        let tag =
            if img.len() >= 8 { Some(u64::from_le_bytes(img[img.len() - 8..].try_into().unwrap())) } else { None };
        let first4 = |b: &[u8]| {
            let mut v = [0u8; 4];
            let n = b.len().min(4);
            v[..n].copy_from_slice(&b[..n]);
            v
        };
        match tag {
            Some(VTBL_UINT32) => AnyValue::Uint32(u32::from_le_bytes(first4(img))),
            Some(VTBL_SINT32) => AnyValue::Sint32(i32::from_le_bytes(first4(img))),
            Some(VTBL_FLOAT32) => AnyValue::Float32(f32::from_bits(u32::from_le_bytes(first4(img)))),
            Some(VTBL_BOOLEAN) => AnyValue::Boolean(img[0] != 0),
            Some(VTBL_STRING) => AnyValue::String(img[..img.len() - 8].to_vec()),
            // Unknown tags read like the integer tag, which is spelled out above.
            #[allow(clippy::match_same_arms)]
            _ => AnyValue::Uint32(u32::from_le_bytes(first4(img))),
        }
    }

    /// "`AnyUint32` 0x… (decimal)", "`AnyString` \"…\"", … for dumps.
    pub fn describe(&self) -> String {
        match self {
            AnyValue::Uint32(v) => format!("AnyUint32 0x{v:08X} ({v})"),
            AnyValue::Sint32(v) => format!("AnySint32 {v}"),
            AnyValue::Float32(v) => format!("AnyFloat32 {v}"),
            AnyValue::Boolean(v) => format!("AnyBoolean {v}"),
            AnyValue::String(s) => format!("AnyString {:?}", String::from_utf8_lossy(s)),
        }
    }

    /// `TypeID()` of a stored image.
    pub fn image_type_id(img: &[u8]) -> u32 {
        AnyValue::from_image(img).type_id()
    }

    /// Reads a value out of an image for the wrapper whose `TypeID` is `type_id`.
    /// Returns the stored value when the image has that type, `None` otherwise, by comparing the two `TypeIDs`.
    pub fn copy_from_image(type_id: u32, img: &[u8]) -> Option<AnyValue> {
        let v = AnyValue::from_image(img);
        (v.type_id() == type_id).then_some(v)
    }

    /// Compares this value with another one.
    /// Scalars compare the 8 member bytes of both images as signed chars, and the first difference wins. The order is therefore byte-wise rather than numeric, so 1 sorts above 256.
    /// `AnyString` compares its strings with the string comparison (case flag set to true): a strncmp over the shorter length, then the length difference.
    pub fn compare_to(&self, other: &AnyValue) -> i32 {
        if let AnyValue::String(a) = self {
            let b = match other {
                AnyValue::String(b) => b.clone(),
                // The original reads the other image's member as a
                // StringInterface*: only strings are meaningful here.
                o => o.member_bytes(),
            };
            compare_to(a, &b)
        } else {
            let a = self.member_bytes();
            let b = other.member_bytes();
            // The comparison always looks at 8 bytes; `b` may be shorter and is padded with zeros.
            for (i, &ai) in a[..8].iter().enumerate() {
                let (x, y) = (ai.cast_signed(), b.get(i).copied().unwrap_or(0).cast_signed());
                if x < y {
                    return -1;
                }
                if x > y {
                    return 1;
                }
            }
            0
        }
    }
}

/// Byte-string comparison used for strings: compares up to the shorter length with strncmp semantics (unsigned bytes, stopping at a NUL).
/// If that is equal, the length difference decides. So "tr\0ue" and "tr\0xyz!" compare by their lengths.
pub fn compare_to(a: &[u8], b: &[u8]) -> i32 {
    let n = a.len().min(b.len());
    for i in 0..n {
        let (x, y) = (a[i], b[i]);
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        if x == 0 {
            break;
        }
    }
    a.len().trunc::<i32>() - b.len().trunc::<i32>()
}

// ---------------------------------------------------------------------------
// Property set access through the wrappers
// ---------------------------------------------------------------------------

/// SetValue(key, any).
pub fn set_value(set: &PropertySet, key: u32, v: &AnyValue) -> bool {
    set.set_raw(key, &v.image())
}

/// Value(key, &any) with a wrapper of type `type_id`: `None` when the key
/// is absent or the stored image has another type.
pub fn value(set: &PropertySet, key: u32, type_id: u32) -> Option<AnyValue> {
    AnyValue::copy_from_image(type_id, &set.value_raw(key)?)
}

/// Value(key, `AnyUint32`).
pub fn value_u32(set: &PropertySet, key: u32) -> Option<u32> {
    match value(set, key, TYPE_ID_UINT32)? {
        AnyValue::Uint32(v) => Some(v),
        _ => None,
    }
}

/// Value(key, AnyString): the string bytes.
pub fn value_string(set: &PropertySet, key: u32) -> Option<Vec<u8>> {
    match value(set, key, TYPE_ID_STRING)? {
        AnyValue::String(s) => Some(s),
        _ => None,
    }
}

/// The stored object of `key` whatever its type.
pub fn stored(set: &PropertySet, key: u32) -> Option<AnyValue> {
    set.value_raw(key).map(|img| AnyValue::from_image(&img))
}

#[cfg(test)]
mod tests;
