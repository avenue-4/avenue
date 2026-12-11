//! The OpenGL fixed-function state the Mac shim drives, as plain data.
//!
//! `CDirect3DDevice7` (the Mac Direct3D 7 emulation) turns render states,
//! texture stage states, transforms and materials into OpenGL 1.x/ARB
//! calls; this is the state those calls leave behind, which the wgpu
//! renderer reproduces (vertex lighting, `GL_COMBINE` texture environment,
//! fog, alpha test, blending, depth). Only the parts the shim touches are
//! modelled; GL enum values are kept so the mapping can be read against
//! the shim's code.

use super::d3d::SurfaceRef;
use super::shaders::DrawClass;
use super::surface::TexSnap;

/// GL enums used by the state.
pub mod gl {
    pub const NEVER: u32 = 0x0200;
    pub const LESS: u32 = 0x0201;
    pub const EQUAL: u32 = 0x0202;
    pub const LEQUAL: u32 = 0x0203;
    pub const GREATER: u32 = 0x0204;
    pub const NOTEQUAL: u32 = 0x0205;
    pub const GEQUAL: u32 = 0x0206;
    pub const ALWAYS: u32 = 0x0207;

    pub const ZERO: u32 = 0;
    pub const ONE: u32 = 1;
    pub const SRC_COLOR: u32 = 0x0300;
    pub const ONE_MINUS_SRC_COLOR: u32 = 0x0301;
    pub const SRC_ALPHA: u32 = 0x0302;
    pub const ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
    pub const DST_ALPHA: u32 = 0x0304;
    pub const ONE_MINUS_DST_ALPHA: u32 = 0x0305;
    pub const DST_COLOR: u32 = 0x0306;
    pub const ONE_MINUS_DST_COLOR: u32 = 0x0307;
    pub const SRC_ALPHA_SATURATE: u32 = 0x0308;

    pub const CW: u32 = 0x0900;
    pub const CCW: u32 = 0x0901;
    pub const POINT: u32 = 0x1b00;
    pub const LINE: u32 = 0x1b01;
    pub const FILL: u32 = 0x1b02;
    pub const FLAT: u32 = 0x1d00;
    pub const SMOOTH: u32 = 0x1d01;

    pub const AMBIENT: u32 = 0x1200;
    pub const DIFFUSE: u32 = 0x1201;
    pub const AMBIENT_AND_DIFFUSE: u32 = 0x1602;

    pub const EXP: u32 = 0x0800;
    pub const EXP2: u32 = 0x0801;
    pub const LINEAR: u32 = 0x2601;

    pub const REPLACE: u32 = 0x1e01;
    pub const MODULATE: u32 = 0x2100;
    pub const ADD: u32 = 0x0104;
    pub const ADD_SIGNED: u32 = 0x8574;
    pub const INTERPOLATE: u32 = 0x8575;
    pub const DOT3_RGB: u32 = 0x86ae;
    pub const CONSTANT: u32 = 0x8576;
    pub const PRIMARY_COLOR: u32 = 0x8577;
    pub const PREVIOUS: u32 = 0x8578;
    pub const TEXTURE: u32 = 0x1702;

    pub const POINTS: u32 = 0;
    pub const LINES: u32 = 1;
    pub const LINE_STRIP: u32 = 3;
    pub const TRIANGLES: u32 = 4;
    pub const TRIANGLE_STRIP: u32 = 5;
    pub const TRIANGLE_FAN: u32 = 6;
}

/// The texture environment of one unit (`GL_TEXTURE_ENV_MODE` is `GL_COMBINE`
/// on both units from the device constructor on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexEnv {
    pub combine_rgb: u32,
    pub combine_alpha: u32,
    pub src_rgb: [u32; 3],
    pub src_alpha: [u32; 3],
    pub operand_rgb: [u32; 3],
    pub operand_alpha: [u32; 3],
    pub rgb_scale: f32,
    pub alpha_scale: f32,
    pub color: [f32; 4],
}

impl Default for TexEnv {
    /// GL's initial combiner state.
    fn default() -> Self {
        Self {
            combine_rgb: gl::MODULATE,
            combine_alpha: gl::MODULATE,
            src_rgb: [gl::TEXTURE, gl::PREVIOUS, gl::CONSTANT],
            src_alpha: [gl::TEXTURE, gl::PREVIOUS, gl::CONSTANT],
            operand_rgb: [gl::SRC_COLOR, gl::SRC_COLOR, gl::SRC_ALPHA],
            operand_alpha: [gl::SRC_ALPHA; 3],
            rgb_scale: 1.0,
            alpha_scale: 1.0,
            color: [0.0; 4],
        }
    }
}

/// One texture unit.
#[derive(Clone)]
pub struct TexUnit<T = SurfaceRef> {
    /// `glEnable(GL_TEXTURE_2D)`.
    pub enabled: bool,
    /// The texture object bound to `GL_TEXTURE_2D` (SetTexture(NULL) leaves
    /// the previous binding in place; None is texture object 0).
    pub texture: Option<T>,
    /// The texture coordinate array is enabled (only while the stage has a
    /// texture); otherwise the current coordinate (0, 0, 0, 1) is used.
    pub coord_array: bool,
    /// Texture coordinate set of the vertex buffer the array points at.
    pub coord_set: u32,
    /// The array points at the position instead (`D3DTSS_TCI_CAMERASPACEPOSITION`).
    pub coord_from_position: bool,
    /// `GL_TEXTURE` matrix.
    pub matrix: [f32; 16],
    pub env: TexEnv,
}

impl<T> Default for TexUnit<T> {
    fn default() -> Self {
        Self {
            enabled: false,
            texture: None,
            coord_array: false,
            coord_set: 0,
            coord_from_position: false,
            matrix: IDENTITY,
            env: TexEnv::default(),
        }
    }
}

/// The 4×4 identity, column-major.
pub const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// The GL context state.
#[derive(Clone)]
pub struct GlState<T = SurfaceRef> {
    pub blend: bool,
    pub blend_src: u32,
    pub blend_dst: u32,
    pub alpha_test: bool,
    pub alpha_func: u32,
    pub alpha_ref: f32,
    pub depth_test: bool,
    pub depth_func: u32,
    pub depth_mask: bool,
    pub cull_face: bool,
    pub front_face: u32,
    pub polygon_mode: u32,
    pub polygon_offset_fill: bool,
    pub shade_model: u32,
    pub dither: bool,
    pub lighting: bool,
    pub color_material: bool,
    pub color_material_mode: u32,
    pub light_model_ambient: [f32; 4],
    pub material_ambient: [f32; 4],
    pub material_diffuse: [f32; 4],
    pub fog: bool,
    pub fog_mode: u32,
    pub fog_color: [f32; 4],
    pub fog_start: f32,
    pub fog_end: f32,
    pub fog_density: f32,
    pub scissor_test: bool,
    /// glScissor(x, y, w, h), window coordinates from the bottom left.
    pub scissor: [i32; 4],
    /// glViewport(x, y, w, h), window coordinates from the bottom left.
    pub viewport: [i32; 4],
    pub modelview: [f32; 16],
    pub projection: [f32; 16],
    pub units: [TexUnit<T>; 2],
    /// Exists only in Avenue, for mod shaders, with no GL counterpart: the class the front end
    /// tagged the following
    /// draws with (`WgpuDriver::set_draw_class`).
    pub draw_class: DrawClass,
}

impl GlState<SurfaceRef> {
    /// A fresh context's state (GL defaults) for a drawable of `w`×`h`.
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            blend: false,
            blend_src: gl::ONE,
            blend_dst: gl::ZERO,
            alpha_test: false,
            alpha_func: gl::ALWAYS,
            alpha_ref: 0.0,
            depth_test: false,
            depth_func: gl::LESS,
            depth_mask: true,
            cull_face: false,
            front_face: gl::CCW,
            polygon_mode: gl::FILL,
            polygon_offset_fill: false,
            shade_model: gl::SMOOTH,
            dither: true,
            lighting: false,
            color_material: false,
            color_material_mode: gl::AMBIENT_AND_DIFFUSE,
            light_model_ambient: [0.2, 0.2, 0.2, 1.0],
            material_ambient: [0.2, 0.2, 0.2, 1.0],
            material_diffuse: [0.8, 0.8, 0.8, 1.0],
            fog: false,
            fog_mode: gl::EXP,
            fog_color: [0.0; 4],
            fog_start: 0.0,
            fog_end: 1.0,
            fog_density: 1.0,
            scissor_test: false,
            scissor: [0, 0, width, height],
            viewport: [0, 0, width, height],
            modelview: IDENTITY,
            projection: IDENTITY,
            units: [TexUnit::default(), TexUnit::default()],
            draw_class: DrawClass::Unknown,
        }
    }
}

/// The GL state with its textures as `Send` snapshots. Exists only in Avenue, as plumbing (the
/// original has no
/// counterpart, since GL reads its live state): what a recorded draw carries across to the render
/// thread.
pub type GlStateSnap = GlState<TexSnap>;

impl GlState<SurfaceRef> {
    /// The same state with each bound texture replaced by its `TexSnap` (levels shared
    /// copy-on-write, so the snapshot keeps the bytes as of this call).
    pub fn snap(&self) -> GlStateSnap {
        let unit = |u: &TexUnit| TexUnit {
            enabled: u.enabled,
            texture: u.texture.as_ref().map(|t| t.borrow().snap()),
            coord_array: u.coord_array,
            coord_set: u.coord_set,
            coord_from_position: u.coord_from_position,
            matrix: u.matrix,
            env: u.env,
        };
        GlState {
            blend: self.blend,
            blend_src: self.blend_src,
            blend_dst: self.blend_dst,
            alpha_test: self.alpha_test,
            alpha_func: self.alpha_func,
            alpha_ref: self.alpha_ref,
            depth_test: self.depth_test,
            depth_func: self.depth_func,
            depth_mask: self.depth_mask,
            cull_face: self.cull_face,
            front_face: self.front_face,
            polygon_mode: self.polygon_mode,
            polygon_offset_fill: self.polygon_offset_fill,
            shade_model: self.shade_model,
            dither: self.dither,
            lighting: self.lighting,
            color_material: self.color_material,
            color_material_mode: self.color_material_mode,
            light_model_ambient: self.light_model_ambient,
            material_ambient: self.material_ambient,
            material_diffuse: self.material_diffuse,
            fog: self.fog,
            fog_mode: self.fog_mode,
            fog_color: self.fog_color,
            fog_start: self.fog_start,
            fog_end: self.fog_end,
            fog_density: self.fog_density,
            scissor_test: self.scissor_test,
            scissor: self.scissor,
            viewport: self.viewport,
            modelview: self.modelview,
            projection: self.projection,
            units: [unit(&self.units[0]), unit(&self.units[1])],
            draw_class: self.draw_class,
        }
    }
}

impl<T> GlState<T> {
    /// The same state with each bound texture mapped by `f`. Exists only in Avenue, as plumbing
    /// (multithread W3.1): `GlState<SurfaceRef>` → snapshots on the game thread, snapshots →
    /// surfaces the renderer reads on the render thread. Every other field is copied as is.
    pub fn map_textures<U>(&self, f: impl Fn(&T) -> U) -> GlState<U> {
        let unit = |u: &TexUnit<T>| TexUnit {
            enabled: u.enabled,
            texture: u.texture.as_ref().map(&f),
            coord_array: u.coord_array,
            coord_set: u.coord_set,
            coord_from_position: u.coord_from_position,
            matrix: u.matrix,
            env: u.env,
        };
        GlState {
            blend: self.blend,
            blend_src: self.blend_src,
            blend_dst: self.blend_dst,
            alpha_test: self.alpha_test,
            alpha_func: self.alpha_func,
            alpha_ref: self.alpha_ref,
            depth_test: self.depth_test,
            depth_func: self.depth_func,
            depth_mask: self.depth_mask,
            cull_face: self.cull_face,
            front_face: self.front_face,
            polygon_mode: self.polygon_mode,
            polygon_offset_fill: self.polygon_offset_fill,
            shade_model: self.shade_model,
            dither: self.dither,
            lighting: self.lighting,
            color_material: self.color_material,
            color_material_mode: self.color_material_mode,
            light_model_ambient: self.light_model_ambient,
            material_ambient: self.material_ambient,
            material_diffuse: self.material_diffuse,
            fog: self.fog,
            fog_mode: self.fog_mode,
            fog_color: self.fog_color,
            fog_start: self.fog_start,
            fog_end: self.fog_end,
            fog_density: self.fog_density,
            scissor_test: self.scissor_test,
            scissor: self.scissor,
            viewport: self.viewport,
            modelview: self.modelview,
            projection: self.projection,
            units: [unit(&self.units[0]), unit(&self.units[1])],
            draw_class: self.draw_class,
        }
    }
}

/// A draw as the device hands it to the renderer: the GL state at the time
/// of the call and the geometry, already gathered out of the ring buffer.
pub struct DrawCall {
    /// Shared snapshot of the GL state (`SharedGl::snapshot`): a draw with no state change since
    /// the previous one reuses the same `Arc` instead of cloning the whole state.
    pub state: std::sync::Arc<GlState>,
    /// GL primitive (`GL_POINTS` … `GL_TRIANGLES`).
    pub prim: u32,
    /// Vertices of the draw (the referenced range of the ring buffer).
    pub vertices: Vec<super::vertex::CanonicalVertex>,
    /// Indices into `vertices` (None: draw them in order).
    pub indices: Option<Vec<u32>>,
}

/// The device's live GL state with copy-on-write snapshots. Exists only in Avenue (the original has
/// no counterpart): the original's GL context is mutated in place and a draw reads it directly;
/// here a draw hands the sink a snapshot. `DerefMut` goes through `Arc::make_mut`, so every setter
/// (any `&mut` access) clones the state only if a snapshot is still alive, and a draw after no
/// change shares the previous `Arc`. The values seen by the sink are identical to a full clone.
pub struct SharedGl(std::sync::Arc<GlState>);

impl SharedGl {
    // The state is only shared between the game thread and the snapshots it hands out, never across threads
    // by this type itself.
    #[allow(clippy::arc_with_non_send_sync)]
    pub fn new(state: GlState) -> Self {
        Self(std::sync::Arc::new(state))
    }

    /// The state as of now, for a `DrawCall`.
    pub fn snapshot(&self) -> std::sync::Arc<GlState> {
        std::sync::Arc::clone(&self.0)
    }
}

impl std::ops::Deref for SharedGl {
    type Target = GlState;
    fn deref(&self) -> &GlState {
        &self.0
    }
}

impl std::ops::DerefMut for SharedGl {
    fn deref_mut(&mut self) -> &mut GlState {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

#[cfg(test)]
mod snap_tests {
    use super::*;

    fn assert_send<T: Send>() {}

    /// A recorded draw's state must cross to the render thread: `GlStateSnap` is `Send` (the live
    /// `GlState` is not, it holds `Rc` surfaces). The original has no such split; port-only.
    #[test]
    fn snap_is_send() {
        assert_send::<GlStateSnap>();
        assert_send::<std::sync::Arc<GlStateSnap>>();
    }

    /// `snap()` copies every non-texture field (a fresh context's defaults here, GL's initial state).
    #[test]
    fn snap_copies_state() {
        let mut g = GlState::new(640, 480);
        g.blend = true;
        g.scissor = [1, 2, 3, 4];
        g.units[1].enabled = true;
        let s = g.snap();
        assert!(s.blend && s.units[1].enabled && s.units[0].texture.is_none());
        assert_eq!(s.scissor, [1, 2, 3, 4]);
        assert_eq!(s.viewport, [0, 0, 640, 480]);
    }
}
