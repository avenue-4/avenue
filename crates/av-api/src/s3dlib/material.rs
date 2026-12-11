//! `Material` (Material.h; `tools/sc4skel.py Material`), moved from
//! `av_scene3d::material` (which re-exports it): `MaterialManager`, `MeshAndMaterialInterface`
//! and `ResModelInterface::GetModelFrame` take it by type. `CreateMaterial` stays in av_scene3d.

use super::texture_binding::TextureBindingRef;

/// One layer of `Material` (32 bytes, starting at byte 16 of the material).
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialLayer {
    /// Texture instance ID.
    pub texture_id: u32,
    /// Texture binding, filled in lazily when the model frame is fetched.
    pub binding: Option<TextureBindingRef>,
    /// Wrap S, wrap T, mag/min filter bytes (constructor `0x01010303`:
    /// bytes `03 03 01 01`).
    pub bytes: [u8; 4],
    /// 1 from the constructor; `CreateMaterial` writes 0xFF into the layers
    /// past the count (up to layer 1).
    pub b14: u8,
    /// 0 (constructor and `CreateMaterial`).
    pub b15: u8,
    /// 0 (constructor).
    pub b16: u8,
    /// 1.0 (constructor).
    pub scale: f32,
}

impl Default for MaterialLayer {
    /// Defaults are initialised for each layer.
    fn default() -> Self {
        Self { texture_id: 0, binding: None, bytes: [3, 3, 1, 1], b14: 1, b15: 0, b16: 0, scale: 1.0 }
    }
}

/// `Material` (80 bytes). The bytes the constructor and `CreateMaterial` leave
/// uninitialised (one byte at offset 1, bytes 12 to 15, and per layer bytes 4 to 7, byte 23,
/// and bytes 28 to 31) are not modelled. The reference count is handled by Rust.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// 1 once created; `GetModelFrame` writes 0 for a mesh without material.
    pub valid: u8,
    /// `res.flags | 0x180` (16 bits).
    pub flags: u16,
    /// Header bytes come from the resource: 0x06 `res.b5`, 0x07 `res.b4`, 0x08 high byte of `res.w8`, 0x09 `res.b6`, 0x0A `res.b7`.
    pub b6: u8,
    pub b7: u8,
    pub b8: u8,
    pub b9: u8,
    pub ba: u8,
    /// Layer count (low byte of `res.layer_count`).
    pub layer_count: u8,
    pub layers: [MaterialLayer; 2],
}

impl Default for Material {
    /// Only the ref count and layers are set; header bytes are left as allocated, which is zero.
    fn default() -> Self {
        Self { valid: 0, flags: 0, b6: 0, b7: 0, b8: 0, b9: 0, ba: 0, layer_count: 0, layers: Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Layer defaults are `03 03 01 01`, b14 1, f18 1.0.
    #[test]
    fn default_layers_match_constructor() {
        let m = Material::default();
        assert_eq!(m.valid, 0);
        assert_eq!(m.layer_count, 0);
        for l in &m.layers {
            assert_eq!(l.texture_id, 0);
            assert!(l.binding.is_none());
            assert_eq!(l.bytes, [3, 3, 1, 1]);
            assert_eq!((l.b14, l.b15, l.b16, l.scale), (1, 0, 0, 1.0));
        }
    }

    #[test]
    fn layer_holds_a_binding_reference() {
        let b = TextureBindingRef::standalone(vec![42]);
        let mut m = Material::default();
        m.layers[1].binding = Some(b.clone());
        assert_eq!(b.ref_count(), 2);
        let c = m.clone();
        assert_eq!(b.ref_count(), 3);
        assert_eq!(c, m);
        drop(m);
        drop(c);
        assert_eq!(b.ref_count(), 1);
    }
}
