//! Highlight of the selected terrain cells: untextured quads (coloured by highlight colour type)
//! and textured quads (texture key, rotation, mirror, colour and combiner).
//! Both are kept in maps keyed by `z * vertex_count_x + x`, iterated in libc++ order
//! ([`framework::libcxx::UnorderedMap`]).
//! Differences from the original game:
//! - Unlike the original game, the draw context is not yet ported: calls go through the trait
//!   [`SelectionDrawContext`], which the draw context will implement.
//! - Unlike the original game, there is no render-state library dependency: [`PackedRenderState`]
//!   mirrors its layout, and the states [`init_render_state`] packs are the constants that
//!   packing yields for those arguments.
//! - The view-object base methods (interface queries, reference counting) belong to another module;
//!   only this class's own methods are here.

use std::rc::Rc;
use std::sync::Mutex;

use av_iface::{
    GridPoint, GridRect, PersistResourceKey, TerrainInterface, TextureBindingFactoryInterface, TextureBindingRef,
};
use framework::libcxx::UnorderedMap;
use graphic::simgl::driver::GDCombiner;

use crate::terrain_view3_d::{POINTS, ViewPoint, WATER_POINTS};
use av_api::services::ctx;
use framework::cast::*;

/// Service ID do TextureBindingFactoryInterface (`SysServPtr<..., 4206944793, 448848154>`, Init).
pub const SID_TEXTURE_BINDING_FACTORY: u32 = 0x1ac0_e11a;
/// IID of the TextureBindingFactoryInterface (the same SysServPtr).
pub const IID_TEXTURE_BINDING_FACTORY: u32 = 0xfac0_e219;

/// Index of the bool kPreferOpaque in the render properties (`f18[2168]` = 33 * 0x40 + 0x38).
const RP_PREFER_OPAQUE: u32 = 33;
/// Index of the no-add-signed boolean flag: 29 * 0x40 + 0x38 = 1912.
const RP_NO_ADD_SIGNED: u32 = 29;

/// U texture coordinates of the four corners, used when assigning texture coordinates.
const K_TEXTURE_U: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// V texture coordinates of the four corners, used when assigning texture coordinates.
const K_TEXTURE_V: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
/// Triangle indices for a normal (unflipped) quad, shared by textured and untextured selection drawing.
pub const INDICES_NORMAL: [u16; 6] = [0, 3, 2, 0, 2, 1];
/// Triangle indices for a mirrored (flipped) quad, shared by textured and untextured selection drawing.
pub const INDICES_FLIPPED: [u16; 6] = [0, 3, 1, 1, 3, 2];
/// Alpha values for the untextured highlight; the last one is fully opaque.
const K_HILIGHT_ALPHA: [f32; 5] = [0.5, 0.5, 0.5, 0.5, 1.0];
/// Highlight RGB colours for the untextured selection, one per highlight colour type.
const K_HILIGHT_COLOR: [[f32; 3]; 5] =
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
/// Additive colour offsets (4-component vectors) per highlight colour type.
const K_ADD_ON_COLOR: [[f32; 4]; 5] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
    [f32::from_bits(0x3ecc_cccd), f32::from_bits(0x3e99_999a), 0.0, 1.0],
    [0.0, 0.0, 0.0, 1.0],
];
/// `kColorWhite` (cópia local do header, `_ZN4nL11kColorWhiteE_3`).
const K_COLOR_WHITE: [f32; 3] = [1.0, 1.0, 1.0];
/// 1/255, the scale from byte values to the 0..1 range used by `set_transparency`.
const INV_255: f32 = f32::from_bits(0x3b80_8081);
/// Tolerance used when comparing colours.
const COLOR_EPS: f32 = f32::from_bits(0x38d1_b717);

/// `PackedRenderStateBits` (8 B: state, mask). Mirror of `av_scene3d::packed_render_state`,
/// which is not a dependency of avenue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PackedRenderState {
    pub state: u32,
    pub mask: u32,
}

/// `sVF_V3F` (12 B).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VertexV3F {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// `sVF_V3F_T2F` (20 B).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VertexV3FT2F {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub u: f32,
    pub v: f32,
}

/// Color as bytes R, G, B, A, used by `DrawUntexturedSelections`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VertexV3FC4UB {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rgba: [u8; 4],
}

/// Textured selection record, 0x24 bytes; the byte at offset 0xf is padding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct TexturedSelectionInfo {
    /// A persistent resource key: type, group and instance.
    pub key: [u32; 3],
    /// Index into `kTextureU`/`kTextureV`.
    pub rotation: u8,
    /// Mirror flag.
    pub flip: u8,
    /// Alpha, applied as transparency after dividing by 255.
    pub alpha: u8,
    /// Texture color as a four-component vector.
    pub color: [f32; 4],
    /// Combiner operation, the first byte of the textured combiner.
    pub op: u32,
}

/// Untextured selection record (4 bytes) holding the highlight colour type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct UntexturedSelectionInfo {
    pub color_type: u32,
}

/// The calls of `DrawContext` (`App`, outside this round) that this class makes. The port of
/// `DrawContext` implements this; the addresses are the original's.
pub trait SelectionDrawContext {
    /// Current depth offset, read directly by Update.
    fn depth_offset(&self) -> i32;
    /// Flag byte read directly by `DrawTexturedSelections` before the texture color is set.
    fn tex_color_enabled(&self) -> bool;
    /// `DrawContext::SetDepthOffset(int)`.
    fn set_depth_offset(&mut self, v: i32);
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self);
    /// Applies the given packed render state.
    fn set_render_state(&mut self, rs: &PackedRenderState);
    /// Sets the global transparency (alpha) factor.
    fn set_transparency(&mut self, alpha: f32);
    /// Restores the default transparency.
    fn reset_transparency(&mut self);
    /// `DrawContext::SetSelfLitShade(Vector3` const&).
    fn set_self_lit_shade(&mut self, c: &[f32; 3]);
    /// `DrawContext::ResetShade()`.
    fn reset_shade(&mut self);
    /// The integer that the textured selection drawing passes to `set_texture`: `**binding` (the
    /// first
    /// u32 of the texture record of the `TextureBindingRef`; the concrete type comes from av_scene3d).
    fn binding_texture(&self, binding: &TextureBindingRef) -> i32;
    /// Binds a texture to the given stage.
    fn set_texture(&mut self, texture: i32, stage: i32);
    /// Sets the U and V wrap modes for the given texture stage.
    fn set_tex_wrap_modes(&mut self, u: i32, v: i32, stage: i32);
    /// Sets minification and magnification filtering for the given texture stage.
    fn set_tex_filtering(&mut self, min: i32, mag: i32, stage: i32);
    /// Sets the texture colour.
    fn set_tex_color(&mut self, c: &[f32; 4]);
    /// Sets the texture combiner for the given stage.
    fn set_tex_combiner(&mut self, c: &GDCombiner, stage: i32);
    /// Uploads a vertex buffer: the format, the vertex count, and the raw vertex bytes.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[u8]);
    /// Draws indexed primitives of the given type and count, using the given indices.
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16]);
}

/// Os estáticos da classe.
#[derive(Clone, Copy, Debug)]
pub struct SelectionRenderStatics {
    /// Untextured render state, first variant.
    pub untextured1: PackedRenderState,
    /// Untextured render state, second variant.
    pub untextured2: PackedRenderState,
    /// Textured render state, first variant.
    pub textured1: PackedRenderState,
    /// Textured render state, second variant.
    pub textured2: PackedRenderState,
    /// Texture combiner state, initialised from fixed bytes (see `TEXTURED_COMBINER_INIT`).
    pub textured_combiner: GDCombiner,
    /// Whether the render states have been initialised.
    pub render_state_inited: bool,
    /// Whether opaque rendering is preferred.
    pub prefer_opaque: bool,
}

const PRS0: PackedRenderState = PackedRenderState { state: 0, mask: 0 };

/// Initial bytes of the textured combiner.
pub const TEXTURED_COMBINER_INIT: [u8; 12] = [0x01, 0x00, 0x03, 0x01, 0x01, 0x00, 0x03, 0x01, 0, 0, 0, 0];

/// The statics of the selected terrain area (sequential: only the render thread uses them).
pub static RENDER_STATICS: Mutex<SelectionRenderStatics> = Mutex::new(SelectionRenderStatics {
    untextured1: PRS0,
    untextured2: PRS0,
    textured1: PRS0,
    textured2: PRS0,
    textured_combiner: GDCombiner { bytes: TEXTURED_COMBINER_INIT },
    render_state_inited: false,
    prefer_opaque: false,
});

fn statics() -> std::sync::MutexGuard<'static, SelectionRenderStatics> {
    RENDER_STATICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Reads the boolean property `id` from the render properties. Unlike the original game,
/// which dereferences null when there are no properties, this returns false.
fn render_bool(id: u32) -> bool {
    ctx().try_render_properties().is_some_and(|p| p.bool_value(id))
}

/// Altura do vértice `i`: `sWaterPoints[i].y > sPoints[i].y ? água : terra` (ucomiss: NaN dá terra).
fn point_height(land: &[ViewPoint], water: &[ViewPoint], i: i64) -> f32 {
    let i = usize::try_from(i).expect("negative vertex index");
    let (w, l) = (water[i].y, land[i].y);
    if w > l { w } else { l }
}

/// Bytes de `n` floats em ordem little-endian (a memória do original).
fn push_f32s(out: &mut Vec<u8>, fs: &[f32]) {
    for f in fs {
        out.extend_from_slice(&f.to_le_bytes());
    }
}

/// Converts a colour component to a byte: adds 49152.0 to the float, reads its bits, subtracts 0x47400000, then applies v - (v >> 8).
fn unit_to_byte(c: f32) -> u8 {
    let v = (c + 49152.0f32).to_bits().wrapping_add(0xb8c0_0000);
    v.wrapping_sub(v >> 8).trunc::<u8>()
}

/// Selected terrain area: the two selection maps plus a counted handle.
/// Dropping it frees both maps and the counted handle.
pub struct SelectedTerrainArea {
    /// The four vertices of the untextured quad.
    pub untextured_quad: [VertexV3F; 4],
    /// The four vertices of the textured quad.
    pub textured_quad: [VertexV3FT2F; 4],
    /// A map from unsigned integer keys to textured selection info.
    pub textured: UnorderedMap<u32, TexturedSelectionInfo>,
    /// A map from unsigned integer keys to untextured selection info.
    pub untextured: UnorderedMap<u32, UntexturedSelectionInfo>,
    /// The terrain, held through a reference-counted pointer.
    pub terrain: Option<Rc<dyn TerrainInterface>>,
    /// Number of cells along x.
    pub cell_count_x: i32,
    /// Number of cells along z.
    pub cell_count_z: i32,
    /// Vertices per row (cells + 1); the unsigned divisor of the keys.
    pub vertex_count_x: u32,
    /// A factory that creates texture bindings.
    pub texture_binding_factory: Option<Rc<dyn TextureBindingFactoryInterface>>,
}

impl Default for SelectedTerrainArea {
    fn default() -> Self {
        Self::new()
    }
}

impl SelectedTerrainArea {
    /// Creates an empty area: both maps start empty with a maximum load factor of 1.0, and the terrain and factory handles are null.
    pub fn new() -> Self {
        Self {
            untextured_quad: [VertexV3F::default(); 4],
            textured_quad: [VertexV3FT2F::default(); 4],
            textured: UnorderedMap::new(),
            untextured: UnorderedMap::new(),
            terrain: None,
            cell_count_x: 0,
            cell_count_z: 0,
            vertex_count_x: 0,
            texture_binding_factory: None,
        }
    }

    /// Adds a textured selection for the cell at (x, z): removes it from the untextured selections and stores the info in the textured ones.
    pub fn add_textured_selection(&mut self, x: i32, z: i32, info: &TexturedSelectionInfo) {
        let key = z.wrapping_mul(self.vertex_count_x.cast_signed()).wrapping_add(x).cast_unsigned();
        self.untextured.remove(&key);
        *self.textured.get_or_insert_with(key, TexturedSelectionInfo::default) = *info;
    }

    /// Writes the four vertices' texture coordinates from the info's rotation.
    /// Unlike the original game, the first index is not masked with `& 3`, so a rotation
    /// of 4 or more panics here.
    pub fn assign_texture_coordinates(verts: &mut [VertexV3FT2F; 4], info: &TexturedSelectionInfo) {
        let r = info.rotation as usize;
        let (u0, first_v) = (K_TEXTURE_U[r], K_TEXTURE_V[r]);
        verts[0].u = u0;
        verts[0].v = first_v;
        let r1 = (r + 1) & 3;
        verts[1].u = K_TEXTURE_U[r1];
        verts[1].v = K_TEXTURE_V[r1];
        let r2 = (r + 2) & 3;
        verts[2].u = K_TEXTURE_U[r2];
        verts[2].v = K_TEXTURE_V[r2];
        let r3 = (r + 3) & 3;
        let (u3, last_v) = (K_TEXTURE_U[r3], K_TEXTURE_V[r3]);
        verts[3].u = u3;
        verts[3].v = last_v;
        if info.flip == 0 {
            return;
        }
        if info.rotation & 1 != 0 {
            verts[0].v = last_v;
            verts[3].v = first_v;
            let t = verts[1].v;
            verts[1].v = verts[2].v;
            verts[2].v = t;
        } else {
            verts[0].u = u3;
            verts[3].u = u0;
            let t = verts[1].u;
            verts[1].u = verts[2].u;
            verts[2].u = t;
        }
    }

    /// Builds the render states from fixed argument values: each state's constant is the packed result of those arguments.
    /// The render-state library is not a dependency here, so the packing is done by constants.
    pub fn init_render_state(prefer_opaque: bool) {
        let mut s = statics();
        if prefer_opaque {
            // (1,1,1,0,0, 0, 0, 3,-1,-1,-1, -1.0f, -1,-1)
            s.untextured1 = PackedRenderState { state: 0x0000_0187, mask: 0x1000_03ff };
            // (1,1,1,0,0, 0, 0, 4,-1,-1,-1, -1.0f, -1,-1)
            s.untextured2 = PackedRenderState { state: 0x0000_0207, mask: 0x1000_03ff };
            // (1,1,1,0,0, 1, 0, 3,-1,-1,-1, -1.0f, 1,-1)
            s.textured1 = PackedRenderState { state: 0x0200_01a7, mask: 0x1e00_03ff };
            // (1,1,1,0,0, 1, 0, 4,-1,-1,-1, -1.0f, 1,-1)
            s.textured2 = PackedRenderState { state: 0x0200_0227, mask: 0x1e00_03ff };
            s.textured_combiner.bytes[0..4].copy_from_slice(&0x2002_0002u32.to_le_bytes());
            s.textured_combiner.bytes[4..6].copy_from_slice(&0x300u16.to_le_bytes());
        } else {
            // (1,1,1,0,1, 0, 0, 3,4,5,-1, -1.0f, -1,-1)
            s.untextured1 = PackedRenderState { state: 0x000a_8197, mask: 0x101f_e3ff };
            // (1,1,1,0,1, 0, 0, 4,4,5,-1, -1.0f, -1,-1)
            s.untextured2 = PackedRenderState { state: 0x000a_8217, mask: 0x101f_e3ff };
            // (1,1,1,0,1, 1, 0, 3,4,5,-1, -1.0f, 1,-1)
            s.textured1 = PackedRenderState { state: 0x020a_81b7, mask: 0x1e1f_e3ff };
            // (1,1,1,0,1, 1, 0, 4,4,5,-1, -1.0f, 1,-1)
            s.textured2 = PackedRenderState { state: 0x020a_8237, mask: 0x1e1f_e3ff };
            s.textured_combiner.bytes[0..4].copy_from_slice(&0x2002_0002u32.to_le_bytes());
            s.textured_combiner.bytes[4..6].copy_from_slice(&1u16.to_le_bytes());
            s.textured_combiner.bytes[6] = 3;
        }
        s.render_state_inited = true;
        s.prefer_opaque = prefer_opaque;
    }

    /// Clears all current selections.
    pub fn clear_current_selections(&mut self) {
        self.textured.clear();
        self.untextured.clear();
        let opaque = render_bool(RP_PREFER_OPAQUE);
        if opaque == statics().prefer_opaque {
            return;
        }
        Self::init_render_state(opaque);
    }

    /// Computes the four corner vertices of the quad for cell `idx` into `out`, using the vertex count along x.
    /// Callers always pass the same field as the index.
    pub fn determine_quad_coordinates_v3f(vertex_count_x: u32, out: &mut [VertexV3F; 4], idx: i32) {
        let q = (idx.cast_unsigned()) / vertex_count_x;
        let x = ((idx.cast_unsigned()) % vertex_count_x).cast_signed().to_f32_lossy() * 16.0f32;
        let z = q.cast_signed().to_f32_lossy() * 16.0f32;
        let (i, w) = (i64::from(idx), i64::from(vertex_count_x.cast_signed()));
        let land = POINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let water = WATER_POINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        out[0] = VertexV3F { x, y: point_height(&land, &water, i), z };
        let x1 = x + 16.0f32;
        out[1] = VertexV3F { x: x1, y: point_height(&land, &water, i + 1), z };
        let z1 = z + 16.0f32;
        out[2] = VertexV3F { x: x1, y: point_height(&land, &water, i + 1 + w), z: z1 };
        out[3] = VertexV3F { x, y: point_height(&land, &water, i + w), z: z1 };
    }

    /// Writes the four corner positions of cell `idx` into `out`. Only positions are filled, with no texture coordinates.
    pub fn determine_quad_coordinates_v3f_t2f(vertex_count_x: u32, out: &mut [VertexV3FT2F; 4], idx: i32) {
        let q = (idx.cast_unsigned()) / vertex_count_x;
        let x = ((idx.cast_unsigned()) % vertex_count_x).cast_signed().to_f32_lossy() * 16.0f32;
        let z = q.cast_signed().to_f32_lossy() * 16.0f32;
        let (i, w) = (i64::from(idx), i64::from(vertex_count_x.cast_signed()));
        let land = POINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let water = WATER_POINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        out[0].x = x;
        out[0].y = point_height(&land, &water, i);
        out[0].z = z;
        out[1].x = x;
        let z1 = z + 16.0f32;
        out[1].z = z1;
        out[1].y = point_height(&land, &water, w + i);
        let x1 = x + 16.0f32;
        out[2].x = x1;
        out[2].z = z1;
        out[2].y = point_height(&land, &water, w + (i + 1));
        out[3].x = x1;
        out[3].z = z;
        out[3].y = point_height(&land, &water, i + 1);
    }

    /// Draws the textured selections. If no texture factory is available (`init` was called without the texture service), nothing is drawn.
    pub fn draw_textured_selections(&mut self, ctx: &mut dyn SelectionDrawContext) -> bool {
        if self.textured.is_empty() {
            return true;
        }
        ctx.reset_model_view_transform();
        let rs = statics().textured1;
        ctx.set_render_state(&rs);
        let entries: Vec<(u32, TexturedSelectionInfo)> = self.textured.iter().map(|(k, v)| (*k, *v)).collect();
        let mut binding: Option<Rc<TextureBindingRef>> = None;
        let (mut cached_type, mut cached_group, mut cached_instance) = (0u32, 0u32, 0u32);
        let (mut r, mut g, mut b, mut a) = (-1.0f32, -1.0f32, -1.0f32, -1.0f32);
        let mut cached_op: u32 = 0xffff_ffff;
        for (idx, info) in entries {
            Self::determine_quad_coordinates_v3f_t2f(self.vertex_count_x, &mut self.textured_quad, idx.cast_signed());
            Self::assign_texture_coordinates(&mut self.textured_quad, &info);
            ctx.set_transparency(i32::from(info.alpha).to_f32_lossy() * INV_255);
            let same = cached_type == info.key[0] && cached_group == info.key[1] && cached_instance == info.key[2];
            if !same {
                cached_instance = info.key[2];
                let key = PersistResourceKey { type_id: info.key[0], group_id: info.key[1], instance_id: info.key[2] };
                binding = self.texture_binding_factory.as_ref().and_then(|f| f.get_binding_by_key(&key));
                cached_type = info.key[0];
                cached_group = info.key[1];
                if binding.is_none() {
                    continue;
                }
            }
            let Some(bnd) = binding.as_ref() else { continue };
            let tex = ctx.binding_texture(bnd);
            ctx.set_texture(tex, 0);
            ctx.set_tex_wrap_modes(2, 2, 0);
            ctx.set_tex_filtering(1, 1, 0);
            if ctx.tex_color_enabled() {
                // `x < 0 ? -x : x` (cmpltss/xorps) e `eps > |x|` (ucomiss/jbe: NaN difere).
                let differs = |cached: f32, v: f32| {
                    let d = cached - v;
                    let ad = if d < 0.0f32 { -d } else { d };
                    !(COLOR_EPS > ad)
                };
                let c = info.color;
                if differs(r, c[0]) || differs(g, c[1]) || differs(b, c[2]) || differs(a, c[3]) {
                    b = c[2];
                    a = c[3];
                    ctx.set_tex_color(&c);
                    r = c[0];
                    g = c[1];
                }
                if cached_op != info.op {
                    let comb = {
                        let mut s = statics();
                        s.textured_combiner.bytes[0] = info.op.trunc::<u8>();
                        s.textured_combiner
                    };
                    ctx.set_tex_combiner(&comb, 0);
                    cached_op = info.op;
                }
            }
            let mut bytes = Vec::with_capacity(80);
            for v in &self.textured_quad {
                push_f32s(&mut bytes, &[v.x, v.y, v.z, v.u, v.v]);
            }
            ctx.set_vertex_buffer(2, 4, &bytes);
            let (z, x) = (idx / self.vertex_count_x, idx % self.vertex_count_x);
            let flipped = self.terrain.as_ref().expect("cSTETerrain (Init)").is_triangulation_flipped(x, z);
            ctx.draw_prims_indexed(0, 6, if flipped { &INDICES_FLIPPED } else { &INDICES_NORMAL });
        }
        drop(binding);
        ctx.reset_transparency();
        true
    }

    pub fn draw_untextured_selections(&mut self, ctx: &mut dyn SelectionDrawContext) -> bool {
        if self.untextured.is_empty() {
            return true;
        }
        ctx.set_self_lit_shade(&K_COLOR_WHITE);
        ctx.set_transparency(1.0);
        ctx.reset_model_view_transform();
        let rs = statics().untextured1;
        ctx.set_render_state(&rs);
        let entries: Vec<(u32, UntexturedSelectionInfo)> = self.untextured.iter().map(|(k, v)| (*k, *v)).collect();
        for (idx, info) in entries {
            Self::determine_quad_coordinates_v3f(self.vertex_count_x, &mut self.untextured_quad, idx.cast_signed());
            let t = info.color_type.cast_signed().wrap::<usize>();
            let mut verts = [VertexV3FC4UB::default(); 4];
            for (o, q) in verts.iter_mut().zip(self.untextured_quad.iter()) {
                o.x = q.x;
                o.y = q.y;
                o.z = q.z;
                o.rgba[3] = unit_to_byte(K_HILIGHT_ALPHA[t]);
                o.rgba[0] = unit_to_byte(K_HILIGHT_COLOR[t][0]);
                o.rgba[1] = unit_to_byte(K_HILIGHT_COLOR[t][1]);
                o.rgba[2] = unit_to_byte(K_HILIGHT_COLOR[t][2]);
            }
            let (z, x) = (idx / self.vertex_count_x, idx % self.vertex_count_x);
            let mut bytes = Vec::with_capacity(64);
            for v in &verts {
                push_f32s(&mut bytes, &[v.x, v.y, v.z]);
                bytes.extend_from_slice(&v.rgba);
            }
            ctx.set_vertex_buffer(1, 4, &bytes);
            let flipped = self.terrain.as_ref().expect("cSTETerrain (Init)").is_triangulation_flipped(x, z);
            ctx.draw_prims_indexed(0, 6, if flipped { &INDICES_FLIPPED } else { &INDICES_NORMAL });
        }
        ctx.reset_shade();
        ctx.reset_transparency();
        true
    }

    /// Without the texture service the factory is left as `None`.
    // Callers hand the terrain over by value.
    #[allow(clippy::needless_pass_by_value, reason = "1179 call sites pass the terrain by value")]
    pub fn init(&mut self, terrain: Rc<dyn TerrainInterface>) -> bool {
        let opaque = render_bool(RP_PREFER_OPAQUE);
        let (prefer, inited) = {
            let s = statics();
            (s.prefer_opaque, s.render_state_inited)
        };
        if opaque != prefer || !inited {
            Self::init_render_state(opaque);
        }
        self.terrain = Some(terrain.clone());
        self.cell_count_x = terrain.cell_count_x();
        self.cell_count_z = terrain.cell_count_z();
        self.vertex_count_x = self.cell_count_x.wrapping_add(1).cast_unsigned();
        self.texture_binding_factory = ::av_api::services::ctx().try_texture_binding_factory_service();
        true
    }

    pub fn mark_selected_cells(&mut self, cells: &[GridPoint<i32>], color: u32, clear: bool) -> bool {
        if clear {
            self.clear_current_selections();
        }
        for p in cells {
            let key = p.x.wrapping_add((self.vertex_count_x.cast_signed()).wrapping_mul(p.y)).cast_unsigned();
            self.textured.remove(&key);
            self.untextured.get_or_insert_with(key, UntexturedSelectionInfo::default).color_type = color;
        }
        true
    }

    /// Marks every cell from x1 to x2 and from y1 to y2, inclusive.
    pub fn mark_selected_rect(&mut self, rect: &GridRect<i32>, color: u32, clear: bool) -> bool {
        if clear {
            self.clear_current_selections();
        }
        let (mut y, y2) = (rect.y1, rect.y2);
        if y > y2 {
            return true;
        }
        let (x1, x2) = (rect.x1, rect.x2);
        loop {
            if x1 <= x2 {
                let mut x = x1;
                loop {
                    let key = (self.vertex_count_x.cast_signed()).wrapping_mul(y).wrapping_add(x).cast_unsigned();
                    self.textured.remove(&key);
                    self.untextured.get_or_insert_with(key, UntexturedSelectionInfo::default).color_type = color;
                    let more = x < x2;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = y < y2;
            y = y.wrapping_add(1);
            if !more {
                break;
            }
        }
        true
    }

    pub fn mark_selected_point(&mut self, p: &GridPoint<i32>, color: u32, clear: bool) -> bool {
        if clear {
            self.clear_current_selections();
        }
        let key = p.x.wrapping_add((self.vertex_count_x.cast_signed()).wrapping_mul(p.y)).cast_unsigned();
        self.textured.remove(&key);
        self.untextured.get_or_insert_with(key, UntexturedSelectionInfo::default).color_type = color;
        true
    }

    /// Uses the `kfAddOnColor` colour with alpha 1.0 and combiner 2.
    #[allow(clippy::too_many_arguments)]
    pub fn mark_selected_textured(
        &mut self,
        p: &GridPoint<i32>,
        key: &PersistResourceKey,
        rotation: u8,
        flip: bool,
        color: u32,
        alpha: u8,
        clear: bool,
    ) -> bool {
        if clear {
            self.clear_current_selections();
        }
        let c = K_ADD_ON_COLOR[color as usize];
        let info = TexturedSelectionInfo {
            key: [key.type_id, key.group_id, key.instance_id],
            rotation,
            flip: u8::from(flip),
            alpha,
            color: [c[0], c[1], c[2], 1.0],
            op: 2,
        };
        self.add_textured_selection(p.x, p.y, &info);
        true
    }

    /// The colour is packed as 0xRRGGBBAA: r, g and b are divided by 255, and the low byte is alpha. Operation 3 with `kNoAddSigned` becomes operation 1 with alpha 0.5.
    #[allow(clippy::too_many_arguments)]
    pub fn mark_selected_textured_combiner(
        &mut self,
        p: &GridPoint<i32>,
        key: &PersistResourceKey,
        rotation: u8,
        flip: bool,
        rgba: u32,
        op: u32,
        clear: bool,
    ) -> bool {
        if clear {
            self.clear_current_selections();
        }
        let mut info = TexturedSelectionInfo {
            key: [key.type_id, key.group_id, key.instance_id],
            rotation,
            flip: u8::from(flip),
            alpha: rgba.trunc::<u8>(),
            color: [
                (rgba >> 24).cast_signed().to_f32_lossy() / 255.0f32,
                i32::from((rgba >> 16).trunc::<u8>()).to_f32_lossy() / 255.0f32,
                i32::from((rgba >> 8).trunc::<u8>()).to_f32_lossy() / 255.0f32,
                1.0,
            ],
            op: 0,
        };
        if op == 3 && render_bool(RP_NO_ADD_SIGNED) {
            // `*(u64*)&f1c = 0x1_3f000000`: alfa 0.5 e op 1.
            info.color[3] = 0.5;
            info.op = 1;
        } else {
            info.op = op;
        }
        self.add_textured_selection(p.x, p.y, &info);
        true
    }

    /// Releases the terrain and the factory.
    pub fn shutdown(&mut self) -> bool {
        self.terrain = None;
        self.texture_binding_factory = None;
        true
    }

    pub fn update(&mut self, ctx: &mut dyn SelectionDrawContext) -> bool {
        if self.textured.is_empty() && self.untextured.is_empty() {
            return true;
        }
        let saved = ctx.depth_offset();
        ctx.set_depth_offset(4);
        self.draw_untextured_selections(ctx);
        self.draw_textured_selections(ctx);
        ctx.set_depth_offset(saved);
        true
    }
}

/// `update` and the two draw functions reach the draw context through this adapter. Each method reads from the context or forwards a call to it. Every call goes through its interior cells, so the shared reference is the view.
impl SelectionDrawContext for &::av_scene3d::draw_context::DrawContext {
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    /// Flag set in Init.
    fn tex_color_enabled(&self) -> bool {
        self.video_mode_byte_29.get() != 0
    }
    fn set_depth_offset(&mut self, v: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, v);
    }
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    fn set_render_state(&mut self, rs: &PackedRenderState) {
        let s = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: rs.state, mask: rs.mask };
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, &s);
    }
    fn set_transparency(&mut self, alpha: f32) {
        ::av_scene3d::draw_context::DrawContext::set_transparency(self, alpha);
    }
    fn reset_transparency(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    fn set_self_lit_shade(&mut self, c: &[f32; 3]) {
        let v = av_iface::Vector3 { x: c[0], y: c[1], z: c[2] };
        ::av_scene3d::draw_context::DrawContext::set_self_lit_shade(self, &v);
    }
    fn reset_shade(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// `**binding`: the binding's first texture (frame 0).
    fn binding_texture(&self, binding: &TextureBindingRef) -> i32 {
        binding.texture(0).cast_signed()
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, texture, stage);
    }
    fn set_tex_wrap_modes(&mut self, u: i32, v: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, u, v, stage);
    }
    fn set_tex_filtering(&mut self, min: i32, mag: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_filtering(self, min, mag, stage);
    }
    fn set_tex_color(&mut self, c: &[f32; 4]) {
        ::av_scene3d::draw_context::DrawContext::set_tex_color(self, c);
    }
    fn set_tex_combiner(&mut self, c: &GDCombiner, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_combiner(self, c, stage);
    }
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[u8]) {
        // SAFETY: both draw functions keep `verts` alive until the `DrawPrimsIndexed` right after
        // this call, the only draw that reads the pointer the driver stores.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(self, format, count, verts.as_ptr());
        }
    }
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16]) {
        ::av_scene3d::draw_context::DrawContext::draw_prims_indexed(self, prim, count, indices);
    }
}

/// This area's view-object face is registered with the renderer (layer 5, priority 1000) to draw zone-drag and level-terrain rectangles and picked-cell highlights. The area itself is held in the view's `Rc<RefCell<..>>`. This face is created once by the view so that `AddViewObject` and `RemoveViewObject` see the same object.
pub struct SelectedTerrainAreaViewObject {
    pub area: Rc<std::cell::RefCell<SelectedTerrainArea>>,
}

impl SelectedTerrainAreaViewObject {
    pub fn new(area: Rc<std::cell::RefCell<SelectedTerrainArea>>) -> Rc<Self> {
        Rc::new(Self { area })
    }
}

impl framework::Object for SelectedTerrainAreaViewObject {
    // The interface lookup is inherited from the view-object base. `AddRef` and `Release` forward to the embedded unknown object and keep no reference count of their own.
    framework::interfaces! { SelectedTerrainAreaViewObject {
        dyn av_iface::ViewObject3DInterface,
        dyn framework::Object,
    } }
}

impl av_iface::ViewObject3DInterface for SelectedTerrainAreaViewObject {
    fn update(&self, draw_context: &::av_scene3d::draw_context::DrawContext) -> bool {
        let mut dc = draw_context;
        self.area.borrow_mut().update(&mut dc)
    }
    /// `pick` ignores its arguments and returns 0.
    fn pick(
        &self,
        _a0: &av_iface::Vector3,
        _a1: &av_iface::Vector3,
        _a2: Option<&::av_scene3d::draw_context::DrawContext>,
        _a3: Option<&mut [f32; 3]>,
    ) -> bool {
        false
    }
}

#[cfg(test)]
mod tests_selected_area_view_object {
    //! Registers the area's view object with the renderer. Without this registration, zone-drag rectangles and picked-cell highlights would never draw. These tests check the COM face, the `update` delegation and the draw-context adapter.
    use super::*;
    use std::cell::RefCell;

    /// The calls `Update` makes, in order.
    #[derive(Default)]
    struct Rec {
        depth: i32,
        log: Vec<String>,
    }
    impl SelectionDrawContext for Rec {
        fn depth_offset(&self) -> i32 {
            self.depth
        }
        fn tex_color_enabled(&self) -> bool {
            false
        }
        fn set_depth_offset(&mut self, v: i32) {
            self.depth = v;
            self.log.push(format!("depth {v}"));
        }
        fn reset_model_view_transform(&mut self) {
            self.log.push("reset_mv".into());
        }
        fn set_render_state(&mut self, _: &PackedRenderState) {
            self.log.push("render_state".into());
        }
        fn set_transparency(&mut self, a: f32) {
            self.log.push(format!("transparency {a}"));
        }
        fn reset_transparency(&mut self) {
            self.log.push("reset_transparency".into());
        }
        fn set_self_lit_shade(&mut self, _: &[f32; 3]) {
            self.log.push("shade".into());
        }
        fn reset_shade(&mut self) {
            self.log.push("reset_shade".into());
        }
        fn binding_texture(&self, _: &TextureBindingRef) -> i32 {
            unreachable!("no textured selection")
        }
        fn set_texture(&mut self, _: i32, _: i32) {
            unreachable!("no textured selection")
        }
        fn set_tex_wrap_modes(&mut self, _: i32, _: i32, _: i32) {
            unreachable!("no textured selection")
        }
        fn set_tex_filtering(&mut self, _: i32, _: i32, _: i32) {
            unreachable!("no textured selection")
        }
        fn set_tex_color(&mut self, _: &[f32; 4]) {
            unreachable!("no textured selection")
        }
        fn set_tex_combiner(&mut self, _: &GDCombiner, _: i32) {
            unreachable!("no textured selection")
        }
        fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[u8]) {
            self.log.push(format!("vb {format} {count} {}", verts.len()));
        }
        fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16]) {
            self.log.push(format!("draw {prim} {count} {indices:?}"));
        }
    }

    struct Terrain;
    impl av_iface::Object for Terrain {}
    impl av_iface::FakeTerrainMapInterface for Terrain {}
    impl av_iface::FakeTerrainInterface for Terrain {
        fn is_triangulation_flipped(&self, _: u32, _: u32) -> bool {
            false
        }
    }

    /// The face answers ViewObject3DInterface (and Object) for the same object, so the renderer's
    /// `AddViewObject` and `RemoveViewObject` see one object; `Pick` is the base's 0.
    #[test]
    fn view_object_answers_view_object_3d_and_picks_nothing() {
        use framework::object::RoleLookup as _;
        let area = Rc::new(RefCell::new(SelectedTerrainArea::new()));
        let vo = SelectedTerrainAreaViewObject::new(area.clone());
        let face = vo.role::<dyn av_iface::ViewObject3DInterface>().expect("cISC4ViewObject3D");
        let v = av_iface::Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        assert!(!face.pick(&v, &v, None, None));
        assert!(Rc::ptr_eq(&vo.area, &area));
    }

    /// Nothing selected: `Update` returns true without touching the context (no depth offset).
    #[test]
    fn update_with_no_selection_draws_nothing() {
        let area = Rc::new(RefCell::new(SelectedTerrainArea::new()));
        let vo = SelectedTerrainAreaViewObject::new(area);
        let dc = ::av_scene3d::draw_context::DrawContext::new();
        dc.depth_offset.set(9);
        assert!(av_iface::ViewObject3DInterface::update(&*vo, &dc));
        assert_eq!(dc.depth_offset.get(), 9);
    }

    /// The adapter's reads are the context's fields (the depth offset, the texture-color flag).
    #[test]
    fn draw_context_adapter_reads_the_contexts_fields() {
        let dc = ::av_scene3d::draw_context::DrawContext::new();
        dc.depth_offset.set(7);
        dc.video_mode_byte_29.set(0);
        let a = &dc;
        assert_eq!(SelectionDrawContext::depth_offset(&a), 7);
        assert!(!SelectionDrawContext::tex_color_enabled(&a));
        dc.video_mode_byte_29.set(1);
        assert!(SelectionDrawContext::tex_color_enabled(&a));
    }

    /// One highlighted cell: depth offset 4 for the draw, the untextured pass (white self-lit
    /// shade, transparency 1, render state, a 4-vertex `V3F_C4UB` quad of 16 B each, 6 indices of
    /// the unflipped triangulation), then the saved depth offset back.
    #[test]
    fn update_draws_a_marked_cell_at_depth_offset_4_and_restores_it() {
        // A 1x1-cell city: 2x2 vertices, installed for the length of the draw.
        let mut geom = crate::terrain_view3_d::TerrainGeometry::new();
        geom.points =
            vec![ViewPoint { x: 0.0, y: 0.0, z: 0.0, color: [0; 4], u: 0.0, v: 0.0, scale_x: 0, scale_y: 0 }; 4];
        geom.water_points = geom.points.clone();
        let scope = crate::terrain_view3_d::TerrainGeometryScope::enter(&mut geom);
        let mut area = SelectedTerrainArea::new();
        area.terrain = Some(Rc::new(Terrain) as Rc<dyn TerrainInterface>);
        area.cell_count_x = 1;
        area.cell_count_z = 1;
        area.vertex_count_x = 2;
        assert!(area.mark_selected_point(&GridPoint { x: 0, y: 0 }, 0, true));
        let mut rec = Rec { depth: -3, log: Vec::new() };
        assert!(area.update(&mut rec));
        drop(scope);
        assert_eq!(rec.depth, -3);
        assert_eq!(rec.log.first().map(String::as_str), Some("depth 4"));
        assert_eq!(rec.log.last().map(String::as_str), Some("depth -3"));
        assert!(rec.log.iter().any(|l| l == "vb 1 4 64"), "{:?}", rec.log);
        assert!(rec.log.iter().any(|l| l.starts_with("draw 0 6 ")), "{:?}", rec.log);
        let draw_at = rec.log.iter().position(|l| l.starts_with("draw ")).unwrap();
        let shade_at = rec.log.iter().position(|l| l == "shade").unwrap();
        let reset_at = rec.log.iter().position(|l| l == "reset_shade").unwrap();
        assert!(shade_at < draw_at && draw_at < reset_at);
    }
}
