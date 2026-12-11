//! The material manager is a system service with ID `0x1AC0E11B`. Its only real method is creating materials. The other variant and instance methods are stubs that return 0, and the stats string reports "Nothing to report".
//! Creating a material does not touch manager state, so it is a plain function here. Records are read without a manager lookup, so there is no missing-service failure mode.

/// System service ID of `MaterialManager`.
use framework::cast::*;
pub const SERVICE_ID_MATERIAL_MANAGER: u32 = 0x1AC0_E11B;
/// IID of `MaterialManager`.
pub const IID_IS3D_MATERIAL_MANAGER: u32 = 0xFAC0_E21A;

/// One texture layer of a material record, as read from the file.
/// The name string and the two u16 values are read but not copied into the material. The name is kept
/// only on the record (see [`ResModel`]), and the two words are dropped after reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResMaterialLayer {
    /// Texture instance ID (FSH `0x7AB50E44`).
    pub texture_id: u32,
    /// Two words of the file (animation rate/mode in the format notes), not used by
    /// `CreateMaterial`.
    pub w30: u16,
    pub w32: u16,
    /// Wrap S, wrap T and (version 1.5+) two filter bytes; zero below 1.5.
    pub bytes: [u8; 4],
}

/// `ResMaterial`, the MATS record before `CreateMaterial` (the 0x88-byte local
/// of `SerialRead` at `-0x248(%rbp)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResMaterial {
    /// Flags (`u32` in the file; `CreateMaterial` keeps the low 16 bits).
    pub flags: u32,
    pub b4: u8,
    pub b5: u8,
    pub b6: u8,
    pub b7: u8,
    /// `u16` (the alpha threshold in the format notes); `CreateMaterial` copies
    /// only its high byte.
    pub w8: u16,
    /// `u32`, not copied.
    pub dw_c: u32,
    /// Layer count (forced to 0 when the last layer's texture ID is 0).
    pub layer_count: u32,
    /// 0x18 + 56·i.
    pub layers: [ResMaterialLayer; 2],
}

// `Material` and its layers live in av_iface (the interfaces take them by type);
// re-exported here.
pub use av_iface::s3dlib::material::{Material, MaterialLayer};

/// Creating a material always succeeds.
/// A record with more than two layers would overrun the 80-byte material if copied in full, since the copy runs `layer_count` times over 32-byte layers. Only the two existing layers are copied, and the count byte is kept.
pub fn create_material(res: &ResMaterial) -> Material {
    let n = res.layer_count;
    let mut m = Material {
        flags: (res.flags.trunc::<u16>()) | 0x180,
        b7: res.b4,
        b8: (res.w8 >> 8) as u8,
        b6: res.b5,
        b9: res.b6,
        ba: res.b7,
        layer_count: n.trunc::<u8>(),
        ..Material::default()
    };
    for i in 0..(n as usize).min(2) {
        let src = &res.layers[i];
        let dst = &mut m.layers[i];
        dst.bytes = src.bytes;
        dst.b15 = 0;
        dst.texture_id = src.texture_id;
    }
    // When `count <= 1`, the layers from `count` down to 1 get 0xFF.
    // The loop runs from `count - 1` down to 0, treated as a signed count.
    if (n.cast_signed()) <= 1 {
        let mut i = n.cast_signed();
        while i <= 1 {
            if i >= 0 {
                m.layers[i.wrap::<usize>()].b14 = 0xFF;
            }
            i += 1;
        }
    }
    m.valid = 1;
    m
}
