//! The model's field layout (offsets within the model object): the base model instance comes first, the flag at 0x34 is 1, the world bounds min is at 0x38 and max at 0x44, and 0xffff sits at 0x50. The first texture set has its world size at 0x60, five ids at 0x64, its binding at 0x78 and data at 0x80..0x200. The second set has its world size at 0x200, ids at 0x204 and binding at 0x218.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{BoundingBox, TextureBindingRef, Vector3};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::cast::*;

use crate::lot_retaining_wall_model::{binding_first_id, renderer_get_draw_context};

/// Sort value returned when there is no texture: -377083210 (0xe9862ab6).
pub const SORT_VALUE_NO_TEXTURE: u32 = 0xe986_2ab6;
/// Fallback texture ids used when a set has no texture id: `zoom + 1777467392` for the first set (offset 0x64) and `zoom + 152183311` for the second (offset 0x204).
pub const FALLBACK_TEXTURE_BASE: [u32; 2] = [0x69f2_0000, 0x0912_220f];

thread_local! {
    /// Set once the shared packed render state has been initialised.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    /// Shared packed render state, set up once and applied when drawing.
    static PACKED_RENDER_STATE: Cell<PackedRenderStateBits> = const { Cell::new(PackedRenderStateBits { state: 0, mask: 0 }) };
}

/// The shared packed render state.
pub fn packed_render_state() -> PackedRenderStateBits {
    PACKED_RENDER_STATE.with(std::cell::Cell::get)
}

/// FoundationModel.
pub struct FoundationModel {
    pub basic: ModelInstanceBasic,
    st: Cell<FoundationState>,
    /// The texture bindings at offsets 0x78 and 0x218 are shared references; dropping one releases it.
    textures: RefCell<[Option<Rc<TextureBindingRef>>; 2]>,
}

/// Plain-data per-instance state of the foundation model.
#[derive(Clone, Copy)]
struct FoundationState {
    flag_34: u8,
    /// Zoom and rotation, stored as signed bytes. Both start at -1 when the struct is constructed.
    zoom_rotation: [i8; 2],
    /// One flag per zoom, set by `DoZoomChange`. Flags start at zero.
    zoom_ready: [u8; 5],
    /// The visible edges (offsets 0x58 and 0x5c), refreshed from the view; they start at 0 and 1.
    edges: [i32; 2],
    /// The minimum and the maximum.
    bounds: BoundingBox,
    texture_world_size: [f32; 2],
    texture_ids: [[u32; 5]; 2],
    /// Four quads of the sides, one per edge, and the top quad.
    vertices: [[FoundationVertex; 4]; 5],
}

impl Default for FoundationState {
    /// Bounds min (1, 1, 1) and max (0, 0, 0), both texture world sizes at 16.0, flag at 1, everything else zeroed.
    fn default() -> Self {
        FoundationState {
            flag_34: 1,
            zoom_rotation: [-1, -1],
            zoom_ready: [0; 5],
            edges: [0, 1],
            bounds: BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } },
            texture_world_size: [16.0, 16.0],
            texture_ids: [[0; 5]; 2],
            vertices: [[FoundationVertex::default(); 4]; 5],
        }
    }
}

/// One vertex of the foundation (vertex format 10): position, color bytes,
/// texture u/v.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct FoundationVertex {
    pub pos: [f32; 3],
    pub color: [u8; 4],
    pub uv: [f32; 2],
}

/// Per-edge direction vectors (x and z components, y is 0), stored as float bit patterns. They are copied here because the view utilities live in a higher crate than this one.
const EDGE_X: [u32; 4] = [0x00000000, 0x3f800000, 0x00000000, 0xbf800000];
const EDGE_Z: [u32; 4] = [0xbf800000, 0x00000000, 0x3f800000, 0x00000000];

impl Default for FoundationModel {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FoundationModel {
    /// On drop, the binding at 0x78 is released first, then the one at 0x218, and then the base instance's fields are dropped.
    fn drop(&mut self) {
        let t = self.textures.get_mut();
        drop(t[0].take());
        drop(t[1].take());
    }
}

impl FoundationModel {
    /// Starts with bounds min (1, 1, 1) and max (0, 0, 0), both texture world sizes at 16.0, all ids, bindings and data zeroed, and the flag at offset 0x34 set to 1. Allocation is handled by Box/Rc here.
    pub fn new() -> Self {
        FoundationModel {
            basic: ModelInstanceBasic::new(),
            st: Cell::new(FoundationState::default()),
            textures: RefCell::new([None, None]),
        }
    }

    pub fn f34(&self) -> u8 {
        self.st.get().flag_34
    }

    /// The texture ids.
    pub fn texture_ids(&self) -> [[u32; 5]; 2] {
        self.st.get().texture_ids
    }

    /// The world sizes.
    pub fn texture_world_size(&self) -> [f32; 2] {
        self.st.get().texture_world_size
    }

    /// Puts standalone bindings whose first texture ids are `t` into the texture slots (tests).
    pub fn set_textures_raw(&self, t: [Option<u32>; 2]) {
        let b = |t: Option<u32>| {
            t.map(|id| {
                Rc::new(av_scene3d::texture_binding::TextureBindingRef::standalone(vec![id])) as Rc<TextureBindingRef>
            })
        };
        *self.textures.borrow_mut() = [b(t[0]), b(t[1])];
    }

    /// The texture bindings.
    pub fn textures(&self) -> [Option<Rc<TextureBindingRef>>; 2] {
        self.textures.borrow().clone()
    }

    /// Does nothing without a renderer (`SL::spRenderer`). Otherwise it calls `GetDrawContext` on the renderer (result unused) and stores `PackRenderState(1, 1, 1, 0, 0, 1, 0, 3, -1, -1, -1, -1.0f, 1, -1)` as the packed render state.
    pub fn setup_packed_render_state() {
        let Some(r) = ctx().try_renderer() else { return };
        renderer_get_draw_context(&*r);
        PACKED_RENDER_STATE.with(|c| {
            let mut s = c.get();
            s.pack_render_state(true, true, true, false, false, 1, false, 3, -1, -1, -1, -1.0, 1, -1);
            c.set(s);
        });
    }

    /// Does nothing when the zoom is unchanged. Otherwise, for the first set (binding at 0x78, ids at 0x64) and then the second (binding at 0x218, ids at 0x204), the old binding is released. If the new zoom's id is not 0, it is looked up with the texture binding factory's `GetBinding(id)` (vtable slot 5, offset 0x28). If there is no binding, the id becomes `zoom + FALLBACK_TEXTURE_BASE[set]` and that one is requested.
    /// The factory comes from `SL::spTextureBindingFactory`, a service handle, rather than a service lookup released at the end. Looking up an id with no factory available panics.
    pub fn setup_textures(&self, old_zoom: i32, new_zoom: i32) {
        if old_zoom == new_zoom {
            return;
        }
        let factory = ctx().try_texture_binding_factory();
        let z = new_zoom.wrap::<usize>();
        for set in 0..2 {
            let old = self.textures.borrow_mut()[set].take();
            drop(old);
            let mut st = self.st.get();
            let id = st.texture_ids[set][z];
            if id == 0 {
                continue;
            }
            let f = factory.as_ref().expect("cIS3DTextureBindingFactory (a null call in the original)");
            let mut b = f.get_binding_by_id(id);
            if b.is_none() {
                let fallback = (new_zoom.cast_unsigned()).wrapping_add(FALLBACK_TEXTURE_BASE[set]);
                st.texture_ids[set][z] = fallback;
                self.st.set(st);
                b = f.get_binding_by_id(fallback);
            }
            self.textures.borrow_mut()[set] = b;
        }
    }

    /// Picking always returns 0.
    pub fn pick(&self) -> u32 {
        0
    }

    /// Writes the world bounds into the output box.
    pub fn get_world_bounds(&self, out: &mut BoundingBox) {
        *out = self.st.get().bounds;
    }

    /// Sets the world bounds from the given box.
    pub fn set_world_bounds(&self, b: &BoundingBox) {
        let mut st = self.st.get();
        st.bounds = *b;
        self.st.set(st);
    }

    /// Sort value: the first dword of the first texture binding (or of the second when the first is absent), OR-ed with 0x2ab6. With no texture, the value is 0xe9862ab6.
    pub fn get_sort_value(&self, out: &mut u32) {
        let t = self.textures.borrow();
        *out = match t[0].as_ref().or(t[1].as_ref()) {
            None => SORT_VALUE_NO_TEXTURE,
            Some(b) => binding_first_id(b) | 0x2ab6,
        };
    }

    /// Copies each given array of five ids into its texture set. A `None` leaves that set unchanged.
    pub fn set_texture_ids(&self, a: Option<&[u32; 5]>, b: Option<&[u32; 5]>) {
        let mut st = self.st.get();
        if let Some(a) = a {
            st.texture_ids[0] = *a;
        }
        if let Some(b) = b {
            st.texture_ids[1] = *b;
        }
        self.st.set(st);
    }

    /// Sets the world size of the first and second texture sets (offsets 0x60 and 0x200).
    pub fn set_texture_world_size(&self, a: f32, b: f32) {
        let mut st = self.st.get();
        st.texture_world_size = [a, b];
        self.st.set(st);
    }

    /// Always returns 1, and the second pass draws nothing. If the rotation in the draw context (offset 0x18) is not 0x51, it is kept, the visible edges are refreshed, and vertex colours are rebuilt with lighting from offset 0x68. A zoom (offset 0x14) other than 0x50 goes through `do_zoom_change`.
    /// Nothing is drawn when the zoom is not ready and there is no top binding. Otherwise the model-view transform is reset and the packed render state is set. When the zoom is ready, each side edge >= 0 whose side binding has a non-zero first id binds that texture and draws a 4-vertex quad (`DrawPrims` 6, format 10). Then the top binding's quad is drawn when its first id is non-zero.
    pub fn draw(&self, draw_context: &av_scene3d::draw_context::DrawContext, skip_draw: bool) -> i32 {
        if skip_draw {
            return 1;
        }
        let dc = draw_context;
        let f4 = dc.view_params.get();
        let (ctx_zoom, ctx_rot) = (f4[4].cast_signed(), f4[5].cast_signed());
        let [zoom, rot] = self.st.get().zoom_rotation;
        if ctx_rot != i32::from(rot) {
            let mut st = self.st.get();
            st.zoom_rotation = [zoom, ctx_rot.trunc::<i8>()];
            self.st.set(st);
            self.refresh_visible_edges();
            let lighting = dc.lighting_manager.borrow().clone();
            self.setup_vertices(false, true, lighting.as_ref());
        }
        if ctx_zoom != i32::from(self.st.get().zoom_rotation[0]) {
            self.do_zoom_change(ctx_rot, ctx_zoom, draw_context);
        }
        let st = self.st.get();
        let zoom = st.zoom_rotation[0];
        // Indexed as `zoom_ready` by the signed zoom: zoom -1 reads the rotation byte (index 1 of
        // `zoom_rotation`).
        let ready = match zoom {
            -1 => st.zoom_rotation[1] != 0,
            z => st.zoom_ready[z.wrap::<usize>()] != 0,
        };
        let [side, top] = self.textures.borrow().clone();
        if !ready && top.is_none() {
            return 1;
        }
        dc.reset_model_view_transform();
        dc.set_render_state(&packed_render_state());
        let edges = st.edges;
        let verts = st.vertices;
        if ready
            && (edges[0] >= 0 || edges[1] >= 0)
            && let Some(b) = side.as_ref().filter(|b| binding_first_id(b) != 0)
        {
            dc.set_texture(binding_first_id(b).cast_signed(), 0);
            for e in edges {
                if e >= 0 {
                    // SAFETY: four repr(C) 24-byte vertices of format 10.
                    unsafe { dc.draw_prims_buffer(6, 10, 4, verts[e.wrap::<usize>()].as_ptr().cast::<u8>()) };
                }
            }
        }
        let Some(top) = top.filter(|b| binding_first_id(b) != 0) else { return 1 };
        dc.set_texture(binding_first_id(&top).cast_signed(), 0);
        // SAFETY: `verts[4]` is the top quad: four repr(C) 24-byte vertices of format 10 (6 = quad primitive), valid for the call.
        unsafe { dc.draw_prims_buffer(6, 10, 4, verts[4].as_ptr().cast::<u8>()) };
        1
    }

    /// Refreshes the visible edges (offsets 0x58 and 0x5c) from the view, which is supplied by the embedding application.
    fn refresh_visible_edges(&self) {
        let [mut e0, mut e1] = self.st.get().edges;
        ctx().view_utility_statics().get_visible_edges(&mut e0, &mut e1);
        let mut st = self.st.get();
        st.edges = [e0, e1];
        self.st.set(st);
    }

    /// Stores the old zoom (offset 0x50) and the new zoom there. It refreshes the visible edges from the draw context's view and marks entry `zoom` of the table at 0x52 as 1. The packed render state is set up once, guarded by the static flag, and then `setup_textures(old, new)` runs. The first argument is unused.
    pub fn do_zoom_change(&self, rotation: i32, zoom: i32, draw_context: &av_scene3d::draw_context::DrawContext) {
        let _ = (rotation, draw_context);
        let [old, rot] = self.st.get().zoom_rotation;
        let mut st = self.st.get();
        st.zoom_rotation = [zoom.trunc::<i8>(), rot];
        self.st.set(st);
        self.refresh_visible_edges();
        let mut st = self.st.get();
        st.zoom_ready[(zoom.trunc::<i8>() as isize).cast_unsigned()] = 1;
        self.st.set(st);
        if !STATIC_INITIALIZED.with(|c| c.replace(true)) {
            Self::setup_packed_render_state();
        }
        self.setup_textures(i32::from(old), zoom);
    }

    /// The side quads, by edge, and the top quad.
    pub fn vertices(&self) -> [[FoundationVertex; 4]; 5] {
        self.st.get().vertices
    }

    /// Builds the vertex data. With `geometry`, it creates the side quads from the bounds (u from dx * 0.0625, v from dy * 0.0625 on every side), then, after the side colours, the top quad at max y with u/v = extent * 0.0625 * 16 / world size (offset 0x60). With `colors`, each edge's colour comes from the lighting manager's `GetColor` (vtable slot 23, offset 0xb8) for its direction vector and fills the four side vertices with alpha 255. The top gets `GetColor` of (0, 1, 0).
    /// Float operations run in this order: `maxy - (maxy - miny)`, then `+ 0.0f`. Passing no lighting manager with `colors` crashes.
    pub fn setup_vertices(
        &self,
        geometry: bool,
        colors: bool,
        lighting: Option<&Rc<dyn av_iface::LightingManagerInterface>>,
    ) {
        let state = self.st.get();
        let mut q = state.vertices;
        let b = state.bounds;
        let (minx, miny, minz, maxx, maxy, maxz) = (b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z);
        let dx = maxx - minx;
        let dy = maxy - miny;
        let dz = maxz - minz;
        let inv = 1.0f32 / state.texture_world_size[0];
        let u = dx * 0.0625f32;
        let v = dy * 0.0625f32;
        let w = 0.0625f32 * dz;
        let x1 = minx + dx;
        let y1 = maxy + 0.0f32;
        let y0 = maxy - dy;
        let z0 = minz + 0.0f32;
        let x0 = 0.0f32 + minx;
        let z1 = minz + dz;
        if geometry {
            let vx = |pos: [f32; 3], uv: [f32; 2], c: [u8; 4]| FoundationVertex { pos, color: c, uv };
            let sides = [
                [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
                [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
                [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
                [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
            ];
            let uvs = [[0.0, 0.0], [0.0, v], [u, v], [u, 0.0]];
            for (e, side) in sides.iter().enumerate() {
                for k in 0..4 {
                    q[e][k] = vx(side[k], uvs[k], q[e][k].color);
                }
            }
        }
        let color = |dir: Vector3| {
            let l =
                lighting.expect("cSC4FoundationModel::SetupVertices: null lighting manager (crash in the original)");
            let (mut r, mut g, mut bl) = (0u8, 0u8, 0u8);
            l.get_color_vector_rgb(&dir, &mut r, &mut g, &mut bl);
            [r, g, bl, 255]
        };
        if colors {
            for (e, side) in q.iter_mut().take(4).enumerate() {
                let dir = Vector3 { x: f32::from_bits(EDGE_X[e]), y: 0.0, z: f32::from_bits(EDGE_Z[e]) };
                let c = color(dir);
                for vtx in side.iter_mut() {
                    vtx.color = c;
                }
            }
        }
        if geometry {
            let tu = u * 16.0f32 * inv;
            let tv = w * 16.0f32 * inv;
            let tx0 = minx + 0.0f32;
            let tz0 = 0.0f32 + minz;
            let tz1 = dz + minz;
            let tx1 = dx + minx;
            let top = [[tx0, y1, tz0], [tx0, y1, tz1], [tx1, y1, tz1], [tx1, y1, tz0]];
            let uvs = [[0.0, 0.0], [0.0, tv], [tu, tv], [tu, 0.0]];
            for k in 0..4 {
                q[4][k] = FoundationVertex { pos: top[k], color: q[4][k].color, uv: uvs[k] };
            }
        }
        if colors {
            let c = color(Vector3 { x: 0.0, y: 1.0, z: 0.0 });
            for vtx in &mut q[4] {
                vtx.color = c;
            }
        }
        let mut st = self.st.get();
        st.vertices = q;
        self.st.set(st);
    }

    /// Adjusts the model's bottom to the terrain. The cell rectangle comes from the bounds: x0/z0 = round(min * 0.0625 + 0) and x1/z1 = round(max * 0.0625 + 0.499), rounded to nearest-even by adding 12582912.0 and taking the float bits minus 0x4b400000. The old height in cells is truncated from (maxy - miny + 16) * 0.0625. The terrain's cell count in X gives the vertex stride (+1).
    /// For each vertex on the border of that rectangle, the altitude and water level are read and the larger of the two is kept. The largest `maxy - that` (floored at 0) is the new height. If the new height in cells exceeds the old one, miny = maxy - (cells << 4), vertices are rebuilt with geometry only, and the result is true. Otherwise vertices are still rebuilt, and the result is true only when `force` is set. A missing terrain service crashes.
    pub fn adjust_height_to_terrain(&self, force: bool) -> bool {
        fn round(v: f32, bias: f32) -> i32 {
            ((v * 0.0625f32 + bias) + 12582912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
        }
        fn maxss(a: f32, b: f32) -> f32 {
            if a > b { a } else { b }
        }
        fn cvttss2si(x: f32) -> i32 {
            if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 { i32::MIN } else { x.trunc_sat::<i32>() }
        }
        let half = f32::from_bits(0x3eff_7cee); // Rounding offset 0.499 used for the upper cell bound.
        let b = self.st.get().bounds;
        let x0 = round(b.min.x, 0.0);
        let x1 = round(b.max.x, half);
        let old = cvttss2si((b.max.y - b.min.y + 16.0f32) * 0.0625f32);
        let terrain = ctx().terrain();
        let count_x = terrain.cell_count_x();
        let mut diff = 0.0f32;
        if x0 <= x1 {
            let z0 = round(b.min.z, 0.0);
            let z1 = round(b.max.z, half);
            let stride = count_x.wrapping_add(1);
            let span = z1.wrapping_sub(z0);
            let mut row = z0.wrapping_mul(stride).wrapping_add(x0);
            let mut x = x0;
            loop {
                if z0 <= z1 {
                    let mut idx = row;
                    let mut k = 0i32;
                    loop {
                        if span == k || x == x1 || x == x0 || k == 0 {
                            let alt = terrain.get_altitude_by_index(idx);
                            let water = terrain.get_water_level_by_index(idx);
                            diff = maxss(b.max.y - maxss(water, alt), diff);
                        }
                        let more = z0.wrapping_sub(1).wrapping_add(k).wrapping_add(1) < z1;
                        k = k.wrapping_add(1);
                        idx = idx.wrapping_add(stride);
                        if !more {
                            break;
                        }
                    }
                }
                row = row.wrapping_add(1);
                if x >= x1 {
                    break;
                }
                x += 1;
            }
        }
        let cells = cvttss2si((diff + 16.0f32) * 0.0625f32);
        if cells > old {
            let mut nb = b;
            nb.min.y = b.max.y - (cells.wrapping_shl(4)).to_f32_lossy();
            let mut st = self.st.get();
            st.bounds = nb;
            self.st.set(st);
            self.setup_vertices(true, false, None);
            return true;
        }
        if !force {
            return false;
        }
        self.setup_vertices(true, false, None);
        true
    }
}

/// The model as handed to placeable objects, as a COM object. Its only interface is the model-instance one, queried by interface id 0x26A68449 or 1.
/// Here the model is held by a COM wrapper that carries the `Weak` self-reference the interfaces need. The reference count is the `Rc`'s.
pub struct FoundationModelCom {
    pub model: FoundationModel,
}

impl FoundationModelCom {
    /// Allocates and constructs a new model, returned in an `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new(FoundationModelCom { model: FoundationModel::new() })
    }
}

impl av_iface::Object for FoundationModelCom {
    // Answers interface queries for id 1 and for the model-instance interface id 0x26A68449.
    framework::interfaces! { FoundationModelCom {
        dyn av_iface::ModelInstanceInterface,
        dyn av_iface::Object,
    } }
}

/// Implements the model-instance interface: the base instance methods, plus world bounds, pick, draw and sort value.
impl av_iface::ModelInstanceInterface for FoundationModelCom {
    framework::delegate! { to self.model.basic;
        /// Returns the owner object, if any.
        fn get_owner(&self) -> Option<Rc<dyn av_iface::Object>>;
        /// Sets the owner object, or clears it.
        fn set_owner(&self, owner: Option<&Rc<dyn av_iface::Object>>);
        /// Returns the stored custom data pointer.
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        /// Stores the custom data pointer.
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    /// Same as `get_world_bounds`.
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.model.basic.get_bounds(self, out_bounding_box);
    }
    /// Writes the world bounds into the output box.
    fn get_world_bounds(&self, out_world_box: &mut BoundingBox) {
        self.model.get_world_bounds(out_world_box);
    }
    framework::delegate! { to self.model.basic;
        /// Reads the transform into the output.
        fn get_transform(&self, out_transform: &mut av_iface::Transform);
        /// Sets the transform.
        fn set_transform(&self, transform: &av_iface::Transform);
    }
    /// Picking ignores its context and always reports no hit.
    fn pick(&self, _a0: &mut av_iface::PickContext) -> bool {
        self.model.pick() != 0
    }
    /// Draws the model and always returns true.
    fn draw(&self, draw_context: &av_iface::DrawContext, is_flag_set: bool) -> bool {
        self.model.draw(draw_context, is_flag_set) != 0
    }
    framework::delegate! { to self.model.basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.model.basic.set_draw_attributes(&a);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.model.get_sort_value(out_sort_value);
    }
    /// Returns no resource model: always `None`.
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.model.basic.get_res_model()
    }
}
