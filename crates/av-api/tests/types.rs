//! Layout of the value types in `av_iface::types` against the binary.
//! Each assertion cites where the size comes from (sc4skel extent, ctor or stream operator).

use av_api::*;
use std::mem::{align_of, offset_of, size_of};

#[test]
fn types_s3d_layout() {
    // Stream read of a 2D vector: the two components.
    assert_eq!((size_of::<Vector2>(), align_of::<Vector2>()), (0x8, 4));
    // Three-component float vector; occupies 0xc bytes.
    assert_eq!((size_of::<Vector3>(), align_of::<Vector3>()), (0xc, 4));
    // Aligns Z to a direction with Y up; writes the leading fields.
    assert_eq!(size_of::<Matrix3>(), 0x24);
    // Multiply-assign on a 4x4 matrix of 16 scalars; total size 0x40 bytes.
    assert_eq!(size_of::<Matrix4>(), 0x40);
    // Four-byte ARGB colour value, occupying bytes +0 through +3.
    assert_eq!((size_of::<ColorARGB8>(), align_of::<ColorARGB8>()), (4, 1));
    // Stream read of a bounding box: six floats.
    assert_eq!(size_of::<BoundingBox>(), 0x18);
    assert_eq!(offset_of!(BoundingBox, max), 0xc);
    // Computes the maximum footprint for building families from its leading fields.
    assert_eq!(size_of::<Rect2D>(), 0x10);
    // Transform value; occupies 0x38 bytes, 4-byte aligned.
    assert_eq!((size_of::<Transform>(), align_of::<Transform>()), (0x38, 4));
    assert_eq!(offset_of!(Transform, flags), 0x1);
    assert_eq!(offset_of!(Transform, rot), 0x4);
    assert_eq!(offset_of!(Transform, trans_scale), 0x28);
    // The `texel_bits` byte sits in the binding info when looking up a binding.
    assert_eq!(offset_of!(TextureBindingInfo, bits), 0x14);
    assert_eq!(offset_of!(TextureBindingInfo, texel_bits), 0x18);
    assert_eq!(size_of::<TextureBindingInfo>(), 0x1c);
    // Serial read uses an 0x88-byte local buffer; layers start at `layers`.
    assert_eq!(offset_of!(ResMaterial, w8), 0x8);
    assert_eq!(offset_of!(ResMaterial, layer_count), 0x10);
    assert_eq!(offset_of!(ResMaterial, layers), 0x18);
    assert_eq!(size_of::<ResMaterial>(), 0x88);
}

#[test]
fn types_layout() {
    // Holds one float.
    assert_eq!((size_of::<Percentage>(), align_of::<Percentage>()), (4, 4));
    assert_eq!(size_of::<GridPoint<i32>>(), 8);
    assert_eq!(size_of::<GridPoint<u8>>(), 2); // Point with unsigned-byte coordinates, 2 bytes in total.
    // GridRect<int>::IntersectRect / GridRect<float>::IntersectRect: sizeof 0x10 (sc4skel).
    assert_eq!(size_of::<GridRect<i32>>(), 0x10);
    assert_eq!(size_of::<GridRect<f32>>(), 0x10);
    assert_eq!(offset_of!(GridRect<i32>, x2), 0x8);
    // Inflates the region: `width`, `height`, and the field after them.
    // The rows pointer is an owned Vec, so the total size is not compared.
    assert_eq!(offset_of!(CellRegion<i32>, unused_10), 0x10);
    assert_eq!(offset_of!(CellRegion<i32>, width), 0x18);
    assert_eq!(offset_of!(CellRegion<i32>, height), 0x1c);
    assert_eq!(offset_of!(CellRegion<i32>, row_word_count), 0x20);
    assert_eq!(offset_of!(CellRegion<i32>, rows), 0x28);
    // Compact tile neighbourhood is a single 32-bit word.
    assert_eq!(size_of::<TileNeighborhoodCompact>(), 4);
    // reforge_types.h: the C enums are 4 bytes.
    assert_eq!(size_of::<ePortSize>(), 4);
    assert_eq!(size_of::<tVideoOptionGroup>(), 4);
    assert_eq!(size_of::<tVideoSetting>(), 4);
    assert_eq!(size_of::<AnimInfo_ePlayMode>(), 4);
}

#[test]
fn types_percentage_ctor() {
    // When `p3 & 1` is zero, `x1` is scaled by `0.01f`.
    assert_eq!(Percentage::new(50.0, false).0, 0.01f32 * 50.0);
    assert_eq!(Percentage::new(0.25, true).0, 0.25);
}
