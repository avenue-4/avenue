//! The context caches the driver state the 3D view draws with: the packed render state, the texture stages and the fog. Every setter compares with the cache and only calls the graphics driver when the value changes.
//! The renderer fills the pointers the context holds to its collaborators.
//! Fields are `Cell`/`RefCell`, since the context is shared through `&self`. Pointers that the functions here do not read (view utilities, renderer, camera control, lighting manager) hold the interface stored there. The camera is the shared `Rc<RefCell<Camera>>`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::RenderPropertiesInterface;
use crate::types::{Matrix3, Matrix4, Transform, Vector3};
use graphic::simgl::driver::{GDCombiner, GDriverInterface};

use super::material::Material;
use super::packed_render_state::PackedRenderStateBits;
use framework::cast::*;
use index_bounds::{IndexBoundsCache, indexed_prim_indices};

mod index_bounds;

/// Render property that forces alpha blending off (index 7).
/// Each property record holds this flag as a single byte.
const PROP_FORCE_NO_ALPHA_BLEND: u32 = 7;
/// Render property that forces alpha testing off (index 8).
const PROP_FORCE_NO_ALPHA_TEST: u32 = 8;
/// Render property that selects the second texture stage (index 11).
/// Sets the texture environment mode, texture coordinates and texture transform for that stage.
const PROP_USE_SECOND_STAGE: u32 = 11;
/// Render property that forces point sampling for texture filtering (index 5).
/// Sets the texture filtering mode.
const PROP_FORCE_POINT_SAMPLING: u32 = 5;
/// Render property that forces bilinear texture filtering (index 6).
/// Sets the texture filtering mode.
const PROP_FORCE_BILINEAR: u32 = 6;
/// Render property that forces texture repeat wrapping (index 21).
/// Sets the texture wrap modes.
const PROP_FORCE_TEXTURE_REPEAT: u32 = 21;
/// Maps the 4-bit alpha reference (0..15) onto 0..1 by multiplying by 1/15.
const ALPHA_REF_SCALE: f32 = f32::from_bits(0x3d88_8889);

/// Sentinel meaning "no fog distance": `f32::MAX`.
const UNSET: f32 = f32::MAX;

/// `DrawContext::cStageInfo` (0x68 B).
#[derive(Clone, Debug, PartialEq)]
pub struct StageInfo {
    /// The texture set on the stage (-1).
    pub texture: i32,
    /// The texture coordinate source (0).
    pub tex_coord: i32,
    /// The wrap modes (-1).
    pub wrap: [i32; 2],
    /// The filtering modes (-1).
    /// The emulated second-stage render state setup passes the second value first.
    pub filter: [i32; 2],
    /// The texture combiner. Byte 10 is a flag set by `set_tex_env_mode`.
    pub combiner: GDCombiner,
    /// Whether a texture transform is set (0).
    pub has_transform: bool,
    /// The transform (identity).
    pub transform: [f32; 16],
}

impl StageInfo {
    /// Creates a texture stage record with default values.
    pub fn new() -> Self {
        let mut t = [0.0f32; 16];
        t[0] = 1.0;
        t[5] = 1.0;
        t[10] = 1.0;
        t[15] = 1.0;
        StageInfo {
            texture: -1,
            tex_coord: 0,
            wrap: [-1, -1],
            filter: [-1, -1],
            combiner: GDCombiner { bytes: [1, 0, 3, 1, 1, 0, 3, 1, 0, 0, 1, 0] },
            has_transform: false,
            transform: t,
        }
    }
}

impl Default for StageInfo {
    fn default() -> Self {
        Self::new()
    }
}

/// The transform the constructor writes to two places: flag bytes 0, identity rotation,
/// and the following values zero, with the last set to 1.0.
fn identity_transform() -> Transform {
    let row = |x, y, z| Vector3 { x, y, z };
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// The view utilities the lower crates read through the context: the viewport-to-world scale (used by sprite models and screen flash drawing), and the camera-control value copied in by the camera update and read when rendering model instances.
/// The app crate sits above these crates, so they reach it only through this trait.
#[av_derive::fakeable]
pub trait DrawViewUtilities: 'static {
    /// A value from the view utilities (f158).
    fn f158(&self) -> f32;
    /// A value from the view utilities (f15c).
    fn f15c(&self) -> f32;
    /// Tests whether a point lies inside the view frustum. Cell drawing calls it on the context's view utilities.
    fn is_point_in_view_frustum(&self, point: &[f32; 3]) -> bool;
    /// The view utilities as the game's interface (the 3D renderer's), for the classes that read
    /// its other fields
    /// (the terrain view, the volcano lava, the water ripple). None for a holder that only has the
    /// two scales.
    fn view_utilities(&self) -> Option<&dyn crate::ViewUtilitiesInterface> {
        None
    }
}

/// The context holds six vectors. Dropping it frees them through the fields' own destructors.
pub struct DrawContext {
    /// Whether Init has run.
    pub initialized: Cell<bool>,
    /// The view parameters, 32 bytes zeroed by the constructor: the zoom and rotation,
    /// with the rest set by the 3D renderer (one is 0, two are the viewport,
    /// and one comes from the view utilities).
    pub view_params: Cell<[u32; 8]>,
    /// The view utilities.
    pub view_utilities: RefCell<Option<Rc<dyn DrawViewUtilities>>>,
    /// The graphics system, copied from the renderer. The UI's active draw buffer reads it.
    pub graphic_system: RefCell<Option<Rc<dyn av_win::draw::GraphicSystemInterface>>>,
    pub f38: Cell<u64>,
    /// The graphics driver, taken from the renderer.
    pub driver: RefCell<Option<Rc<dyn GDriverInterface>>>,
    /// The renderer that owns this context, stored during renderer init.
    pub renderer: RefCell<Option<Rc<dyn crate::Render3DInterface>>>,
    /// The render properties. Boolean records are read through `BoolValue`.
    pub render_properties: RefCell<Option<Rc<dyn RenderPropertiesInterface>>>,
    /// The 3D camera.
    pub camera: RefCell<Option<Rc<RefCell<super::scene_camera::Camera>>>>,
    /// The camera control (its interface).
    pub camera_control: RefCell<Option<Rc<crate::types::CameraControlImpl>>>,
    /// The lighting manager.
    pub lighting_manager: RefCell<Option<Rc<dyn crate::LightingManagerInterface>>>,
    /// The terrain and its view, set by the renderer's message handling.
    pub terrain: RefCell<Option<Rc<dyn crate::TerrainInterface>>>,
    pub terrain_view: RefCell<Option<Rc<dyn crate::TerrainViewInterface>>>,
    /// The draw phase the renderer writes: 1 for static view, 0 or 2 for viewport rect update, 3 or 5 for translated view update, 4 for dynamic view. The terrain view checks it against 0. It starts at zero here.
    pub draw_phase: Cell<i32>,
    /// A list of four-value vectors, the highlight colours (11 of 1.0 from the constructor, Init's
    /// table).
    pub highlight_colors: RefCell<Vec<[f32; 4]>>,
    /// Vectors that only the destructor touches here (element type not read by this sheet).
    pub vector_a0: RefCell<Vec<u64>>,
    pub vector_b8: RefCell<Vec<u64>>,
    /// Two values from the graphics mode, set in Init.
    pub video_mode_byte_29: Cell<u8>,
    pub video_mode_byte_2a: Cell<u8>,
    /// The driver's texture stage count (1), from the graphics mode.
    pub texture_stages: Cell<u32>,
    /// The current render state.
    pub state: Cell<PackedRenderStateBits>,
    /// The default render state, set in Init.
    pub default_state: Cell<PackedRenderStateBits>,
    pub lighting: Cell<bool>,
    /// The shade (1.0).
    pub shade: Cell<[f32; 3]>,
    /// Whether fog is enabled.
    pub fog_enabled: Cell<bool>,
    /// The fog colour.
    pub fog_color: Cell<[f32; 3]>,
    /// The value after the fog colour. The constructor's last loop fills the fog colour, this value
    /// and the fog start with `FLT_MAX`, after zeroing them.
    pub fog_color_extra: Cell<u32>,
    /// Distances at which fog begins and ends (`FLT_MAX`).
    pub fog_start: Cell<f32>,
    pub fog_end: Cell<f32>,
    /// Amount to shift depth values.
    pub depth_offset: Cell<i32>,
    /// The combiner of the normal state, set in Init.
    pub combiner: Cell<GDCombiner>,
    /// The highlight render state, set in Init.
    pub highlight_state: Cell<PackedRenderStateBits>,
    /// The highlight combiner, set in Init.
    pub highlight_combiner: Cell<GDCombiner>,
    /// A list of stage info entries.
    pub stages: RefCell<Vec<StageInfo>>,
    /// The stage count (the larger of a stage value and 2 after Init; 1 from the constructor).
    pub num_stages: Cell<u32>,
    /// A value (1).
    pub byte_154: Cell<u8>,
    /// Zeroed by the constructor.
    pub zeroed_158: Cell<[u8; 56]>,
    /// A vector whose element type this port does not read.
    pub vector_190: RefCell<Vec<u64>>,
    /// Set when the model-view transform changes.
    pub xform_dirty: Cell<u8>,
    /// The model and view transforms.
    pub xform_1ac: RefCell<Transform>,
    pub xform_1e4: RefCell<Transform>,
    /// The model-view matrix. The constructor does not write it, so it starts zeroed here,
    /// while the original leaves it holding garbage.
    pub model_view: Cell<[f32; 16]>,
    /// The pushed render states.
    pub state_stack: RefCell<Vec<PackedRenderStateBits>>,
    pub shade_set: Cell<u8>,
    /// The index buffer pointer, not copied, as in the original.
    index_buffer: Cell<*const u16>,
    /// This exists only in Avenue. A world origin premultiplied into the camera view, so a scene
    /// built in its own local metres (a neighbouring city of the region) lands at its place in the
    /// active city's world. `None`, the default, leaves every matrix exactly as the original builds it.
    world_origin: Cell<Option<[f32; 3]>>,
    /// This exists only in Avenue. The largest index of each index array `render_mesh` has drawn,
    /// so a mesh drawn again is not rescanned to check its indices against its vertex count.
    index_bounds: RefCell<IndexBoundsCache>,
}

impl DrawContext {
    /// Creates the context with default state.
    pub fn new() -> Self {
        let no_combiner = GDCombiner { bytes: [1, 0, 3, 1, 1, 0, 3, 1, 0, 0, 0, 0] };
        DrawContext {
            initialized: Cell::new(false),
            view_params: Cell::new([0; 8]),
            view_utilities: RefCell::new(None),
            graphic_system: RefCell::new(None),
            f38: Cell::new(0),
            driver: RefCell::new(None),
            renderer: RefCell::new(None),
            render_properties: RefCell::new(None),
            camera: RefCell::new(None),
            camera_control: RefCell::new(None),
            lighting_manager: RefCell::new(None),
            terrain: RefCell::new(None),
            terrain_view: RefCell::new(None),
            draw_phase: Cell::new(0),
            // vector<Vector4>::resize(11, {1, 1, 1, 1}).
            highlight_colors: RefCell::new(vec![[1.0; 4]; 11]),
            vector_a0: RefCell::new(Vec::new()),
            vector_b8: RefCell::new(Vec::new()),
            video_mode_byte_29: Cell::new(0),
            video_mode_byte_2a: Cell::new(0),
            texture_stages: Cell::new(1),
            state: Cell::new(PackedRenderStateBits::default()),
            default_state: Cell::new(PackedRenderStateBits::default()),
            lighting: Cell::new(false),
            shade: Cell::new([1.0; 3]),
            fog_enabled: Cell::new(false),
            // The constructor zeroes the fog fields, then its last loop writes the unset value
            // over them.
            fog_color: Cell::new([UNSET; 3]),
            fog_color_extra: Cell::new(UNSET.to_bits()),
            fog_start: Cell::new(UNSET),
            fog_end: Cell::new(UNSET),
            depth_offset: Cell::new(0),
            combiner: Cell::new(no_combiner),
            highlight_state: Cell::new(PackedRenderStateBits::default()),
            highlight_combiner: Cell::new(no_combiner),
            stages: RefCell::new(Vec::new()),
            num_stages: Cell::new(1),
            byte_154: Cell::new(1),
            zeroed_158: Cell::new([0; 56]),
            vector_190: RefCell::new(Vec::new()),
            xform_dirty: Cell::new(0),
            xform_1ac: RefCell::new(identity_transform()),
            xform_1e4: RefCell::new(identity_transform()),
            model_view: Cell::new([0.0; 16]),
            state_stack: RefCell::new(Vec::new()),
            shade_set: Cell::new(0),
            index_buffer: Cell::new(std::ptr::null()),
            world_origin: Cell::new(None),
            index_bounds: RefCell::new(IndexBoundsCache::default()),
        }
    }

    /// This exists only in Avenue. Sets the world origin every model-view matrix is built from: the
    /// camera view becomes `view * T(origin)`, so terrain, models and overlays computed in local
    /// metres are drawn `origin` metres away. The model-view transform is marked as needing a
    /// reload, so the next draw picks the new origin up. `None` restores the original's matrices.
    pub fn set_world_origin(&self, origin: Option<[f32; 3]>) {
        if self.world_origin.get() == origin {
            return;
        }
        self.world_origin.set(origin);
        self.xform_dirty.set(0);
    }

    /// The world origin set by [`DrawContext::set_world_origin`].
    pub fn world_origin(&self) -> Option<[f32; 3]> {
        self.world_origin.get()
    }

    fn drv(&self) -> Rc<dyn GDriverInterface> {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (driver) is null")
    }

    /// The bool render property at `index`, read from `render_properties`.
    fn prop(&self, index: u32) -> bool {
        self.render_properties.borrow().as_ref().expect("SC4DrawContext +0x50 is null").bool_value(index)
    }

    /// The packed state bits.
    pub fn bits(&self) -> u32 {
        self.state.get().state
    }

    /// Writes the packed state bits, keeping the mask.
    pub fn set_bits(&self, v: u32) {
        let mut s = self.state.get();
        s.state = v;
        self.state.set(s);
    }

    /// Initialises the context. The default video mode is read even when querying it fails, so the values are zero bytes in that case.
    pub fn init(&self) {
        if self.initialized.get() {
            return;
        }
        let mode = self.drv().get_current_video_mode_info().unwrap_or_default();
        self.video_mode_byte_29.set(mode.raw[0x29]);
        self.video_mode_byte_2a.set(mode.raw[0x2a]);
        let n = u32::from_le_bytes(mode.raw[0x24..0x28].try_into().unwrap());
        self.texture_stages.set(n);
        let stages = n.max(2); // cmova: unsigned
        self.num_stages.set(stages);
        self.stages.borrow_mut().resize_with(stages as usize, StageInfo::new);
        {
            let mut c = self.highlight_colors.borrow_mut();
            c[0] = [1.0, 1.0, 1.0, 1.0];
            c[1] = [0.0, 1.0, 0.0, 1.0];
            c[2] = [1.0, 0.0, 0.0, 1.0];
            c[3] = [0.2, 0.2, 0.4, 0.6];
            c[4] = [0.66, 0.0, 0.0, 0.7];
            c[5] = [0.66, 0.0, 0.0, 1.0];
            c[6] = [0.5, 0.0, 0.0, 1.0];
            c[7] = [0.0, 0.37, 0.0, 1.0];
            c[8] = [0.5, 0.0, 0.0, 1.0];
            c[9] = [0.0, 0.7, 0.2, 0.3];
            c[10] = [0.7, 0.0, 0.2, 0.3];
        }
        let mut s = self.default_state.get();
        s.pack_render_state(true, true, true, false, false, 0, false, 3, 4, 5, 1, 0.5, 1, 1);
        self.default_state.set(s);
        let mut c = self.combiner.get();
        c.bytes[0] = 2; // movw $2, +0x118
        c.bytes[1] = 0;
        c.bytes[2] = 1;
        c.bytes[4] = 0; // movw $0x100, +0x11c
        c.bytes[5] = 1;
        self.combiner.set(c);
        let mut s = self.highlight_state.get();
        s.pack_render_state(true, false, true, false, true, 1, false, 3, 4, 5, 1, 0.5, 1, -1);
        self.highlight_state.set(s);
        let mut c = self.highlight_combiner.get();
        c.bytes[0] = 2; // movw $0x202, +0x12c
        c.bytes[1] = 2;
        c.bytes[2] = 0;
        c.bytes[4] = 1; // movw $0x201, +0x130
        c.bytes[5] = 2;
        c.bytes[6] = 0;
        self.highlight_combiner.set(c);
        self.initialized.set(true);
    }

    /// Shuts the context down.
    pub fn shutdown(&self) {
        // The renderer owns this context and the context points back at the renderer and what it owns: let go of all of it, initialized or not, or the whole renderer leaks.
        *self.renderer.borrow_mut() = None;
        *self.view_utilities.borrow_mut() = None;
        *self.terrain.borrow_mut() = None;
        *self.terrain_view.borrow_mut() = None;
        *self.lighting_manager.borrow_mut() = None;
        *self.camera_control.borrow_mut() = None;
        if !self.initialized.get() {
            return;
        }
        self.initialized.set(false);
        *self.render_properties.borrow_mut() = None;
    }

    /// Copies the 4x4 model-view matrix (64 bytes) into `out`.
    pub fn get_model_view_matrix(&self, out: &mut [f32; 16]) {
        *out = self.model_view.get();
    }

    /// Turns alpha testing on or off, stored as render state bit 3 and sent to the driver. When the no-alpha-test option is forced, `true` is treated as `false`.
    pub fn enable_alpha_test_flag(&self, on: bool) {
        if on && !self.prop(PROP_FORCE_NO_ALPHA_TEST) {
            if self.bits() & 8 != 0 {
                return;
            }
            self.drv().enable(0);
            self.set_bits(self.bits() | 8);
            return;
        }
        if self.bits() & 8 == 0 {
            return;
        }
        self.drv().disable(0);
        self.set_bits(self.bits() & !8);
    }

    /// Turns depth testing on or off (render state bit 2). The driver is called only when the value changes.
    pub fn enable_depth_test_flag(&self, on: bool) {
        if on {
            if self.bits() & 4 != 0 {
                return;
            }
            self.drv().enable(1);
            self.set_bits(self.bits() | 4);
        } else {
            if self.bits() & 4 == 0 {
                return;
            }
            self.drv().disable(1);
            self.set_bits(self.bits() & !4);
        }
    }

    /// Sets the model transform. If the pending flag is clear, the camera's view transform is captured first. The new transform is stored and multiplied into the captured view transform. The resulting model-view matrix is built and loaded into the driver, and the pending flag is cleared.
    pub fn set_model_transform(&self, t: &Transform) {
        if self.xform_dirty.get() == 0 {
            self.assign_view_xform();
        }
        self.xform_1ac.borrow_mut().assign(t);
        self.xform_1e4.borrow_mut().mul_assign(t);
        let mv = self.model_view_from_1e4();
        self.model_view.set(mv);
        self.drv().load_matrix(&mv);
        self.xform_dirty.set(0);
    }

    /// Turns blending on or off (render state bit 4). When the no-alpha-blend option is forced, `true` is treated as `false`.
    pub fn enable_blend_state_flag(&self, on: bool) {
        if on && !self.prop(PROP_FORCE_NO_ALPHA_BLEND) {
            if self.bits() & 0x10 != 0 {
                return;
            }
            self.drv().enable(4);
            self.set_bits(self.bits() | 0x10);
            return;
        }
        if self.bits() & 0x10 == 0 {
            return;
        }
        self.drv().disable(4);
        self.set_bits(self.bits() & !0x10);
    }

    /// Sets the blend source and destination factors, packed into bit fields. A value of -1 keeps the current factor.
    pub fn set_blend_func(&self, src: i32, dst: i32) {
        let v = self.bits();
        let cur_src = (v >> 13 & 0xf).cast_signed();
        let cur_dst = (v >> 17 & 0xf).cast_signed();
        if (cur_src == src || src == -1) && (dst == -1 || cur_dst == dst) {
            return;
        }
        let s = if src == -1 { cur_src } else { src };
        let d = if dst == -1 { cur_dst } else { dst };
        let v = (v & 0xffe0_1fff) | ((s.cast_unsigned() & 0xf) << 13);
        self.set_bits(((d.cast_unsigned() & 0xf) << 17) | v);
        self.drv().blend_func(s.cast_unsigned(), d.cast_unsigned());
    }

    /// Sets the texture environment mode for a stage. Stage 0 stores it in bits 25..27 and stage 1 in bits 29..31. Stage 1 reaches the driver only when the second stage is enabled. Other stages always reach it.
    pub fn set_tex_env_mode(&self, mode: i32, stage: i32) {
        if mode == -1 {
            return;
        }
        self.stages.borrow_mut()[stage.wrap::<usize>()].combiner.bytes[10] = 1;
        let v = self.bits();
        if stage == 0 {
            if (v >> 25 & 7).cast_signed() == mode {
                return;
            }
            self.set_bits((v & 0xf1ff_ffff) | ((mode.cast_unsigned() & 7) << 25));
        } else if stage == 1 {
            if v >> 29 == mode.cast_unsigned() {
                return;
            }
            self.set_bits((v & 0x1fff_ffff) | (mode.cast_unsigned()).wrapping_shl(29));
            if !self.prop(PROP_USE_SECOND_STAGE) {
                return;
            }
        }
        let d = self.drv();
        d.tex_stage(stage.cast_unsigned());
        d.tex_env_mode(0, 0, mode.cast_unsigned());
    }

    /// Sets the texture coordinate source for a stage. The cache is written even when the stage is unused.
    pub fn set_tex_coord(&self, source: i32, stage: i32) {
        let i = stage.wrap::<usize>();
        if stage == 0 || self.prop(PROP_USE_SECOND_STAGE) {
            let cur = self.stages.borrow()[i].tex_coord;
            if cur != source {
                let d = self.drv();
                d.tex_stage(stage.cast_unsigned());
                d.tex_stage_coord(source.cast_unsigned());
            }
        }
        self.stages.borrow_mut()[i].tex_coord = source;
    }

    /// Sets the texture transform matrix for a stage. Only stage 1 keeps a copy of the matrix, which the emulated second stage replays on stage 0.
    pub fn set_tex_transform4(&self, m: &Matrix4, stage: i32) {
        let flat: [f32; 16] = std::array::from_fn(|k| m.m[k / 4][k % 4]);
        if stage == 0 || self.prop(PROP_USE_SECOND_STAGE) {
            self.set_tex_coord(16, stage);
            let d = self.drv();
            d.tex_stage(stage.cast_unsigned());
            d.tex_stage_matrix(Some(&flat), 4, 2, 1);
        }
        let mut st = self.stages.borrow_mut();
        st[stage.wrap::<usize>()].has_transform = true;
        if stage != 1 {
            return;
        }
        st[1].transform = flat;
    }

    /// Stores the index buffer pointer for later indexed draws. The count is not stored.
    /// # Safety
    /// `indices` must stay valid until the indexed draws that read it.
    pub unsafe fn set_index_buffer(&self, _count: u32, indices: *const u16) {
        self.index_buffer.set(indices);
    }

    /// The pointer kept by `SetIndexBuffer`.
    pub fn index_buffer(&self) -> *const u16 {
        self.index_buffer.get()
    }

    /// Returns the lighting flag.
    pub fn get_lighting(&self) -> bool {
        self.lighting.get()
    }

    /// Sets the fog. Enabling also sends the fog mode (0, 2). The colour is sent only when one of its first three components changed, since the driver takes four. Start and end are sent unless they equal `f32::MAX`, which means no distance. Float comparisons use `!=`, so NaN always counts as changed.
    pub fn set_fog(&self, on: bool, color: Option<&[f32; 4]>, start: f32, end: f32) {
        if self.fog_enabled.get() != on {
            let d = self.drv();
            if on {
                d.enable(6);
                d.fog_mode(0, 2);
            } else {
                d.disable(6);
            }
            self.fog_enabled.set(on);
        }
        if let Some(c) = color {
            let cur = self.fog_color.get();
            if cur[0] != c[0] || cur[1] != c[1] || cur[2] != c[2] {
                self.drv().fog_values(1, &c[..]);
                self.fog_color.set([c[0], c[1], c[2]]);
            }
        }
        if start != UNSET && self.fog_start.get() != start {
            self.drv().fog_values(3, &[start]);
            self.fog_start.set(start);
        }
        if end == UNSET {
            return;
        }
        if self.fog_end.get() == end {
            return;
        }
        self.drv().fog_values(4, &[end]);
        self.fog_end.set(end);
    }

    /// Restores the default render state: the top of the pushed states if any, otherwise the default one.
    pub fn set_default_render_state(&self) {
        let top = self.state_stack.borrow().last().copied();
        match top {
            Some(s) => self.set_render_state(&s),
            None => self.set_render_state(&self.default_state.get()),
        }
    }

    /// Sets the render state for a highlight kind. This covers the highlight state, the colour as texture environment, the highlight combiner on stage 0 (also in the cache), and stage-0 environment mode 4. The function returns nothing.
    pub fn set_render_state_highlight(&self, kind: u32) {
        self.set_render_state(&self.highlight_state.get());
        let color = self.highlight_colors.borrow()[kind as usize];
        let d = self.drv();
        d.tex_env_values(0, 1, &color);
        let comb = self.highlight_combiner.get();
        d.set_combiner(&comb, 0);
        self.set_bits((self.bits() & 0xf1ff_ffff) | 0x0800_0000);
        self.stages.borrow_mut()[0].combiner = comb;
    }

    /// Sets the highlight from the attributes' second byte. Then the material's first layer is set on stage 0, if it has layers.
    pub fn set_render_state_highlight_material(&self, material: &Material, attrs: &[u32; 5]) {
        self.set_render_state_highlight((attrs[0] >> 8) & 0xff);
        if material.layer_count == 0 {
            return;
        }
        let layer = &material.layers[0];
        // The binding's first texture. A null binding crashes the original.
        let tex = layer.binding.as_ref().expect("cS3DMaterial +0x18 (binding) is null").texture(0);
        self.drv().set_texture(tex, 0);
        self.stages.borrow_mut()[0].texture = tex.cast_signed();
        self.set_tex_coord(i32::from(layer.b15), 0);
        self.set_tex_wrap_modes(i32::from(layer.bytes[0]), i32::from(layer.bytes[1]), 0);
        self.set_tex_filtering(i32::from(layer.bytes[2]), i32::from(layer.bytes[3]), 0);
    }

    /// Emulates the second texture stage on stage 0 when bit 28 is set. Stage 1's texture, coordinates, wrap, filtering and transform are copied onto stage 0. Depth function is set to 2 and alpha test is disabled. The blend selected by the stage-1 environment mode (bits 29..31) is applied.
    pub fn set_emulated_second_stage_render_state(&self) {
        if self.bits() & 0x1000_0000 == 0 {
            return;
        }
        let tex = self.stages.borrow()[1].texture;
        self.drv().set_texture(tex.cast_unsigned(), 0);
        self.stages.borrow_mut()[0].texture = tex;
        let coord = self.stages.borrow()[1].tex_coord;
        self.set_tex_coord(coord, 0);
        let wrap = self.stages.borrow()[1].wrap;
        self.set_tex_wrap_modes(wrap[0], wrap[1], 0);
        let filter = self.stages.borrow()[1].filter;
        self.set_tex_filtering(filter[1], filter[0], 0); // Filter values are passed swapped: element 1 is the first argument.
        let s1 = self.stages.borrow()[1].clone();
        if s1.has_transform {
            let t = s1.transform;
            let m = Matrix4 { m: std::array::from_fn(|r| std::array::from_fn(|c| t[r * 4 + c])) };
            self.set_tex_transform4(&m, 0);
        } else {
            self.clear_tex_transform(0);
        }
        if self.bits() & 0x380 != 0x100 {
            self.set_bits((self.bits() & 0xffff_fc7f) | 0x100);
            self.drv().depth_func(2);
        }
        let mut v = self.bits();
        if v & 8 != 0 {
            self.drv().disable(0);
            v = self.bits() & 0xffff_fff7;
            self.set_bits(v);
        }
        let blend = match (v >> 29) as u8 {
            0 => {
                self.set_tex_env_mode(0, 0);
                false
            }
            2 => {
                self.set_tex_env_mode(0, 0);
                self.set_blend_func(4, 5);
                true
            }
            1 => {
                self.set_blend_func(0, 2);
                true
            }
            _ => (v & 0x10) >> 4 != 0,
        };
        self.enable_blend_state_flag(blend);
    }

    /// Applies a packed render state. Bits under the mask that differ from the cache are sent to the driver after selecting stage 0, each group by its own call. The cache becomes the current value with the mask bits cleared and the new state OR'd in, so state bits outside the mask are kept too. Then stage 0 is reset: wrap 3/3, filtering 1/7, and no transform on stages 1 and 0.
    pub fn set_render_state(&self, state: &PackedRenderStateBits) {
        let cur = self.bits();
        let (new, mask) = (state.state, state.mask);
        let diff = (new ^ cur) & mask;
        if diff != 0 {
            let v = cur & !mask | new;
            self.set_bits(v);
            let d = self.drv();
            d.tex_stage(0);
            if diff & 1 != 0 {
                d.color_mask(v & 1 != 0);
            }
            if diff & 2 != 0 {
                d.depth_mask(v & 2 != 0);
            }
            if diff & 4 != 0 {
                if v & 4 == 0 {
                    d.disable(1);
                } else {
                    d.enable(1);
                }
            }
            if diff & 8 != 0 {
                if v & 8 != 0 && !self.prop(PROP_FORCE_NO_ALPHA_TEST) {
                    d.enable(0);
                } else {
                    d.disable(0);
                }
            }
            if diff & 0x10 != 0 {
                if v & 0x10 != 0 && !self.prop(PROP_FORCE_NO_ALPHA_BLEND) {
                    d.enable(4);
                } else {
                    d.disable(4);
                }
            }
            if diff & 0x20 != 0 {
                if v & 0x20 == 0 {
                    d.disable(5);
                } else {
                    d.enable(5);
                }
            }
            if diff & 0x40 != 0 {
                if v & 0x40 == 0 {
                    d.disable(3);
                } else {
                    d.enable(3);
                }
            }
            if diff & 0x380 != 0 {
                d.depth_func(v >> 7 & 7);
            }
            if diff & 0x1e0_1c00 != 0 {
                // Converts the 4-bit alpha reference to a float by multiplying by the reference scale.
                let reference = (v >> 21 & 0xf).cast_signed().to_f32_lossy() * ALPHA_REF_SCALE;
                d.alpha_func(v >> 10 & 7, reference);
            }
            if diff & 0x1f_e000 != 0 {
                d.blend_func(v >> 13 & 0xf, v >> 17 & 0xf);
            }
            if diff & 0xe00_0000 != 0 {
                d.tex_env_mode(0, 0, v >> 25 & 7);
            }
            if diff >= 0x1000_0000 && self.prop(PROP_USE_SECOND_STAGE) {
                d.tex_stage(1);
                if diff & 0x1000_0000 != 0 {
                    // Bit 4 of the byte at offset 0xdb, which is state bit 28.
                    if v & 0x1000_0000 == 0 {
                        d.disable(5);
                    } else {
                        d.enable(5);
                    }
                }
                if diff >= 0x2000_0000 {
                    d.tex_env_mode(0, 0, v >> 29);
                }
                d.tex_stage(0);
            }
        }
        self.set_tex_wrap_modes(3, 3, 0);
        self.set_tex_filtering(1, 7, 0);
        self.clear_tex_transform(1);
        self.clear_tex_transform(0);
    }

    /// Sets texture wrap modes for a stage. The stage keeps the values asked for, even when unused. The driver is told only for stage 0 or when the second stage is enabled. When forced repeat is on, both are sent as 3.
    pub fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32) {
        let i = stage.wrap::<usize>();
        if self.stages.borrow()[i].wrap == [s, t] {
            return;
        }
        if stage == 0 || self.prop(PROP_USE_SECOND_STAGE) {
            let d = self.drv();
            d.tex_stage(stage.cast_unsigned());
            let (ps, pt) = if self.prop(PROP_FORCE_TEXTURE_REPEAT) { (3, 3) } else { (s, t) };
            d.tex_parameter(0, 2, ps.cast_unsigned());
            d.tex_parameter(0, 3, pt.cast_unsigned());
        }
        self.stages.borrow_mut()[i].wrap = [s, t];
    }

    /// Sets texture filtering for a stage. `a` and `b` are stored in the stage's two filter fields and sent to driver parameters 0 and 1. Point sampling forces 0/0, otherwise bilinear forces 1/7.
    pub fn set_tex_filtering(&self, a: i32, b: i32, stage: i32) {
        let i = stage.wrap::<usize>();
        {
            let st = self.stages.borrow();
            if st[i].filter[1] == a && st[i].filter[0] == b {
                return;
            }
        }
        if stage == 0 || self.prop(PROP_USE_SECOND_STAGE) {
            let d = self.drv();
            d.tex_stage(stage.cast_unsigned());
            let (pa, pb) = if self.prop(PROP_FORCE_POINT_SAMPLING) {
                (0, 0)
            } else if self.prop(PROP_FORCE_BILINEAR) {
                (1, 7)
            } else {
                (a, b)
            };
            d.tex_parameter(0, 0, pa.cast_unsigned());
            d.tex_parameter(0, 1, pb.cast_unsigned());
        }
        let mut st = self.stages.borrow_mut();
        st[i].filter[1] = a;
        st[i].filter[0] = b;
    }

    /// Returns the camera's projection matrix transposed, so it is in the layout the driver loads.
    fn projection_transposed(&self) -> [f32; 16] {
        let p = self.with_camera(|c| *c.projection_matrix());
        std::array::from_fn(|k| p[(k % 4) * 4 + k / 4])
    }

    /// The camera. The original does not test it for null.
    fn with_camera<R>(&self, f: impl FnOnce(&mut super::scene_camera::Camera) -> R) -> R {
        let cam = self.camera.borrow().clone().expect("SC4DrawContext +0x58 (camera) is null");
        f(&mut cam.borrow_mut())
    }

    /// Copies the camera's view transform into the context's cached view transform. This bumps its counter, copies rotation, translation and scale, then copies its flags.
    fn assign_view_xform(&self) {
        let v = self.with_camera(|c| *c.view_xform());
        let mut x = self.xform_1e4.borrow_mut();
        x.generation = x.generation.wrapping_add(1);
        let r = &v.rot;
        let row = |i: usize| Vector3 { x: r[3 * i], y: r[3 * i + 1], z: r[3 * i + 2] };
        x.rot = Matrix3 { rows: [row(0), row(1), row(2)] };
        x.trans_scale = [v.trans[0], v.trans[1], v.trans[2], v.scale];
        x.flags = v.flags;
        if let Some(o) = self.world_origin.get() {
            // view * T(o): the translation grows by the view rotation (and scale, when the view is
            // scaled) applied to the origin. Flag bit 0 marks the translation as present, so a
            // model transform multiplied in later keeps it.
            let s = if x.flags & 2 == 0 { 1.0 } else { x.trans_scale[3] };
            let rows = x.rot.rows;
            for (t, r) in x.trans_scale[..3].iter_mut().zip(rows) {
                *t += ((r.x * o[0] + r.y * o[1]) + r.z * o[2]) * s;
            }
            x.flags |= 1;
        }
    }

    /// The model-view matrix from the `xform_1e4` transform, set by `ResetModelViewTransform` and
    /// `SetModelTransform`: the rotation transposed (column-major for the driver), times the scale
    /// `scale` when flag 2 is set, zeros in the last row, the translation and 1.
    fn model_view_from_1e4(&self) -> [f32; 16] {
        let x = self.xform_1e4.borrow();
        let r = &x.rot.rows;
        let s = x.trans_scale[3];
        let k = |v: f32| if x.flags & 2 == 0 { v } else { v * s };
        [
            k(r[0].x),
            k(r[1].x),
            k(r[2].x),
            0.0,
            k(r[0].y),
            k(r[1].y),
            k(r[2].y),
            0.0,
            k(r[0].z),
            k(r[1].z),
            k(r[2].z),
            0.0,
            x.trans_scale[0],
            x.trans_scale[1],
            x.trans_scale[2],
            1.0,
        ]
    }

    /// Stores the camera. When one is set, it loads the camera's projection matrix (transposed, via a temporary copy) into the projection matrix stack, then switches back to the model-view matrix, marks the model-view transform as needing a reload, and calls `reset_model_view_transform`.
    pub fn set_camera(&self, camera: Option<Rc<RefCell<super::scene_camera::Camera>>>) {
        let has_camera = camera.is_some();
        *self.camera.borrow_mut() = camera;
        if !has_camera {
            return;
        }
        let proj = self.projection_transposed();
        let d = self.drv();
        d.matrix_mode(1);
        d.load_matrix(&proj);
        d.matrix_mode(0);
        self.xform_dirty.set(0);
        self.reset_model_view_transform();
    }

    /// Only runs when the model-view transform is marked as needing a reload. It takes the camera's view transform, builds the matrix from it (scaled when flag bit 1 is set), loads it as the model-view matrix, and clears the mark.
    pub fn reset_model_view_transform(&self) {
        if self.xform_dirty.get() != 0 {
            return;
        }
        self.assign_view_xform();
        let mv = self.model_view_from_1e4();
        self.model_view.set(mv);
        self.drv().load_matrix(&mv);
        self.xform_dirty.set(1);
    }

    /// Marks the model-view transform as needing a reload.
    pub fn set_model_view_transform_changed(&self) {
        self.xform_dirty.set(0);
    }

    /// Binds the texture on the driver for stage 0, or for any stage when a second stage is enabled. The stage's stored texture id is always updated.
    pub fn set_texture(&self, texture: i32, stage: i32) {
        if stage == 0 || self.prop(PROP_USE_SECOND_STAGE) {
            self.drv().set_texture(texture.cast_unsigned(), stage.cast_unsigned());
        }
        self.stages.borrow_mut()[stage.wrap::<usize>()].texture = texture;
    }

    /// Sets the vertex buffer by passing `format` and `data` to interleaved-array setup with offset 0. The `_count` argument is unused.
    /// # Safety
    /// `data` must stay valid until the draw that reads it (the driver keeps the pointer).
    pub unsafe fn set_vertex_buffer(&self, format: u32, _count: u32, data: *const u8) {
        // SAFETY: the caller keeps `data` valid until the draw that reads it (this fn's contract); the driver
        // only stores the pointer.
        unsafe { self.drv().interleaved_arrays(format, 0, data) }
    }

    /// Draws `count` vertices of `prim` from client-side vertex data: sets interleaved arrays of `format` from `data` at offset 0, then draws starting at vertex 0.
    /// # Safety
    /// `data` must hold `count` vertices of `format`.
    pub unsafe fn draw_prims_buffer(&self, prim: u32, format: u32, count: u32, data: *const u8) {
        let d = self.drv();
        // SAFETY: the caller guarantees `data` holds `count` vertices of `format` (this fn's contract).
        unsafe { d.interleaved_arrays(format, 0, data) };
        d.draw_arrays(prim, 0, count.cast_signed());
    }

    /// Draws `count` primitives of type `prim` starting at vertex `first`.
    pub fn draw_prims(&self, prim: u32, first: i32, count: i32) {
        self.drv().draw_arrays(prim, first, count);
    }

    /// Draws `count` indexed primitives of type `prim`, reading the indices as unsigned 16-bit values.
    pub fn draw_prims_indexed(&self, prim: u32, count: i32, indices: &[u16]) {
        self.drv().draw_elements(prim, count, graphic::simgl::driver::GDIndices::U16(indices));
    }

    /// When a shade is set, restores the colour multiplier from the stored shade components and clears the shade flag.
    pub fn reset_shade(&self) {
        if self.shade_set.get() == 0 {
            return;
        }
        let [r, g, b] = self.shade.get();
        self.drv().color_multiplier(r, g, b);
        self.shade_set.set(0);
    }

    /// Resets every texture stage to its defaults: the texture is unbound, the coordinate set is 0, the transform is identity, and the wrap and filter values are all bits set (`0xffffffff`). The combiner is reset to its default, and the texture matrix is set to identity.
    /// The stored render-state bits are set to the complement of their defaults, so the next `SetRenderState` with defaults reapplies every bit.
    pub fn set_default_render_state_unilaterally(&self) {
        let n = self.stages.borrow().len();
        let d = self.drv();
        for i in 0..n {
            d.tex_stage(i.trunc::<u32>());
            d.tex_stage_matrix(None, 3, 2, 1);
            d.tex_stage_coord(0);
        }
        for st in self.stages.borrow_mut().iter_mut() {
            *st = StageInfo::new();
        }
        let def = self.default_state.get();
        self.set_bits(!def.state);
        self.set_render_state(&def);
    }

    /// Does nothing when the offset is already the current one. Otherwise it stores the new offset, sets the camera's depth offset to the offset multiplied by the value of property 16 (as a float), and reloads the transposed projection matrix.
    pub fn set_depth_offset(&self, offset: i32) {
        if self.depth_offset.get() == offset {
            return;
        }
        self.depth_offset.set(offset);
        let scale = self.render_properties.borrow().as_ref().expect("SC4DrawContext +0x50 is null").int_value(16);
        self.with_camera(|c| c.set_depth_offset(offset.wrapping_mul(scale).to_f32_lossy()));
        let d = self.drv();
        d.matrix_mode(1);
        let proj = self.projection_transposed();
        d.load_matrix(&proj);
        d.matrix_mode(0);
    }

    /// Only runs when the model-view transform is clean. It takes the camera's view transform, uses its rotation and translation (ignoring scale) as a row-major 4x4, and multiplies it by `m`. The result is stored transposed and loaded as the model-view matrix, and the transform is marked as needing a reload.
    pub fn set_model_transform_matrix(&self, m: &Matrix4) {
        if self.xform_dirty.get() == 0 {
            self.assign_view_xform();
        }
        let mut l = {
            let x = self.xform_1e4.borrow();
            let r = &x.rot.rows;
            let t = &x.trans_scale;
            Matrix4 {
                m: [
                    [r[0].x, r[0].y, r[0].z, t[0]],
                    [r[1].x, r[1].y, r[1].z, t[1]],
                    [r[2].x, r[2].y, r[2].z, t[2]],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            }
        };
        l.mul_assign_matrix(m);
        // Stored transposed (the copy loop reads `l[j][i]` into `mv[i][j]`), column-major.
        let mv: [f32; 16] = std::array::from_fn(|k| l.m[k % 4][k / 4]);
        self.model_view.set(mv);
        self.drv().load_matrix(&mv);
        self.xform_dirty.set(0);
    }

    /// Only acts when the stage has a texture transform: resets its texture coordinates to 0, selects the stage, and resets its texture matrix to identity. Unlike `set_tex_coord`, it does not check the second-stage flag, and the stored matrix copy is kept.
    pub fn clear_tex_transform(&self, stage: i32) {
        let i = stage.wrap::<usize>();
        if !self.stages.borrow()[i].has_transform {
            return;
        }
        self.set_tex_coord(0, stage);
        let d = self.drv();
        d.tex_stage(stage.cast_unsigned());
        d.tex_stage_matrix(None, 3, 2, 1);
        self.stages.borrow_mut()[i].has_transform = false;
    }

    /// Sets the driver's alpha multiplier to `alpha`.
    pub fn set_transparency(&self, alpha: f32) {
        self.drv().alpha_multiplier(alpha);
    }

    /// Resets the driver's alpha multiplier to 1.0.
    pub fn reset_transparency(&self) {
        self.drv().alpha_multiplier(1.0);
    }

    /// Sets the colour multiplier to the given colour times the stored shade, and marks the shade as set.
    pub fn set_shade(&self, c: &Vector3) {
        let [r, g, b] = self.shade.get();
        self.drv().color_multiplier(c.x * r, c.y * g, c.z * b);
        self.shade_set.set(1);
    }

    /// Sets the colour multiplier to the given colour directly, without applying the stored shade, and marks the shade as set.
    pub fn set_self_lit_shade(&self, c: &Vector3) {
        self.drv().color_multiplier(c.x, c.y, c.z);
        self.shade_set.set(1);
    }

    /// Sets the stage-0 texture environment colour on the driver.
    pub fn set_tex_color(&self, color: &[f32; 4]) {
        self.drv().tex_env_values(0, 1, color);
    }

    /// Does nothing when the function is unchanged or -1 and the reference is -1.0 or unchanged. Otherwise a function of -1 keeps the current one, and the state records the function and a 4-bit reference (rounded to nearest even, in 15 steps). The driver receives the full float reference rather than the rounded value.
    pub fn set_alpha_func(&self, func: i32, reference: f32) {
        let ecx = self.bits();
        let cur_func = (ecx >> 10 & 7).cast_signed();
        let cur_ref = (ecx >> 21 & 0xf).cast_signed().to_f32_lossy() * ALPHA_REF_SCALE;
        if (cur_func == func || func == -1) && (reference == -1.0 || cur_ref == reference) {
            return;
        }
        let f = if func == -1 { cur_func } else { func };
        // cmpneqss: the argument unless it is -1.0 (a NaN counts as "not equal").
        let r = if reference == -1.0 { cur_ref } else { reference };
        let nib = (r * 15.0 + 12582912.0).to_bits() & 0xf;
        let v = (ecx & 0xfe1f_e3ff) | ((f.cast_unsigned() & 7) << 10) | (nib << 21);
        self.set_bits(v);
        self.drv().alpha_func(f.cast_unsigned(), r);
    }

    /// Sends the combiner to the driver for the given stage. The state bits for that stage are set to mode 4 (bits 25..27 for stage 0, bits 29..31 for stage 1), and the 12 combiner bytes are stored in the stage record.
    pub fn set_tex_combiner(&self, combiner: &GDCombiner, stage: i32) {
        self.drv().set_combiner(combiner, stage.cast_unsigned());
        match stage {
            0 => self.set_bits((self.bits() & 0xf1ff_ffff) | 0x0800_0000),
            1 => self.set_bits((self.bits() & 0x1fff_ffff) | 0x8000_0000),
            _ => {}
        }
        self.stages.borrow_mut()[stage.wrap::<usize>()].combiner = *combiner;
    }
}

impl DrawContext {
    /// Stores the four floats of `color` into the highlight colour at `index`. The index is not checked.
    pub fn set_highlight_color(&self, index: u32, color: &[f32; 4]) {
        self.highlight_colors.borrow_mut()[index as usize] = *color;
    }

    /// Only acts on a change. Turning lighting off sets the colour multiplier to (1, 1, 1). Turning it on takes the global light from the lighting manager as the shade if one exists, then applies that shade as the colour multiplier. The lighting flag is updated to `on`.
    pub fn set_lighting(&self, on: bool) {
        if self.lighting.get() == on {
            return;
        }
        if !on {
            self.drv().color_multiplier(1.0, 1.0, 1.0);
            self.lighting.set(on);
            return;
        }
        let lm = self.lighting_manager.borrow().clone();
        if let Some(lm) = lm {
            let s = self.shade.get();
            let mut v = Vector3 { x: s[0], y: s[1], z: s[2] };
            lm.get_global_light(&mut v);
            self.shade.set([v.x, v.y, v.z]);
        }
        let s = self.shade.get();
        self.drv().color_multiplier(s[0], s[1], s[2]);
        self.lighting.set(on);
    }

    /// Sets the colour-mask state bit and updates the driver's colour mask, but only when the value changes.
    pub fn enable_color_mask_flag(&self, on: bool) {
        let has = self.bits() & 1 != 0;
        if on == has {
            return;
        }
        self.drv().color_mask(on);
        self.set_bits(if on { self.bits() | 1 } else { self.bits() & !1 });
    }

    /// Sets the depth-mask state bit and updates the driver's depth mask, but only when the value changes.
    pub fn enable_depth_mask_flag(&self, on: bool) {
        let has = self.bits() & 2 != 0;
        if on == has {
            return;
        }
        self.drv().depth_mask(on);
        self.set_bits(if on { self.bits() | 2 } else { self.bits() & !2 });
    }

    /// Does nothing when `func` is -1 or already the current function. Otherwise it records the function in the state bits and sets the driver's depth function.
    pub fn set_depth_func(&self, func: i32) {
        if func == -1 || ((self.bits() >> 7) & 7).cast_signed() == func {
            return;
        }
        self.set_bits((self.bits() & 0xffff_fc7f) | (((func & 7).cast_unsigned()) << 7));
        self.drv().depth_func(func.cast_unsigned());
    }
}

// The state flags TerrainView3D (M-avenue-02) and Render3D call.
impl DrawContext {
    /// Updates the texture-state flag for the given stage on the driver. Stage 0 and stage 1 use separate flags, and stage 1 only reaches the driver when a second stage is enabled. Other stages are enabled directly on the driver and ignored when disabled. Disabling stage 0 (or any lower stage) also clears stage 1.
    pub fn enable_texture_state_flag(&self, on: bool, stage: i32) {
        if on {
            if stage <= 1 {
                if self.bits() & 0x20 == 0 {
                    self.set_bits(self.bits() | 0x20);
                    let d = self.drv();
                    d.tex_stage(0);
                    d.enable(5);
                }
                if stage != 1 || self.bits() & 0x1000_0000 != 0 {
                    return;
                }
                self.set_bits(self.bits() | 0x1000_0000);
                if !self.prop(PROP_USE_SECOND_STAGE) {
                    return;
                }
            }
            let d = self.drv();
            d.tex_stage(stage.cast_unsigned());
            d.enable(5);
            return;
        }
        if stage > 0 {
            if stage != 1 {
                return;
            }
        } else if self.bits() & 0x20 != 0 {
            let d = self.drv();
            d.tex_stage(0);
            d.disable(5);
            self.set_bits(self.bits() & 0xffff_ffdf);
        }
        if self.bits() & 0x1000_0000 == 0 {
            return;
        }
        if self.prop(PROP_USE_SECOND_STAGE) {
            let d = self.drv();
            d.tex_stage(1);
            d.disable(5);
        }
        self.set_bits(self.bits() & 0xefff_ffff);
    }

    /// Sets the cull-face state bit and updates the driver's cull-face state.
    pub fn enable_cull_face_flag(&self, on: bool) {
        let v = self.bits();
        if on {
            if v & 0x40 != 0 {
                return;
            }
            self.drv().enable(3);
            self.set_bits(self.bits() | 0x40);
        } else {
            if v & 0x40 == 0 {
                return;
            }
            self.drv().disable(3);
            self.set_bits(self.bits() & !0x40);
        }
    }

    /// Draws `count` indices of `prim` as unsigned 16-bit indices, starting at `first` within the index buffer set by `SetIndexBuffer`.
    /// # Safety
    /// The `SetIndexBuffer` pointer must still hold `first + count` indices.
    pub unsafe fn draw_prims_indexed_range(&self, prim: u32, first: i32, count: i32) {
        let p = self.index_buffer.get();
        let idx = if count <= 0 {
            &[][..]
        } else {
            // SAFETY: the caller guarantees the `SetIndexBuffer` pointer holds `first + count` indices (this fn's
            // contract), so the offset stays inside that allocation.
            let start = unsafe { p.offset(first as isize) };
            // SAFETY: `start..start + count` are initialised u16 indices inside the same buffer (contract above),
            // and nothing writes the buffer while the draw below reads the slice.
            unsafe { std::slice::from_raw_parts(start, count.wrap::<usize>()) }
        };
        self.drv().draw_elements(prim, count, graphic::simgl::driver::GDIndices::U16(idx));
    }

    /// Draws nothing when the mesh has no vertices (null data or zero count). Otherwise it sets the interleaved vertex arrays, then draws each primitive: without indices it draws arrays starting at `first`, and with indices it records the index data and draws elements from `first * 2` bytes into it.
    pub fn render_mesh(&self, mesh: &super::model_data::ModelMesh) {
        let Some(va) = mesh.vertices.as_deref() else { return };
        if va.count == 0 {
            return;
        }
        // The driver reads the vertices at the format's standard stride: only the vertices the data really holds may be drawn.
        let stride = graphic::simgl_help::vertex_format::standard_vf_stride(va.format).cast_unsigned() as usize;
        let held = va.data.len().checked_div(stride).unwrap_or(usize::MAX);
        let vertices = usize::from(va.count).min(held);
        let d = self.drv();
        // SAFETY: the vertex data lives in the mesh for the draws below.
        unsafe { d.interleaved_arrays(va.format, 0, va.data.as_ptr()) };
        let prims = &mesh.prims.as_deref().expect("cS3DMesh +0x10 (primitives) is null").prims;
        match mesh.indices.as_ref() {
            None => {
                for p in prims {
                    if (p.first as usize).checked_add(p.count as usize).is_some_and(|end| end <= vertices) {
                        d.draw_arrays(p.prim_type, p.first.cast_signed(), p.count.cast_signed());
                    }
                }
            }
            Some(ia) => {
                self.index_buffer.set(ia.indices.as_ptr());
                let max_index = self.index_bounds.borrow_mut().max_index(ia);
                for p in prims {
                    // A primitive that leaves the index array, or names a vertex that is not there, is not drawn.
                    let Some(idx) = indexed_prim_indices(&ia.indices, p, vertices, max_index) else { continue };
                    d.draw_elements(p.prim_type, p.count.cast_signed(), graphic::simgl::driver::GDIndices::U16(idx));
                }
            }
        }
    }
}

impl Default for DrawContext {
    fn default() -> Self {
        Self::new()
    }
}

// Returns a new strong count of the `Arc::into_raw` pointer held in a mesh slot (null = none).

/// A new strong count of the `Arc::into_raw` pointer in a `ModelMesh` slot (null = none), as in
/// `av_scene3d::model_processor`.
///
/// # Safety
/// `p` is null or an `Arc::into_raw::<T>` pointer whose slot owns a strong count (the
/// `ModelMesh` contract; B0304 was a slot that only borrowed it).
unsafe fn mesh_arc_of<T>(p: *mut std::ffi::c_void) -> Option<std::sync::Arc<T>> {
    if p.is_null() {
        return None;
    }
    let p = p as *const T;
    // SAFETY: `p` is a non-null `Arc::into_raw::<T>` pointer whose slot owns a strong count (this fn's contract);
    // the increment gives the returned Arc its own count.
    unsafe { std::sync::Arc::increment_strong_count(p) };
    // SAFETY: same pointer, and the count added just above is the one the returned Arc consumes.
    Some(unsafe { std::sync::Arc::from_raw(p) })
}

/// The av_scene3d `ModelMesh` behind a `MeshAndMaterialInterface::Mesh(i)` pointer (same three arrays).
// Safe wrapper by design: the pointers come from live mesh-and-material instances that outlive the draw.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn res_mesh_of(m: *mut crate::ModelMesh) -> super::model_data::ModelMesh {
    assert!(!m.is_null(), "cIS3DMeshAndMaterial::Mesh returned null");
    // SAFETY: `m` is non-null (asserted above) and points at a live mesh slot set owned by the implementer.
    let m = unsafe { &*m };
    // SAFETY: the implementers keep `Arc::into_raw` pointers (or null) in the three slots, each owning a count.
    let vertices = unsafe { mesh_arc_of(m.vertices) };
    // SAFETY: as above, for the primitives pointer.
    let indices = unsafe { mesh_arc_of(m.indices) };
    // SAFETY: as above, for the primitives pointer.
    let prims = unsafe { mesh_arc_of(m.primitives) };
    super::model_data::ModelMesh { vertices, indices, prims }
}

/// The `Material` behind a `MeshAndMaterialInterface::Material(i)` pointer.
// Safe wrapper by design: the pointers come from live mesh-and-material instances that outlive the draw.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn res_material_of<'a>(p: *mut crate::Material) -> &'a Material {
    // SAFETY: the pointer is into the mesh-and-material's materials, alive during the draw.
    unsafe { &*p }
}

impl DrawContext {
    /// Applies the render state of a material. Used with a material pointer from a mesh-and-material instance, for callers that walk the meshes themselves, such as underground occupants.
    pub fn set_render_state_material_ptr(&self, p: *mut crate::Material, attrs: &[u32; 5]) {
        self.set_render_state_material(res_material_of(p), attrs);
    }

    /// Renders a mesh given by pointer, taken from a mesh-and-material instance.
    pub fn render_mesh_ptr(&self, m: *mut crate::ModelMesh) {
        self.render_mesh(&res_mesh_of(m));
    }

    pub fn drv_(&self) -> Rc<dyn graphic::simgl::driver::GDriverInterface> {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (driver) is null")
    }

    /// The bool render property at `index`, read from `render_properties`, whose records hold
    /// the value in their 0x38 field.
    pub fn bool_prop(&self, index: u32) -> bool {
        self.render_properties.borrow().as_ref().expect("SC4DrawContext +0x50 is null").bool_value(index)
    }

    /// The light starts at zero. If there is no lighting manager, or its model-light lookup fails, the context's shade is used instead. The result is multiplied by `color` when one is given, then set as the colour multiplier, and the shade is marked as set.
    pub fn set_model_shade(
        &self,
        instance: Option<&Rc<dyn crate::ModelInstanceInterface>>,
        color: Option<&crate::Vector3>,
    ) {
        let mut light = crate::Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let lm = self.lighting_manager.borrow().clone();
        let lit = match &lm {
            None => false,
            Some(lm) => lm.get_model_light(instance, &mut light),
        };
        if !lit {
            let s = self.shade.get();
            light = crate::Vector3 { x: s[0], y: s[1], z: s[2] };
        }
        if let Some(c) = color {
            light.x *= c.x;
            light.y *= c.y;
            light.z *= c.z;
        }
        self.drv_().color_multiplier(light.x, light.y, light.z);
        self.shade_set.set(1);
    }

    /// Builds the material's render state, adjusted by the attribute flags: bit 3 fades colour, bit 1 fades alpha, and bits 4 and 5 disable depth and set depth function 4. It sets that state. When material flag 0x20 is set, each layer sets its texture (stage 0, or every stage when a second stage is enabled), stage cache, coordinates, wrap, filtering, combiner (env mode 4), env mode, and texture transform. When layer flag bit 0 is set, the transform scales by the reciprocal of the layer's scale value and offsets by the context's stored texture offsets.
    /// A layer count above 2 would read past the material's 80 bytes; here the index panics instead.
    pub fn set_render_state_material(&self, m: &Material, attrs: &[u32; 5]) {
        let af = attrs[0].trunc::<u8>();
        let mut depth_test = af & 0x10 == 0;
        // Scales the byte to the 0..1 range by dividing by 255.
        let mut alpha_ref = (f64::from(m.b8) * (1.0 / 255.0)).to_f32_lossy();
        let alpha = f32::from_bits(attrs[4]);
        let fade;
        if af & 8 == 0 {
            fade = af & 2 != 0;
            if fade && alpha < 1.0 {
                alpha_ref *= alpha;
                self.drv_().alpha_multiplier(alpha);
            }
        } else {
            self.drv_().color_multiplier(alpha, alpha, alpha);
            fade = false;
        }
        let flags = u32::from(m.flags);
        let mut depth_mask = false;
        if af & 0x30 == 0 {
            depth_mask = (flags.trunc::<u8>()) >> 7 != 0;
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
        let mut st = PackedRenderStateBits::default();
        st.pack_render_state(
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
        self.set_render_state(&st);
        if flags & 0x20 == 0 {
            return;
        }
        let mut i = 0u32;
        while i < u32::from(m.layer_count) {
            let layer = &m.layers[i as usize];
            // The binding's first texture. A null binding crashes the original.
            let tex = layer.binding.as_ref().expect("cS3DMaterial layer +0x18 (binding) is null").texture(0);
            if i == 0 || self.bool_prop(11) {
                self.drv_().set_texture(tex, i);
            }
            self.stages.borrow_mut()[i as usize].texture = tex.cast_signed();
            let stage = i.cast_signed();
            self.set_tex_coord(i32::from(layer.b15), stage);
            self.set_tex_wrap_modes(i32::from(layer.bytes[0]), i32::from(layer.bytes[1]), stage);
            self.set_tex_filtering(i32::from(layer.bytes[2]), i32::from(layer.bytes[3]), stage);
            if layer.b14 == 4 {
                // Sets the texture combiner for this stage.
                self.set_tex_combiner(&self.combiner.get(), stage);
            }
            self.set_tex_env_mode(i32::from(layer.b14), stage);
            if layer.b16 & 1 == 0 {
                self.clear_tex_transform(stage);
            } else {
                let inv = 1.0f32 / layer.scale;
                let x = self.xform_1e4.borrow();
                let mut t = crate::Matrix4::default();
                t.m[0][0] = inv;
                t.m[1][1] = -inv;
                t.m[3][0] = -(x.trans_scale[0] * inv);
                t.m[3][1] = x.trans_scale[1] * inv;
                drop(x);
                self.set_tex_transform4(&t, stage);
            }
            i += 1;
        }
    }
}
#[cfg(test)]
mod tests_draw_context;
#[cfg(test)]
mod tests_index_bounds;

#[cfg(test)]
mod tests_mesh_bounds {
    use super::*;
    use crate::s3dlib::model_data::{BoundingBox, IndexArray, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray};
    use std::sync::Arc;

    fn mesh(indices: Option<Vec<u16>>, first: u32, count: u32) -> ModelMesh {
        let stride = graphic::simgl_help::vertex_format::standard_vf_stride(2).cast_unsigned() as usize;
        ModelMesh {
            vertices: Some(Arc::new(VertexArray {
                format: 2,
                stride: u16::try_from(stride).unwrap(),
                count: 3,
                data: vec![0; stride * 3],
                bbox: BoundingBox::EMPTY,
            })),
            indices: indices.map(|indices| Arc::new(IndexArray { indices })),
            prims: Some(Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 0, first, count }] })),
        }
    }

    #[test]
    fn render_mesh_prim_first_past_indices_does_not_panic() {
        let c = DrawContext::new();
        *c.driver.borrow_mut() = Some(graphic::wgpu_driver::WgpuDriver::new_null_ready(64, 64));
        c.render_mesh(&mesh(Some(vec![0, 1, 2]), 100, 3));
        c.render_mesh(&mesh(Some(vec![0, 1, 2]), u32::MAX, u32::MAX));
        c.render_mesh(&mesh(Some(vec![0, 1, 60_000]), 0, 3));
        c.render_mesh(&mesh(None, u32::MAX, 3));
        c.render_mesh(&mesh(None, 0, 60_000));
        c.render_mesh(&mesh(Some(vec![0, 1, 2]), 0, 3));
    }
}
