//! Object images of the typed `Any` wrapper that `HitMan` writes into and reads from property sets.
//! `PropertySet::SetValue` stores the 16-byte object image of the wrapper (via `CopyTo`). `Value(key, &any)` fails when the stored image is of another type: `CopyFrom` compares the two `TypeIDs` and returns false on a mismatch. So a float register cannot be read with `GetRegisterVal` (that slot is skipped and the next property set in the chain is asked), and an int register cannot be read with `GetRegisterFloat`.
//! The image layout is the one `hitres::any` uses, so both modules read each other's values: member data first (value little-endian, zero padding to 8 bytes), then the 8-byte vtable address used as the type tag. The core's `PropertySet::set_u32` / `value_u32` (and the property cache) write and read the same tagged images. A raw 4-byte value without a tag (`set_raw`) reads as an `AnyUint32`.

use crate::property_set::PropertySet;

/// Type tag for the unsigned 32-bit `Any` image, as written by `CopyTo`.
pub const VTBL_UINT32: u64 = 0x1_00B0_A730;
/// Type tag for the signed 32-bit `Any` image.
pub const VTBL_SINT32: u64 = 0x1_00B0_B538;
/// Type tag for the 32-bit float `Any` image.
pub const VTBL_FLOAT32: u64 = 0x1_00B0_A878;
/// Type tag for the boolean `Any` image.
pub const VTBL_BOOLEAN: u64 = 0x1_00B0_B358;
/// Type tag for the string `Any` image.
pub const VTBL_STRING: u64 = 0x1_00B0_A7D8;

/// The wrapper class of a stored image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnyType {
    Uint32,
    Sint32,
    Float32,
    Boolean,
    String,
}

fn first4(b: &[u8]) -> [u8; 4] {
    let mut v = [0u8; 4];
    let n = b.len().min(4);
    v[..n].copy_from_slice(&b[..n]);
    v
}

/// The type of a stored image (untagged = `AnyUint32`).
pub fn image_type(img: &[u8]) -> AnyType {
    if img.len() >= 8 {
        let tag = u64::from_le_bytes(img[img.len() - 8..].try_into().unwrap());
        match tag {
            VTBL_UINT32 => return AnyType::Uint32,
            VTBL_SINT32 => return AnyType::Sint32,
            VTBL_FLOAT32 => return AnyType::Float32,
            VTBL_BOOLEAN => return AnyType::Boolean,
            VTBL_STRING => return AnyType::String,
            _ => {}
        }
    }
    AnyType::Uint32
}

fn scalar_image(bits: u32, vtbl: u64) -> [u8; 16] {
    let mut img = [0u8; 16];
    img[..4].copy_from_slice(&bits.to_le_bytes());
    img[8..].copy_from_slice(&vtbl.to_le_bytes());
    img
}

/// SetValue(key, AnyUint32(v)).
pub fn set_u32(set: &PropertySet, key: u32, v: u32) -> bool {
    set.set_raw(key, &scalar_image(v, VTBL_UINT32))
}

/// SetValue(key, AnyFloat32(v)).
pub fn set_f32(set: &PropertySet, key: u32, v: f32) -> bool {
    set.set_raw(key, &scalar_image(v.to_bits(), VTBL_FLOAT32))
}

/// SetValue(key, AnyString(s)).
pub fn set_string(set: &PropertySet, key: u32, s: &str) -> bool {
    let mut img = s.as_bytes().to_vec();
    img.extend_from_slice(&VTBL_STRING.to_le_bytes());
    set.set_raw(key, &img)
}

/// Value(key, AnyUint32): `None` when absent or stored with another type.
pub fn value_u32(set: &PropertySet, key: u32) -> Option<u32> {
    let img = set.value_raw(key)?;
    (image_type(&img) == AnyType::Uint32).then(|| u32::from_le_bytes(first4(&img)))
}

/// Value(key, `AnyFloat32`).
pub fn value_f32(set: &PropertySet, key: u32) -> Option<f32> {
    let img = set.value_raw(key)?;
    (image_type(&img) == AnyType::Float32).then(|| f32::from_bits(u32::from_le_bytes(first4(&img))))
}

/// Value(key, `AnyString`).
pub fn value_string(set: &PropertySet, key: u32) -> Option<String> {
    let img = set.value_raw(key)?;
    (image_type(&img) == AnyType::String).then(|| String::from_utf8_lossy(&img[..img.len() - 8]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_reads_check_the_wrapper() {
        let s = PropertySet::new();
        set_u32(&s, 1, 7);
        set_f32(&s, 2, 1.5);
        s.set_raw(3, &9u32.to_le_bytes()); // untagged bytes = AnyUint32
        assert_eq!(value_u32(&s, 1), Some(7));
        assert_eq!(value_f32(&s, 1), None);
        assert_eq!(value_f32(&s, 2), Some(1.5));
        assert_eq!(value_u32(&s, 2), None);
        assert_eq!(value_u32(&s, 3), Some(9));
        set_string(&s, 4, "Track");
        assert_eq!(value_string(&s, 4).as_deref(), Some("Track"));
        assert_eq!(value_u32(&s, 4), None);
        // the core's typed reads agree
        assert_eq!(s.value_u32(1), Some(7));
        assert_eq!(s.value_u32(2), None);
    }
}
