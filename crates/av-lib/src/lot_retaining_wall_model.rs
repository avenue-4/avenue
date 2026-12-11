//! Retaining wall model: draws the wall segments along a lot edge.
//! It holds the shared model-instance base and its reference count, the vertex floats, the world bounds, a 0xffff sentinel, the two cell points, the wall edge, the texture world size and five texture ids, the texture binding, and the vertex list.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    BoundingBox, GridPoint, LightingManagerInterface, LotInterface, LotManager, LotRetainingWallModelInterface, Object,
    PersistResourceKey, Render3DInterface, TerrainInterface, TextureBindingRef, Vector3,
};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::cast::*;

/// Interface ID of the retaining wall model interface.
pub const IID_LOT_RETAINING_WALL_MODEL: u32 = 0xa9e2_831e;
/// Sort value returned by `get_sort_value` when the wall has no texture.
pub const SORT_VALUE_NO_TEXTURE: u32 = 0xc986_2a86;

/// The texture key used by `setup_textures`: type 0x7ab50e44, group 0x891b0e1a.
pub const WALL_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const WALL_TEXTURE_GROUP: u32 = 0x891b_0e1a;
/// `SetupTextures`' fallback instance when the id has no texture: `zoom + 1767637190`.
pub const WALL_FALLBACK_TEXTURE_BASE: u32 = 0x695c_00c6;

thread_local! {
    /// Packed render state shared by all wall instances.
    static PACKED_RENDER_STATE: Cell<PackedRenderStateBits> = const { Cell::new(PackedRenderStateBits { state: 0, mask: 0 }) };
}

/// Returns the shared packed render state.
pub fn packed_render_state() -> PackedRenderStateBits {
    PACKED_RENDER_STATE.with(std::cell::Cell::get)
}

/// What the Draw of the lot models reads from and calls on the draw context: zoom, rotation,
/// lighting manager, resetting the model view transform, setting the render state from a packed
/// render state, setting the texture for a stage, and drawing primitives from a list of vertices
/// in a given primitive type and vertex format.
pub trait WallDrawContext {
    fn zoom(&self) -> i32;
    fn rotation(&self) -> i32;
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>>;
    fn reset_model_view_transform(&self);
    fn set_render_state(&self, s: &PackedRenderStateBits);
    fn set_texture(&self, id: u32, stage: u32);
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[WallVertex]);
}

/// The first texture id of a binding (`**binding`: the binding's id array comes first),
/// what `GetSortValue` ORs in.
pub(crate) fn binding_first_id(b: &TextureBindingRef) -> u32 {
    b.texture(0)
}

/// Fetches the draw context from the renderer and discards the result, as `setup_packed_render_state` does.
pub(crate) fn renderer_get_draw_context(r: &dyn Render3DInterface) {
    let _ = r.get_draw_context();
}

/// `round_even(v)` through the 12582912.0f magic number: the float's bits - 0x4b400000.
fn magic_bits(v: f32) -> i32 {
    (v + 12_582_912.0f32).to_bits().cast_signed()
}

/// LotRetainingWallModel.
pub struct LotRetainingWallModel {
    pub basic: ModelInstanceBasic,
    st: Cell<WallState>,
    /// Texture binding, reference-counted; dropping it releases the binding.
    texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// A list of wall vertices.
    vertices: RefCell<Vec<WallVertex>>,
    me: Weak<LotRetainingWallModel>,
}

/// Plain-data per-instance state of the wall model.
#[derive(Clone, Copy)]
struct WallState {
    initialized: u8,
    vertex_floats: [f32; 6],
    /// The minimum and maximum corners of the bounds (min and max).
    bounds: BoundingBox,
    zoom_rotation: u16,
    points: [GridPoint<i32>; 2],
    /// The edge the wall sits on (0xff until Init).
    wall_edge: u8,
    texture_world_size: [f32; 2],
    /// Five texture ids.
    texture_ids: [u32; 5],
    /// The wall segments built by `SetupVertices`.
    segments: u8,
}

framework::concrete_slot!(LotRetainingWallModel);

/// A vertex: position, four color bytes, texture coordinate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct WallVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
}

thread_local! {
    /// Set once the shared render state has been initialised.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Test hook: clears mbStaticInitialized.
pub fn reset_static_initialized() {
    STATIC_INITIALIZED.with(|c| c.set(false));
}

/// Fills `v` with the direction vector for the given wall edge.
fn get_vector_for_edge(v: &mut [f32; 3], edge: i32) {
    ctx().view_utility_statics().get_vector_for_edge(v, edge);
}

/// Returns the global lighting manager, used without a null check.
fn lighting_manager() -> Rc<dyn LightingManagerInterface> {
    ctx().lighting_manager()
}

impl LotRetainingWallModel {
    /// Creates a wall with default state: the initialised flag cleared, vertex floats set to 1, 1, 1, 0, 0, 0, world bounds min (1, 1, 1) and max (0, 0, 0) so the box is empty, the cell points at 0, the edge at 0xff, the texture size at 0 with a 0.0625 factor, and the texture ids, binding and vertices zeroed.
    /// Memory is managed by Rc.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| LotRetainingWallModel {
                basic: ModelInstanceBasic::new(),
                st: Cell::new(WallState {
                    initialized: 0,
                    vertex_floats: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
                    bounds: BoundingBox {
                        min: Vector3 { x: 1.0, y: 1.0, z: 1.0 },
                        max: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
                    },
                    zoom_rotation: 0xffff,
                    points: [GridPoint { x: 0, y: 0 }, GridPoint { x: 0, y: 0 }],
                    wall_edge: 0xff,
                    texture_world_size: [0.0, 0.0625],
                    texture_ids: [0; 5],
                    segments: 0,
                }),
                texture: RefCell::new(None),
                vertices: RefCell::new(Vec::new()),
                me: me.clone(),
            });
            LotRetainingWallModel::publish_concrete(&rc);
            rc
        }
    }

    /// Applies `f` to a copy of the state and stores the result.
    fn update(&self, f: impl FnOnce(&mut WallState)) {
        let mut st = self.st.get();
        f(&mut st);
        self.st.set(st);
    }

    /// The edge the wall sits on.
    pub fn wall_edge(&self) -> u8 {
        self.st.get().wall_edge
    }

    /// Sets the edge the wall sits on (Init belongs to another sheet).
    pub fn set_wall_edge(&self, e: u8) {
        self.update(|st| st.wall_edge = e);
    }

    /// The texture ids.
    pub fn texture_ids(&self) -> [u32; 5] {
        self.st.get().texture_ids
    }

    /// The texture world sizes.
    pub fn texture_world_size(&self) -> [f32; 2] {
        self.st.get().texture_world_size
    }

    /// Sets the texture binding to a standalone binding whose first texture id is `t` (tests).
    pub fn set_texture_raw(&self, t: Option<u32>) {
        *self.texture.borrow_mut() = t.map(|id| {
            Rc::new(av_scene3d::texture_binding::TextureBindingRef::standalone(vec![id])) as Rc<TextureBindingRef>
        });
    }

    /// The texture binding.
    pub fn texture(&self) -> Option<Rc<TextureBindingRef>> {
        self.texture.borrow().clone()
    }

    /// Does nothing without a renderer. Otherwise it fetches the draw context (result unused) and packs the render state with flags (1, 1, 1, 0, 0, 1, 0, 3, -1, -1, -1, -1.0, 1, -1).
    pub fn setup_packed_render_state() {
        let Some(r) = ctx().try_renderer() else { return };
        renderer_get_draw_context(&*r);
        PACKED_RENDER_STATE.with(|c| {
            let mut s = c.get();
            s.pack_render_state(true, true, true, false, false, 1, false, 3, -1, -1, -1, -1.0, 1, -1);
            c.set(s);
        });
    }

    /// Does nothing if the zoom is unchanged. Otherwise it releases the current binding and reads the texture id for the new zoom.
    /// If that id is not 0, it asks the binding factory for a binding keyed by type 0x7ab50e44, group 0x891b0e1a and that id.
    /// If the id is 0, it uses `zoom + 0x695c00c6` as the id and requests that one instead.
    /// The factory comes from the shared texture binding factory service, which holds the same service. If no factory is available when an id must be requested, this panics.
    pub fn setup_textures(&self, old_zoom: i32, new_zoom: i32) {
        if old_zoom == new_zoom {
            return;
        }
        let factory = ctx().try_texture_binding_factory();
        let old = self.texture.borrow_mut().take();
        drop(old);
        let z = new_zoom.wrap::<usize>();
        let mut ids = self.st.get().texture_ids;
        let id = ids[z];
        if id == 0 {
            return;
        }
        let f = factory.expect("cIS3DTextureBindingFactory (a null call in the original)");
        let key =
            |instance_id| PersistResourceKey { type_id: WALL_TEXTURE_TYPE, group_id: WALL_TEXTURE_GROUP, instance_id };
        let mut b = f.get_binding_by_key(&key(id));
        if b.is_none() {
            let fallback = (new_zoom.cast_unsigned()).wrapping_add(WALL_FALLBACK_TEXTURE_BASE);
            ids[z] = fallback;
            self.update(|st| st.texture_ids = ids);
            b = f.get_binding_by_key(&key(fallback));
        }
        *self.texture.borrow_mut() = b;
    }

    /// Stores the new zoom level. The first call anywhere marks the static render state as initialised and sets up the packed render state. Then it sets up the textures for the zoom change.
    pub fn do_zoom_change(&self, old_zoom: i32, new_zoom: i32) {
        self.update(|st| st.zoom_rotation = st.zoom_rotation & 0xff00 | u16::from(new_zoom.trunc::<u8>()));
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            STATIC_INITIALIZED.with(|c| c.set(true));
            Self::setup_packed_render_state();
        }
        self.setup_textures(old_zoom, new_zoom);
    }

    /// Sets the initialised flag and stores the wall edge. Derives the cell points from the bounding box and edge, then rebuilds the vertices with lighting using the global services. Returns true.
    pub fn init(&self, b: &BoundingBox, edge: i32, changed: &mut bool) -> bool {
        self.update(|st| st.initialized = 1);
        self.update(|st| st.wall_edge = edge.trunc::<u8>());
        let mut p = self.st.get().points;
        let [mut p0, mut p1] = p;
        self.setup_vertices_from_b_box_and_wall_edge(b, edge, &mut p0, &mut p1);
        p = [p0, p1];
        self.update(|st| st.points = p);
        self.setup_vertices(true, true, changed, None, None, None);
        true
    }

    /// The second pass draws nothing.
    /// On the first pass, a changed zoom (read from the context) goes to `do_zoom_change`. A changed rotation is stored and relights the vertices using the context's lighting manager.
    /// With segments, the wall edge facing the camera is chosen from `(rot + 3) % 4` or `(rot + 4) % 4`, with C-style remainder semantics. If a texture is present, it resets the model-view transform, sets the packed render state, binds the first texture id on stage 0, and draws the vertices with primitive type 0 and format 10 using the vertex count.
    /// Always returns true.
    pub fn draw(&self, ctx: &dyn WallDrawContext, second_pass: bool) -> bool {
        if second_pass {
            return true;
        }
        let zoom = ctx.zoom();
        if zoom != i32::from((self.st.get().zoom_rotation.trunc::<u8>()).cast_signed()) {
            self.do_zoom_change(i32::from((self.st.get().zoom_rotation.trunc::<u8>()).cast_signed()), zoom);
        }
        let rot = ctx.rotation();
        if rot != i32::from(((self.st.get().zoom_rotation >> 8) as u8).cast_signed()) {
            self.update(|st| {
                st.zoom_rotation = self.st.get().zoom_rotation & 0x00ff | (u16::from(rot.trunc::<u8>()) << 8)
            });
            let mut changed = false;
            let lighting = ctx.lighting_manager();
            self.setup_vertices(false, true, &mut changed, None, None, lighting.as_deref());
        }
        if self.st.get().segments == 0 {
            return true;
        }
        let edge = i32::from(self.st.get().wall_edge.cast_signed());
        if edge != rot.wrapping_add(3).wrapping_rem(4) && rot.wrapping_add(4).wrapping_rem(4) != edge {
            return true;
        }
        let Some(tex) = self.texture.borrow().clone() else { return true };
        let id = binding_first_id(&tex);
        ctx.reset_model_view_transform();
        ctx.set_render_state(&packed_render_state());
        ctx.set_texture(id, 0);
        let v = self.vertices.borrow();
        ctx.draw_prims(0, 10, v.len().trunc::<u32>(), &v);
        true
    }

    /// The segment count (`segments`), the vertices (`vertices`) and the vertex floats.
    pub fn vertex_state(&self) -> (u8, Vec<WallVertex>, [f32; 6]) {
        (self.st.get().segments, self.vertices.borrow().clone(), self.st.get().vertex_floats)
    }

    /// Sets the cell points (Init belongs to another sheet).
    pub fn set_points_raw(&self, p: [GridPoint<i32>; 2]) {
        self.update(|st| st.points = p);
    }

    /// `rebuild`: the segment count is reset to 0. The lot inside the wall edge is looked up (edge 1: x - 1, edge 2: z - 1) through the lot manager; with no lot, the count stays 0.
    /// Otherwise, along x (edge 0 or 2) or along z, each cell from point 0 to point 1 is checked. The terrain altitude at the next vertex is taken. A cell with either end above the lot altitude, and not next to a flat lot, gets a quad if both ends are above lot - 0.2, or a triangle if only one end is. Its `u`/`v` are position times the texture world size, and the bounds grow to include it.
    /// The vertex vector is resized only when too short; it never shrinks or is cleared.
    /// With no segment, the bounds become the unit box at the start vertex, the changed flag is `false`, and the result is 0.
    /// Otherwise the box (sides on the wall's axis pulled in by 0.001) becomes the bounds, the vertex-relative bounds are set (min minus min, max minus min), the changed flag is `true`, and the result is 1 unless every bound was within 0.0001 of the old one.
    /// `light` with vertices: each vertex's color comes from the lighting manager at its position, using the negated edge vector, with alpha 255.
    pub fn setup_vertices(
        &self,
        rebuild: bool,
        light: bool,
        changed: &mut bool,
        lm: Option<&dyn LotManager>,
        terrain: Option<&dyn TerrainInterface>,
        lighting: Option<&dyn LightingManagerInterface>,
    ) -> bool {
        let mut ret = false;
        if rebuild {
            self.update(|st| st.segments = 0);
            let lm_rc;
            let lm: &dyn LotManager = if let Some(l) = lm {
                l
            } else {
                lm_rc = ctx().lot_manager();
                &*lm_rc
            };
            let [p0, _p1] = self.st.get().points;
            let (mut lx, mut lz) = (p0.x, p0.y);
            match self.st.get().wall_edge.cast_signed() {
                2 => lz = lz.wrapping_sub(1),
                1 => lx = lx.wrapping_sub(1),
                _ => {}
            }
            if let Some(lot) = lm.get_lot(lx, lz, false) {
                let t_rc;
                let t: &dyn TerrainInterface = if let Some(t) = terrain {
                    t
                } else {
                    t_rc = ctx().terrain();
                    &*t_rc
                };
                ret = self.build_wall(&*lot, lm, t, changed);
            }
        }
        let n = self.vertices.borrow().len();
        if !light || n == 0 {
            return ret;
        }
        let mut nrm = [0.0f32; 3];
        get_vector_for_edge(&mut nrm, i32::from(self.st.get().wall_edge.cast_signed()));
        let nrm = Vector3 { x: -nrm[0], y: -nrm[1], z: -nrm[2] };
        let lg_rc;
        let lg: &dyn LightingManagerInterface = if let Some(l) = lighting {
            l
        } else {
            lg_rc = lighting_manager();
            &*lg_rc
        };
        let count = n.trunc::<i32>();
        for i in 0..count.max(0).wrap::<usize>() {
            let w = self.vertices.borrow()[i];
            let pos = Vector3 { x: w.x, y: w.y, z: w.z };
            let (mut r, mut g, mut b) = (0u8, 0u8, 0u8);
            lg.get_color_vector_normal_rgb(&pos, &nrm, &mut r, &mut g, &mut b);
            self.vertices.borrow_mut()[i].color = [r, g, b, 255];
        }
        ret
    }

    /// The body of `SetupVertices` once the lot exists (see there).
    fn build_wall(
        &self,
        lot: &dyn LotInterface,
        lm: &dyn LotManager,
        t: &dyn TerrainInterface,
        changed: &mut bool,
    ) -> bool {
        let lot_alt = lot.get_altitude();
        let along_x = (self.st.get().wall_edge | 2) == 2;
        let [p0, p1] = self.st.get().points;
        let alt0 = t.get_altitude_at_vertex(p0.x, p0.y);
        let x16 = (p0.x << 4).to_f32_lossy();
        let z16 = (p0.y << 4).to_f32_lossy();
        let mut cur = if along_x { p0.x } else { p0.y };
        let end = if along_x { p1.x } else { p1.y };
        let fixed = if along_x { p0.y } else { p0.x };
        // The box: min x, y, z, max x, y, z.
        let mut b = [1.0f32, lot_alt, 1.0, 0.0, lot_alt, 0.0];
        if along_x {
            b[0] = f32::MAX;
            b[3] = -f32::MAX;
            b[2] = 0.001f32 + z16;
            b[5] = 0.002f32 + z16;
        } else {
            b[0] = 0.001f32 + x16;
            b[3] = 0.002f32 + x16;
            b[2] = f32::MAX;
            b[5] = -f32::MAX;
        }
        let a = -0.2f32 + lot_alt;
        let tws = self.st.get().texture_world_size[1];
        let mut x = x16;
        let mut z = z16;
        let mut prev = alt0;
        let mut n: usize = 0;
        let put = |v: &mut [WallVertex], i: usize, px: f32, py: f32, pz: f32| {
            let w = &mut v[i];
            w.x = px;
            w.y = py;
            w.z = pz;
            w.u = if along_x { px } else { pz } * tws;
            w.v = py * tws;
        };
        let grow = |need: usize| {
            let mut v = self.vertices.borrow_mut();
            if v.len() < need {
                v.resize(need, WallVertex::default());
            }
        };
        while cur < end {
            let next = cur.wrapping_add(1);
            let nalt =
                if along_x { t.get_altitude_at_vertex(next, fixed) } else { t.get_altitude_at_vertex(fixed, next) };
            if prev > lot_alt || nalt > lot_alt {
                let adj = if along_x {
                    self.segment_is_adjacent_to_flat_lot(cur, fixed, lm, t)
                } else {
                    self.segment_is_adjacent_to_flat_lot(fixed, cur, lm, t)
                };
                let x1 = if along_x { x + 16.0f32 } else { x };
                let z1 = if along_x { z } else { z + 16.0f32 };
                let (xe, ze) = (x + 16.0f32, z + 16.0f32);
                if adj.trunc::<u8>() == 0 {
                    let mut emitted = true;
                    if prev > a {
                        self.update(|st| st.segments = st.segments.wrapping_add(1));
                        if nalt > a {
                            grow(n + 6);
                            let mut v = self.vertices.borrow_mut();
                            let pp = prev + 0.2f32;
                            put(&mut v, n, x, a, z);
                            put(&mut v, n + 1, x1, a, z1);
                            put(&mut v, n + 2, x, pp, z);
                            put(&mut v, n + 3, x, pp, z);
                            put(&mut v, n + 4, x1, a, z1);
                            put(&mut v, n + 5, x1, nalt + 0.2f32, z1);
                            let top = if prev > b[4] { prev } else { b[4] };
                            b[4] = if nalt > top { nalt } else { top };
                            n += 6;
                        } else {
                            grow(n + 3);
                            let mut v = self.vertices.borrow_mut();
                            put(&mut v, n, x, a, z);
                            put(&mut v, n + 1, x1, nalt + -0.2f32, z1);
                            put(&mut v, n + 2, x, prev + 0.2f32, z);
                            if prev > b[4] {
                                b[4] = prev;
                            }
                            if b[1] > nalt {
                                b[1] = nalt;
                            }
                            n += 3;
                        }
                    } else if nalt > a {
                        self.update(|st| st.segments = st.segments.wrapping_add(1));
                        grow(n + 3);
                        let mut v = self.vertices.borrow_mut();
                        put(&mut v, n, x, prev + -0.2f32, z);
                        put(&mut v, n + 1, x1, a, z1);
                        put(&mut v, n + 2, x1, nalt + 0.2f32, z1);
                        if b[1] > prev {
                            b[1] = prev;
                        }
                        if nalt > b[4] {
                            b[4] = nalt;
                        }
                        n += 3;
                    } else {
                        emitted = false;
                    }
                    if emitted {
                        if along_x {
                            if b[0] > x {
                                b[0] = x;
                            }
                            if xe > b[3] {
                                b[3] = xe;
                            }
                        } else {
                            if b[2] > z {
                                b[2] = z;
                            }
                            if ze > b[5] {
                                b[5] = ze;
                            }
                        }
                    }
                }
            }
            if along_x {
                x += 16.0f32;
            } else {
                z += 16.0f32;
            }
            cur = next;
            prev = nalt;
        }
        if self.st.get().segments == 0 {
            let [p0, _] = self.st.get().points;
            let mx = (p0.x << 4).to_f32_lossy();
            let my = t.get_altitude_at_vertex(p0.x, p0.y);
            let mz = (p0.y << 4).to_f32_lossy();
            let (hx, hy, hz) = (mx + 1.0f32, my + 1.0f32, 1.0f32 + mz);
            self.update(|st| {
                st.bounds = BoundingBox { min: Vector3 { x: mx, y: my, z: mz }, max: Vector3 { x: hx, y: hy, z: hz } }
            });
            self.update(|st| st.vertex_floats = [mx, my, mz, hx, hy, hz]);
            *changed = false;
            return false;
        }
        let k = if along_x { 0 } else { 2 };
        b[k] += 0.001f32;
        b[3 + k] += -0.001f32;
        let old = self.st.get().bounds;
        let near = |o: f32, n: f32| (o - n).abs() < 0.0001f32;
        let same = near(old.max.x, b[3])
            && near(old.max.y, b[4])
            && near(old.max.z, b[5])
            && near(old.min.x, b[0])
            && near(old.min.y, b[1])
            && near(old.min.z, b[2]);
        self.update(|st| {
            st.bounds =
                BoundingBox { min: Vector3 { x: b[0], y: b[1], z: b[2] }, max: Vector3 { x: b[3], y: b[4], z: b[5] } }
        });
        // The origin offsets are subtracted on purpose (they are zero for finite values, NaN otherwise).
        #[allow(clippy::eq_op)]
        self.update(|st| {
            st.vertex_floats = [b[0] - b[0], b[1] - b[1], b[2] - b[2], b[3] - b[0], b[4] - b[1], b[5] - b[2]]
        });
        *changed = true;
        !same
    }

    /// The untouched constructor fields (the vertex floats, the points).
    pub fn ctor_fields(&self) -> (u8, [f32; 6], u16, [GridPoint<i32>; 2]) {
        (self.st.get().initialized, self.st.get().vertex_floats, self.st.get().zoom_rotation, self.st.get().points)
    }

    /// Picking is not supported; always returns 0.
    pub fn pick(&self) -> u32 {
        0
    }

    /// Writes the stored world bounds to the output box.
    pub fn get_world_bounds(&self, out: &mut BoundingBox) {
        *out = self.st.get().bounds;
    }

    /// Sets the bounds (Init belongs to another sheet).
    pub fn set_world_bounds_raw(&self, b: BoundingBox) {
        self.update(|st| st.bounds = b);
    }

    /// Writes the binding's first id OR'd with 0x2a86. With no texture, writes 0xc9862a86.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = match &*self.texture.borrow() {
            None => SORT_VALUE_NO_TEXTURE,
            Some(t) => binding_first_id(t) | 0x2a86,
        };
    }

    /// Checks the neighbouring cell across the wall edge, using the terrain's cell counts. Edge 0 looks at z - 1 and edge 3 at x - 1.
    /// Off the map, returns 0. Otherwise returns bit 0 of the flags of the lot there.
    pub fn segment_is_adjacent_to_flat_lot(
        &self,
        x: i32,
        z: i32,
        lm: &dyn LotManager,
        t: &dyn TerrainInterface,
    ) -> i32 {
        let nx = t.cell_count_x();
        let nz = t.cell_count_z();
        let (mut x, mut z) = (x, z);
        match self.st.get().wall_edge {
            0 => z = z.wrapping_sub(1),
            3 => x = x.wrapping_sub(1),
            _ => {}
        }
        if z >= nz || x >= nx || (x | z) < 0 {
            return 0;
        }
        match lm.get_lot(x, z, false) {
            None => 0,
            Some(l) => l.get_flags() & 1,
        }
    }

    /// Computes the cell span of the wall. The start side is `round(min * 0.0625 + 0.1)` and the end side is `round(max * 0.0625 - 0.9) + 1`, chosen per edge.
    pub fn setup_vertices_from_b_box_and_wall_edge(
        &self,
        b: &BoundingBox,
        edge: i32,
        p4: &mut GridPoint<i32>,
        p5: &mut GridPoint<i32>,
    ) {
        let mut start_z = magic_bits(b.min.z * 0.0625f32 + 0.1f32).wrapping_sub(0x4b40_0000);
        let end_x = magic_bits(b.max.x * 0.0625f32 + -0.9f32);
        let end_z = magic_bits(b.max.z * 0.0625f32 + -0.9f32);
        if edge == 1 {
            let adj_end_x = end_x.wrapping_sub(0x4b3f_ffff);
            p4.x = adj_end_x;
            p4.y = start_z;
            p5.x = adj_end_x;
            start_z = end_z.wrapping_sub(0x4b3f_ffff);
        } else {
            let start_x = magic_bits(0.0625f32 * b.min.x + 0.1f32).wrapping_sub(0x4b40_0000);
            if edge == 3 {
                p4.x = start_x;
                p4.y = start_z;
                p5.x = start_x;
                start_z = end_z.wrapping_sub(0x4b3f_ffff);
            } else if edge == 2 {
                p4.x = start_x;
                start_z = end_z.wrapping_sub(0x4b3f_ffff);
                p4.y = start_z;
                p5.x = end_x.wrapping_sub(0x4b3f_ffff);
            } else {
                p4.x = start_x;
                p4.y = start_z;
                p5.x = end_x.wrapping_sub(0x4b3f_ffff);
            }
        }
        p5.y = start_z;
    }

    /// Stores the five texture ids and the texture world size.
    pub fn set_texture_data(&self, ids: &[u32; 5], size: f32) {
        self.update(|st| st.texture_ids = *ids);
        let mut s = self.st.get().texture_world_size;
        s[0] = size;
        self.update(|st| st.texture_world_size = s);
    }
}

impl Drop for LotRetainingWallModel {
    /// Releases the texture binding first, then drops the vertex list and the base instance.
    fn drop(&mut self) {
        drop(self.texture.get_mut().take());
    }
}

/// Answers the wall model interface ID with the object itself, so the class serves as that interface.
impl framework::object::InterfaceId for LotRetainingWallModel {
    const IID: u32 = IID_LOT_RETAINING_WALL_MODEL;
}
framework::role_slot!(LotRetainingWallModel);

impl Object for LotRetainingWallModel {
    // The wall model interface ID returns this object with a reference added. Other IDs are delegated to the base model instance.
    framework::interfaces! { LotRetainingWallModel {
        struct LotRetainingWallModel,
        dyn av_iface::ModelInstanceInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the base instance.
            framework::refcount::Op::AddRef => self.basic.add_ref(),
            // Releases a reference through the base instance.
            framework::refcount::Op::Release => self.basic.release(),
            framework::refcount::Op::Get => 0,
        }
    }
}

impl LotRetainingWallModelInterface for LotRetainingWallModel {
    /// Returns this object as the wall model interface.
    fn get_wall_model(&self) -> Option<Rc<dyn LotRetainingWallModelInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn LotRetainingWallModelInterface>)
    }
}

/// The base model-instance subobject, exposed as the model-instance interface. The host object and renderer receive this. The base slots go to the base; bounds, pick, draw and sort value are this model's own.
impl av_iface::ModelInstanceInterface for LotRetainingWallModel {
    framework::delegate! { to self.basic;
        fn get_owner(&self) -> Option<Rc<dyn Object>>;
        fn set_owner(&self, owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.basic.get_bounds(self, out_bounding_box);
    }
    /// Forwards to `get_world_bounds`.
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox) {
        LotRetainingWallModel::get_world_bounds(self, out_bounding_box);
    }
    framework::delegate! { to self.basic;
        fn get_transform(&self, out_transform: &mut av_iface::Transform);
        fn set_transform(&self, transform: &av_iface::Transform);
    }
    /// Forwards to `pick`.
    fn pick(&self, _a0: &mut av_iface::PickContext) -> bool {
        LotRetainingWallModel::pick(self) != 0
    }
    /// Forwards to `draw`, viewing the context as a wall draw context.
    fn draw(&self, draw_context: &av_iface::DrawContext, draw_flag: bool) -> bool {
        LotRetainingWallModel::draw(self, &S3dWallDraw(draw_context), draw_flag)
    }
    framework::delegate! { to self.basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.basic.set_draw_attributes(&a);
    }
    /// Forwards to `get_sort_value`.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        LotRetainingWallModel::get_sort_value(self, out_sort_value);
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.basic.get_res_model()
    }
}

/// The av_scene3d `DrawContext` (what Render3D hands out) as [`WallDrawContext`]: each method is
/// the `DrawContext` function the trait names (direct calls in the original).
pub struct S3dWallDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl WallDrawContext for S3dWallDraw<'_> {
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.0.view_params.get()[5].cast_signed()
    }
    /// The renderer's lighting manager.
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        self.0.lighting_manager.borrow().clone()
    }
    framework::delegate! { to self.0;
        /// Resets the model-view transform on the draw context.
        fn reset_model_view_transform(&self);
        /// Applies the given packed render state to the draw context.
        fn set_render_state(&self, s: &PackedRenderStateBits);
    }
    /// Binds the texture id on the given stage.
    fn set_texture(&self, id: u32, stage: u32) {
        self.0.set_texture(id.cast_signed(), stage.cast_signed());
    }
    /// Draws the given number of vertices from the slice, using the given primitive type and vertex format.
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[WallVertex]) {
        assert!(vertices.len() >= count as usize);
        // SAFETY: `count` repr(C) vertices of 0x18 B (sVF_V3F_C4UB_T2F).
        unsafe { self.0.draw_prims_buffer(prim, format, count, vertices.as_ptr().cast::<u8>()) }
    }
}
