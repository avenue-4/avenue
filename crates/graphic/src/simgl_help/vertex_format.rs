//! Vertex formats for the `SimGL` layer.
//! An eGDVertexFormat is either one of the named formats (small positive numbers, see `vf`) or a packed format: bit 31 set and, for each element type, a small count stored at the bit offset `K_VF_OFFSET[type]`. The named formats are packed by `pack_standard_vertex_format`. The tables below hold the per-element-type layout constants used to decode packed formats.

/// Named eGDVertexFormat values (the cases of `PackStandardVertexFormat` and
/// `StandardVFStride`). The element order inside a vertex is always
/// position, element types 1 and 2, normal, element 4, colours, texture
/// coordinates — see `standard_vf_element_offset`.
use framework::cast::*;
pub mod vf {
    /// xyz + diffuse (16 bytes).
    pub const V3F_C4UB: u32 = 1;
    /// xyz + uv (20 bytes).
    pub const V3F_T2F: u32 = 2;
    /// xyz + two uv sets (28 bytes).
    pub const V3F_2T2F: u32 = 3;
    /// xyz + diffuse + uv (24 bytes): the UI format.
    pub const V3F_C4UB_T2F: u32 = 10;
    /// xyz + diffuse + two uv sets (32 bytes): the driver's canonical vertex.
    pub const V3F_C4UB_2T2F: u32 = 11;
    /// xyz (12 bytes).
    pub const V3F: u32 = 32;
    /// xyz + normal (24 bytes).
    pub const V3F_N3F: u32 = 33;
    /// xyz + normal + diffuse (28 bytes).
    pub const V3F_N3F_C4UB: u32 = 34;
    /// xyz + normal + uv (32 bytes).
    pub const V3F_N3F_T2F: u32 = 35;
    /// xyz + normal + two uv sets (40 bytes).
    pub const V3F_N3F_2T2F: u32 = 36;
    /// xyz + normal + diffuse + uv (36 bytes).
    pub const V3F_N3F_C4UB_T2F: u32 = 37;
    /// xyz + normal + diffuse + two uv sets (44 bytes).
    pub const V3F_N3F_C4UB_2T2F: u32 = 38;
}

/// eGDElementType values as far as the tables show them: index into
/// kVFOffset/kVFMask/kVFEltSize.
pub mod element {
    /// xyz, 12 bytes, count in bits 0-1.
    pub const POSITION: u32 = 0;
    /// 4 bytes, count in bits 2-4 (laid out before the position by
    /// `StandardVFElementOffset`, whose mask for it is 0).
    pub const TYPE1: u32 = 1;
    /// 4 bytes, count in bit 5.
    pub const TYPE2: u32 = 2;
    /// 12 bytes, count in bit 6.
    pub const NORMAL: u32 = 3;
    /// 4 bytes, count in bit 7.
    pub const TYPE4: u32 = 4;
    /// Packed 32-bit colour, count in bits 8-9.
    pub const COLOR: u32 = 5;
    /// One float texture coordinate, count in bits 10-13.
    pub const TEXCOORD1: u32 = 6;
    /// Two float texture coordinates, count in bits 14-17.
    pub const TEXCOORD2: u32 = 7;
    /// Three float texture coordinates, count in bits 18-21.
    pub const TEXCOORD3: u32 = 8;
    /// Four float texture coordinates, count in bits 22-25.
    pub const TEXCOORD4: u32 = 9;
}

/// Bit offset of each element type's count within a packed format.
pub const K_VF_OFFSET: [u32; 10] = [0, 2, 5, 6, 7, 8, 10, 14, 18, 22];
/// Mask of each element type's count within a packed format.
pub const K_VF_MASK: [u32; 10] = [3, 7, 1, 1, 1, 3, 15, 15, 15, 15];
/// Bytes per element of each element type.
pub const K_VF_ELT_SIZE: [u32; 10] = [12, 4, 4, 12, 4, 4, 4, 8, 12, 16];
/// Mask of the bits occupied by the element types that precede type `i + 1` in a vertex.
pub const K_VF_OFFSET_MASK: [u32; 10] = [0, 0x3, 0x1f, 0x3f, 0x7f, 0xff, 0x3ff, 0x3fff, 0x3ffff, 0x3fffff];

const PACKED: u32 = 0x8000_0000;

/// Packed formats (bit 31 set) pass through, named formats map to their packed form, anything else is 0.
pub fn pack_standard_vertex_format(format: u32) -> u32 {
    if format & PACKED != 0 {
        return format;
    }
    match format {
        32 => 0x8000_0001,
        33 => 0x8000_0041,
        1 => 0x8000_0101,
        2 => 0x8000_4001,
        3 => 0x8000_8001,
        10 => 0x8000_4101,
        11 => 0x8000_8101,
        34 => 0x8000_0141,
        35 => 0x8000_4041,
        36 => 0x8000_8041,
        37 => 0x8000_4141,
        38 => 0x8000_8141,
        _ => 0,
    }
}

/// Counts each element type in the list and packs the counts into a format value, without masking the counts.
pub fn make_standard_vertex_format(elements: &[u32]) -> u32 {
    let mut counts = [0u32; 10];
    for &e in elements {
        counts[e as usize] = counts[e as usize].wrapping_add(1);
    }
    let mut f = 0u32;
    for (i, &c) in counts.iter().enumerate() {
        f |= c << K_VF_OFFSET[i];
    }
    f | PACKED
}

/// Named formats return their constant. Packed formats sum the element sizes, but only look at element types 1, 2, 3 (normal), 4 and the 3/4-component texture coordinates when one of the low four bits is set.
pub fn standard_vf_stride(format: u32) -> i32 {
    match format {
        36 => return 40,
        34 | 3 => return 28,
        33 | 10 => return 24,
        35 | 11 => return 32,
        37 => return 36,
        38 => return 44,
        32 => return 12,
        1 => return 16,
        2 => return 20,
        _ => {}
    }
    let f = pack_standard_vertex_format(format);
    let mut s = (f & 3) * 12 + ((f >> 6) & 0xc) + ((f >> 8) & 0x3c) + ((f >> 11) & 0x78);
    if f.trailing_zeros() >= 4 {
        return s.cast_signed();
    }
    let e12 = (f & 0x1c) + ((f >> 3) & 4);
    let normal = if (f >> 6) & 1 != 0 { 12 } else { 0 };
    let e4 = (f >> 5) & 4;
    let t3 = ((f >> 18) & 0xf) * 12;
    let t4 = (f >> 18) & 0xf0;
    s += t4 + e4 + e12 + normal + t3;
    s.cast_signed()
}

/// Byte offset of the `index`-th element of type `element`.
pub fn standard_vf_element_offset(format: u32, element: u32, index: u32) -> i32 {
    let f = pack_standard_vertex_format(format);
    let mut off = index.wrapping_mul(K_VF_ELT_SIZE[element as usize]).cast_signed();
    if element.cast_signed() > 0 {
        off = off.wrapping_add(standard_vf_stride((K_VF_OFFSET_MASK[element as usize - 1] | PACKED) & f));
    }
    off
}

pub fn standard_vf_num_elements(format: u32, element: u32) -> i32 {
    let f = pack_standard_vertex_format(format);
    (K_VF_MASK[element as usize] & (f >> K_VF_OFFSET[element as usize])).cast_signed()
}

/// Copies element `index` of type `element` from each of `count` interleaved vertices into a tightly packed array.
pub fn extract_elements(count: u32, src: &[u8], dst: &mut [u8], format: u32, element: u32, index: u32) {
    let stride = standard_vf_stride(format).wrap::<usize>();
    let off = standard_vf_element_offset(format, element, index).wrap::<usize>();
    let size = K_VF_ELT_SIZE[element as usize] as usize;
    for i in 0..count as usize {
        let s = off + i * stride;
        dst[i * size..(i + 1) * size].copy_from_slice(&src[s..s + size]);
    }
}
