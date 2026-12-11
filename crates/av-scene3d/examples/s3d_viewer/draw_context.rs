//! Stand-in for the game's draw context, which lives outside this crate. The viewer uses it to draw a model with the camera matrices and material render state.
//! Implemented: camera setup and modelview reset; render-state packing; applying a packed state to the driver; applying a material's packed state, colour and alpha multipliers, and per-layer texture binding; the packed-state part of setting the default render state.
//! Not implemented (the driver keeps its own defaults): texture-stage setup (coordinates, wrap modes, filtering, combiner, env mode, texture transforms, per-stage records and the stage loop of the default setup), the instance transform (the model sits at the origin, so the modelview is just the camera), lighting, shading and fog.

use av_scene3d::camera::Camera;
use av_scene3d::material::Material;
use framework::cast::*;
use graphic::wgpu_driver::gdriver::state;

/// The `GDriverInterface` calls made here, with their vtable offsets.
pub trait StateDriver {
    /// Sets the colour mask to the given boolean.
    fn color_mask(&self, enable: bool);
    /// Sets the depth comparison function, using the test function enum.
    fn depth_func(&self, func: u32);
    /// Sets the depth mask to the given boolean.
    fn depth_mask(&self, enable: bool);
    /// Sets the source and destination blend factors.
    fn blend_func(&self, src: u32, dst: u32);
    /// Sets the alpha test function and its reference value.
    fn alpha_func(&self, func: u32, reference: f32);
    /// Sets the texture environment mode for the given target and parameter.
    fn tex_env_mode(&self, target: u32, pname: u32, mode: u32);
    /// Sets the colour multiplier from red, green and blue values.
    fn color_multiplier(&self, r: f32, g: f32, b: f32);
    /// Sets the alpha multiplier.
    fn alpha_multiplier(&self, a: f32);
    /// Sets the matrix target that later matrix calls apply to.
    fn matrix_mode(&self, target: u32);
    /// Loads a 16-element matrix.
    fn load_matrix(&self, m: &[f32; 16]);
    /// Enables a driver state.
    fn enable(&self, state: u32);
    /// Disables a driver state.
    fn disable(&self, state: u32);
    /// Selects the texture stage.
    fn tex_stage(&self, stage: u32);
    /// Binds a texture to a stage.
    fn set_texture(&self, texture: u32, stage: u32);
}

/// The packed render state: the state word and the mask of the fields it
/// sets. State bits: 0 colour mask, 1 depth mask, 2 depth test, 3 alpha
/// test, 4 blend, 5 texture on stage 0, 6 cull face, 7..9 depth function, 10..12
/// alpha function, 13..16 blend source, 17..20 blend destination, 21..24 alpha
/// reference in fifteenths, 25..27 stage 0 env mode, 28 texture on stage 1, 29..31
/// stage 1 env mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedRenderState {
    pub state: u32,
    pub mask: u32,
}

impl PackedRenderState {
    /// `PackRenderState(bool, bool, bool, bool, bool, int, bool, int, int, int, int,
    /// float, int, int)`. An argument of -1 (-1.0 for the alpha reference) leaves
    /// its field out of the mask.
    #[allow(clippy::too_many_arguments)]
    pub fn pack(
        color_mask: bool,
        depth_mask: bool,
        depth_test: bool,
        alpha_test: bool,
        blend: bool,
        textures: i32,
        cull_face: bool,
        depth_func: i32,
        blend_src: i32,
        blend_dst: i32,
        alpha_func: i32,
        alpha_ref: f32,
        env0: i32,
        env1: i32,
    ) -> Self {
        let mut mask = u32::MAX;
        let mut s = u32::from(color_mask);
        if depth_mask {
            s += 2;
        }
        if depth_test {
            s |= 4;
        }
        if alpha_test {
            s |= 8;
        }
        s = if blend { s | 0x10 } else { s & !0x10 };
        // Signed comparison: the texture count is greater than one.
        s = if textures > 1 {
            s | 0x1000_0020
        } else {
            (if textures == 0 { s & 0xEFFF_FFDF } else { s | 0x20 }) & 0xEFFF_FFFF
        };
        s = if cull_face { s | 0x40 } else { s & !0x40 };
        if depth_func == -1 {
            mask &= 0xFFFF_FC7F;
        } else {
            s = (s & 0xFFFF_FC7F) | ((depth_func.cast_unsigned() & 7) << 7);
        }
        if blend_src == -1 {
            mask &= 0xFFFE_1FFF;
        } else {
            s = (s & 0xFFFE_1FFF) | ((blend_src.cast_unsigned() & 0xF) << 13);
        }
        if blend_dst == -1 {
            mask &= 0xFFE1_FFFF;
        } else {
            s = (s & 0xFFE1_FFFF) | ((blend_dst.cast_unsigned() & 0xF) << 17);
        }
        if alpha_func == -1 {
            mask &= 0xFFFF_E3FF;
        } else {
            s = (s & 0xFFFF_E3FF) | ((alpha_func.cast_unsigned() & 7) << 10);
        }
        if alpha_ref == -1.0 {
            mask &= 0xFE1F_FFFF;
        } else {
            // Adds 1.5·2^23 to `alpha_ref * 15.0` in single precision, so the low mantissa bits hold `alpha_ref * 15` rounded to nearest.
            let q = (alpha_ref * 15.0 + 12_582_912.0).to_bits() & 0xF;
            s = (s & 0xFE1F_FFFF) | (q << 21);
        }
        if env0 == -1 {
            mask &= 0xF1FF_FFFF;
        } else {
            s = (s & 0xF1FF_FFFF) | ((env0.cast_unsigned() & 7) << 25);
        }
        if env1 == -1 {
            mask &= 0x1FFF_FFFF;
        } else {
            s = (s & 0x1FFF_FFFF) | ((env1.cast_unsigned()) << 29);
        }
        PackedRenderState { state: s, mask }
    }
}

/// Draw attributes: a flags byte and a fade value, which the material render-state setup reads. A new model instance starts with flags 0 and alpha 1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawAttributes {
    pub flags: u8,
    pub alpha: f32,
}

impl Default for DrawAttributes {
    /// The initial values of a new model instance.
    fn default() -> Self {
        Self { flags: 0, alpha: 1.0 }
    }
}

/// The render properties the state code reads, stored as bytes in a block the
/// context points to. The viewer leaves them 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawProperties {
    /// Nonzero keeps blending off.
    pub b1f8: u8,
    /// Nonzero keeps the alpha test off.
    pub b238: u8,
    /// Nonzero drives the second texture stage.
    pub b2f8: u8,
}

/// Alpha reference step: 1/15.
const ALPHA_REF_STEP: f32 = f32::from_bits(0x3D88_8889);
/// Byte-to-unit scale: 1/255 as a double.
const BYTE_TO_UNIT: f64 = f64::from_bits(0x3F70_1010_1010_1010);

/// The render-state cache and the modelview flag of `DrawContext`.
#[derive(Clone, Debug)]
pub struct DrawContext {
    /// The state last sent to the driver; zero from the constructor.
    pub cache: u32,
    /// The default state that initialisation packs.
    pub default_state: PackedRenderState,
    /// The modelview holds the camera's view transform.
    pub model_view_set: bool,
    pub props: DrawProperties,
}

impl Default for DrawContext {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawContext {
    pub fn new() -> Self {
        DrawContext {
            cache: 0,
            default_state: PackedRenderState::pack(true, true, true, false, false, 0, false, 3, 4, 5, 1, 0.5, 1, 1),
            model_view_set: false,
            props: DrawProperties::default(),
        }
    }

    /// `SetCamera(Camera*)`: the camera's projection, transposed, into the
    /// PROJECTION matrix, then the view transform into the MODELVIEW.
    pub fn set_camera(&mut self, d: &dyn StateDriver, camera: &mut Camera) {
        let p = *camera.projection_matrix();
        // Element (i, j) of the copy is element (j, i) of the camera matrix, so the matrix is transposed.
        let mut t = [0.0f32; 16];
        for i in 0..4 {
            for j in 0..4 {
                t[4 * i + j] = p[4 * j + i];
            }
        }
        d.matrix_mode(1);
        d.load_matrix(&t);
        d.matrix_mode(0);
        self.model_view_set = false;
        self.reset_model_view_transform(d, camera);
    }

    /// `ResetModelViewTransform()`: the camera's `ViewXform` as a column-major
    /// matrix (the rotation rows become columns, times the scale when the
    /// transform has one), loaded into the current (MODELVIEW) matrix.
    pub fn reset_model_view_transform(&mut self, d: &dyn StateDriver, camera: &mut Camera) {
        if self.model_view_set {
            return;
        }
        let v = *camera.view_xform();
        let r = v.rot;
        let mut c = [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]];
        if v.flags & 2 != 0 {
            for x in &mut c {
                *x *= v.scale;
            }
        }
        let m = [
            c[0], c[1], c[2], 0.0, c[3], c[4], c[5], 0.0, c[6], c[7], c[8], 0.0, v.trans[0], v.trans[1], v.trans[2],
            1.0,
        ];
        d.load_matrix(&m);
        self.model_view_set = true;
    }

    /// Packed-state part of setting the default render state: the cache is set to the complement of the default state, so every field of the default is sent to the driver.
    pub fn set_default_render_state_unilaterally(&mut self, d: &dyn StateDriver) {
        self.cache = !self.default_state.state;
        let p = self.default_state;
        self.set_render_state(d, p);
    }

    /// `SetRenderState(const PackedRenderStateBits&)`: sends the fields of the mask
    /// that differ from the cache.
    pub fn set_render_state(&mut self, d: &dyn StateDriver, p: PackedRenderState) {
        let changed = (p.state ^ self.cache) & p.mask;
        if changed != 0 {
            self.cache = (self.cache & !p.mask) | p.state;
            let s = self.cache;
            d.tex_stage(0);
            if changed & 1 != 0 {
                d.color_mask(s & 1 != 0);
            }
            if changed & 2 != 0 {
                d.depth_mask(s & 2 != 0);
            }
            if changed & 4 != 0 {
                toggle(d, state::DEPTH_TEST, s & 4 != 0);
            }
            if changed & 8 != 0 {
                toggle(d, state::ALPHA_TEST, s & 8 != 0 && self.props.b238 == 0);
            }
            if changed & 0x10 != 0 {
                toggle(d, state::BLEND, s & 0x10 != 0 && self.props.b1f8 == 0);
            }
            if changed & 0x20 != 0 {
                toggle(d, state::TEXTURE_2D, s & 0x20 != 0);
            }
            if changed & 0x40 != 0 {
                toggle(d, state::CULL_FACE, s & 0x40 != 0);
            }
            if changed & 0x380 != 0 {
                d.depth_func((s >> 7) & 7);
            }
            if changed & 0x01E0_1C00 != 0 {
                d.alpha_func((s >> 10) & 7, ((s >> 21) & 0xF).to_f32_lossy() * ALPHA_REF_STEP);
            }
            if changed & 0x001F_E000 != 0 {
                d.blend_func((s >> 13) & 0xF, (s >> 17) & 0xF);
            }
            if changed & 0x0E00_0000 != 0 {
                d.tex_env_mode(0, 0, (s >> 25) & 7);
            }
            if changed >= 0x1000_0000 && self.props.b2f8 != 0 {
                d.tex_stage(1);
                if changed & 0x1000_0000 != 0 {
                    toggle(d, state::TEXTURE_2D, s & 0x1000_0000 != 0);
                }
                if changed >= 0x2000_0000 {
                    d.tex_env_mode(0, 0, s >> 29);
                }
                d.tex_stage(0);
            }
        }
        // Texture wrap modes (3, 3, 0), filtering (1, 7, 0) and clearing of both texture transforms follow here. They are not implemented, so the driver keeps its defaults.
    }

    /// `SetRenderState(const Material&, DrawAttributeWords*)`.
    ///
    /// A layer without a binding is skipped (the original dereferences it), and at
    /// most the two layers of `Material` are walked (the original reads past the
    /// 80-byte material for a larger count).
    pub fn set_render_state_material(&mut self, d: &dyn StateDriver, m: &Material, a: DrawAttributes) {
        let af = a.flags;
        let mut depth_test = af & 0x10 == 0;
        let mut alpha_ref = (f64::from(m.b8) * BYTE_TO_UNIT).to_f32_lossy();
        let fade;
        if af & 8 == 0 {
            fade = af & 2 != 0;
            if fade && a.alpha < 1.0 {
                alpha_ref *= a.alpha;
                d.alpha_multiplier(a.alpha);
            }
        } else {
            d.color_multiplier(a.alpha, a.alpha, a.alpha);
            fade = false;
        }
        let flags = u32::from(m.flags);
        let mut depth_mask = false;
        if af & 0x30 == 0 {
            depth_mask = flags & 0x80 != 0;
            depth_test = flags & 2 != 0;
        }
        let blend = flags & 0x10 != 0 || fade;
        let (src, dst) = if fade { (4, 5) } else { (i32::from(m.b9), i32::from(m.ba)) };
        let depth_func = if af & 0x20 != 0 { 4 } else { i32::from(m.b6) };
        let n = i32::from(m.layer_count);
        let (env0, env1) = match n {
            0 => (-1, -1),
            1 => (i32::from(m.layers[0].b14), -1),
            _ => (i32::from(m.layers[0].b14), i32::from(m.layers[1].b14)),
        };
        let p = PackedRenderState::pack(
            flags & 0x100 != 0,
            depth_mask,
            depth_test,
            flags & 1 != 0,
            blend,
            n,
            flags & 8 != 0,
            depth_func,
            src,
            dst,
            i32::from(m.b7),
            alpha_ref,
            env0,
            env1,
        );
        self.set_render_state(d, p);
        if flags & 0x20 == 0 {
            return;
        }
        for (i, layer) in m.layers.iter().take(n.wrap::<usize>()).enumerate() {
            let Some(b) = &layer.binding else { continue };
            if i == 0 || self.props.b2f8 != 0 {
                d.set_texture(b.texture(0), i.trunc::<u32>());
            }
            // Per-stage texture setup (stage record, coordinates, wrap, filtering, combiner, env mode and transform) is not implemented here.
        }
    }
}

fn toggle(d: &dyn StateDriver, s: u32, on: bool) {
    if on { d.enable(s) } else { d.disable(s) }
}
