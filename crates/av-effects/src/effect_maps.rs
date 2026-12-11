//! Effect height maps: one float per terrain vertex, raised over the terrain by effects such as the scrubber's blobs.
//! Particle effects read these values back through [`EffectMapsInterface`], and `draw_terrain_maps` draws them as a debug mesh.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_scene3d::mesh_builder::MeshBuilder;
use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use ::av_scene3d::texture_utilities::{add_box_mesh, make_box_corners};
use av_api::prelude::ctx;
use av_iface::*;

use crate::brush_effect::floor_magic;

/// Pure red debug colour.
pub const K_COLOR_RED: [f32; 3] = [1.0, 0.0, 0.0];
/// Pure yellow debug colour.
pub const K_COLOR_YELLOW: [f32; 3] = [1.0, 1.0, 0.0];
/// Pure blue debug colour.
pub const K_COLOR_BLUE: [f32; 3] = [0.0, 0.0, 1.0];
/// Offset added to the map value plus sea level for vertices under the sea.
pub const UNDER_SEA_OFFSET: f32 = -50.0;

use framework::cast::*;
use framework::x86::cvttss2si64;

/// Applies the render state on the av_scene3d context held in the `dyn Any`.
fn draw_context_set_render_state(dc: &DrawContext, rs: PackedRenderStateBits) {
    let dc: &::av_iface::DrawContext = dc;
    dc.set_render_state(&rs);
}

/// Renders the mesh on the av_scene3d context held in the `dyn Any`.
fn draw_context_render_mesh(dc: &DrawContext, mb: &mut MeshBuilder) {
    let dc: &::av_iface::DrawContext = dc;
    dc.render_mesh(&mb.mesh);
}

/// The clipped-rect walk shared by `AddRectToMap`, `SetValueAboveTerrain` and `ResetValueToTerrain`:
/// z from y1 to y2 and x from x1 to x2, inclusive, as the original's do-while loops (`<=` test
/// first, then `<` before the increment).
fn for_each_vertex(r: &GridRect<i32>, mut f: impl FnMut(i32, i32)) {
    let mut z = r.y1;
    if z > r.y2 {
        return;
    }
    loop {
        let mut x = r.x1;
        if x <= r.x2 {
            loop {
                f(x, z);
                let more = x < r.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let more = z < r.y2;
        z = z.wrapping_add(1);
        if !more {
            break;
        }
    }
}

/// `EffectMaps` (sizeof 0x70 + MeshBuilder).
pub struct EffectMaps {
    /// A count (type not yet identified).
    /// The terrain map, with its reference count increased, taken by Init.
    terrain_map: RefCell<Option<Rc<dyn TerrainMapInterface>>>,
    /// The terrain's sea level at Init.
    pub sea_level: Cell<f32>,
    /// A list of lists of floats: one map (Init makes one), `verts_x` * `verts_z`.
    pub maps: RefCell<Vec<Vec<f32>>>,
    /// Cell counts.
    pub cell_count_x: Cell<u32>,
    pub cell_count_z: Cell<u32>,
    /// Vertex counts (cells + 1).
    pub verts_x: Cell<u32>,
    pub verts_z: Cell<u32>,
    /// Cell width, truncated to an integer.
    pub cell_width: Cell<u32>,
    /// 1 / cell width.
    pub inv_cell_width: Cell<f32>,
    /// The map's bounds {0, 0, cells x, cells z}.
    pub bounds: Cell<GridRect<i32>>,
    /// The mesh must be rebuilt.
    pub dirty: Cell<u8>,
    /// The debug mesh.
    pub mesh_builder: RefCell<MeshBuilder>,
}

impl EffectMaps {
    /// Creates the maps with no terrain map, no maps, not dirty, and an empty mesh builder.
    /// [`init`] fills in the rest.
    pub fn new() -> Rc<Self> {
        Rc::new(EffectMaps {
            terrain_map: RefCell::new(None),
            sea_level: Cell::new(0.0),
            maps: RefCell::new(Vec::new()),
            cell_count_x: Cell::new(0),
            cell_count_z: Cell::new(0),
            verts_x: Cell::new(0),
            verts_z: Cell::new(0),
            cell_width: Cell::new(0),
            inv_cell_width: Cell::new(0.0),
            bounds: Cell::new(GridRect::default()),
            dirty: Cell::new(0),
            mesh_builder: RefCell::new(MeshBuilder::new()),
        })
    }

    fn terrain(&self) -> Rc<dyn TerrainMapInterface> {
        self.terrain_map.borrow().clone().expect("cSC4EffectMaps+0x18 null (the original does not test)")
    }

    /// Does nothing when the maps already exist.
    /// Stores the terrain map, taking a reference to the new one before releasing the old one.
    /// Reads the sea level, the cell counts and the cell width (converted to a 64-bit integer, keeping the low 32 bits).
    /// Sets the vertex counts, the inverse width `1.0 / width`, the bounds, and one map of `verts_x * verts_z` zeros.
    pub fn init(&self) -> bool {
        if !self.maps.borrow().is_empty() {
            return true;
        }
        let sp = ctx().try_terrain_map();
        let same = match (&*self.terrain_map.borrow(), &sp) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.terrain_map.replace(sp);
            drop(old);
        }
        let t = self.terrain();
        self.sea_level.set(t.get_sea_level());
        self.cell_count_x.set(t.cell_count_x().cast_unsigned());
        self.cell_count_z.set(t.cell_count_z().cast_unsigned());
        let w = cvttss2si64(t.cell_width()).trunc::<u32>();
        self.cell_width.set(w);
        let (cx, cz) = (self.cell_count_x.get(), self.cell_count_z.get());
        self.verts_x.set(cx.wrapping_add(1));
        self.verts_z.set(cz.wrapping_add(1));
        self.inv_cell_width.set(1.0f32 / w.to_f32_lossy());
        self.bounds.set(GridRect { x1: 0, y1: 0, x2: cx.cast_signed(), y2: cz.cast_signed() });
        let mut maps = self.maps.borrow_mut();
        maps.resize(1, Vec::new());
        let n = self.verts_z.get().wrapping_mul(self.verts_x.get());
        maps[0].resize(n as usize, 0.0);
        true
    }

    /// Releases the terrain map and destroys the maps, back to front.
    pub fn shutdown(&self) -> bool {
        let t = self.terrain_map.borrow_mut().take();
        drop(t);
        let mut maps = self.maps.borrow_mut();
        while maps.pop().is_some() {}
        true
    }

    /// Draws nothing when there are no maps.
    /// Rebuilds the mesh when dirty, sets the render state (1, 1, 1, 1, 1, 0, 0, 3, 4, 5, 4, 0.9, 1, -1) and renders the mesh.
    pub fn draw_terrain_maps(&self, dc: &DrawContext) {
        if self.maps.borrow().is_empty() {
            return;
        }
        if self.dirty.get() != 0 {
            self.update_maps_mesh();
        }
        self.dirty.set(0);
        let mut rs = PackedRenderStateBits { state: 0, mask: 0 };
        rs.pack_render_state(true, true, true, true, true, 0, false, 3, 4, 5, 4, 0.9, 1, -1);
        draw_context_set_render_state(dc, rs);
        let mut mb = self.mesh_builder.borrow_mut();
        mb.mesh();
        draw_context_render_mesh(dc, &mut mb);
    }

    /// Rebuilds the debug mesh with light (0.25, 0.5, 1) and normal (0, 1, 0).
    /// For every vertex of map 0 with a nonzero value, adds a box 0.9 cells wide from the terrain altitude `t` up to the top.
    /// Where the terrain is above [`map_vertex_height`] `h`, the box is red with top `(t - h) + (t - h) + h`; otherwise it is yellow with top `h`.
    /// Also adds a blue flat box 0.2 cells wide at the top, whose upper corners (2, 3, 6, 7) are pushed along [`map_lerped_normal`] times the cell width.
    /// Widths are `0.45 * w` and `w * 0.1`, computed in f64 and cast to f32.
    pub fn update_maps_mesh(&self) {
        if self.maps.borrow().is_empty() {
            return;
        }
        let mut mb = self.mesh_builder.borrow_mut();
        mb.clear();
        mb.set_dir_light(&[0.25, 0.5, 1.0]);
        mb.c3(&K_COLOR_YELLOW);
        mb.n(&[0.0, 1.0, 0.0]);
        if self.verts_z.get() == 0 {
            return;
        }
        // cvtsi2ss of the zero-extended u32.
        let w = self.cell_width.get().to_f32_lossy();
        let k45 = (0.45f64 * f64::from(w)).to_f32_lossy();
        let k10 = (f64::from(w) * 0.1f64).to_f32_lossy();
        let mut z = 0u32;
        loop {
            if self.verts_x.get() != 0 {
                let zw = (z.cast_signed()).to_f32_lossy() * w;
                let (zmin45, zmax45) = (zw - k45, zw + k45);
                let (zmin10, zmax10) = (zw - k10, zw + k10);
                let mut x = 0u32;
                loop {
                    let vx = self.verts_x.get();
                    let m = self.maps.borrow()[0][vx.wrapping_mul(z).wrapping_add(x) as usize];
                    if m != 0.0 {
                        let t = self.terrain().get_altitude_at_vertex(x.cast_signed(), z.cast_signed());
                        let h = self.map_vertex_height(0, x, z);
                        let (top, color) = if t > h {
                            let d = t - h;
                            (d + d + h, &K_COLOR_RED)
                        } else {
                            (h, &K_COLOR_YELLOW)
                        };
                        mb.c3(color);
                        let xw = (x.cast_signed()).to_f32_lossy() * w;
                        let b1 = BoundingBox {
                            min: Vector3 { x: xw - k45, y: t, z: zmin45 },
                            max: Vector3 { x: xw + k45, y: top, z: zmax45 },
                        };
                        let mut c = [Vector3::default(); 8];
                        make_box_corners(&b1, &mut c);
                        add_box_mesh(&mut mb, &c);
                        mb.c3(&K_COLOR_BLUE);
                        let n = self.map_lerped_normal(0, xw, zw);
                        let b2 = BoundingBox {
                            min: Vector3 { x: xw - k10, y: top, z: zmin10 },
                            max: Vector3 { x: xw + k10, y: top, z: zmax10 },
                        };
                        make_box_corners(&b2, &mut c);
                        let (ox, oy, oz) = (n.x * w, w * n.y, w * n.z);
                        for i in [2usize, 3, 6, 7] {
                            c[i].x += ox;
                            c[i].y += oy;
                            c[i].z += oz;
                        }
                        add_box_mesh(&mut mb, &c);
                    }
                    x += 1;
                    if x >= self.verts_x.get() {
                        break;
                    }
                }
            }
            z += 1;
            if z >= self.verts_z.get() {
                break;
            }
        }
    }

    /// Sets values in map `idx` (1-based; out-of-range indices return early without marking the maps dirty).
    /// For `radius + 1` rings, every vertex of the rect clipped to the bounds becomes the larger of its current value and `value`.
    /// After each ring the clipped rect grows by one on each side, and `value` is scaled by `1.0 - 1.0 / (radius + 1.0)`.
    pub fn set_value_above_terrain(&self, idx: u32, rect: &GridRect<i32>, value: f32, radius: u32) {
        let mut r = *rect;
        let mut maps = self.maps.borrow_mut();
        if maps.len() as u64 <= u64::from(idx.wrapping_sub(1)) {
            return;
        }
        let scale = 1.0f32 - 1.0f32 / (radius.to_f32_lossy() + 1.0f32);
        let mut cur = value;
        let bounds = self.bounds.get();
        let vx = self.verts_x.get();
        let map = &mut maps[idx.wrapping_sub(1) as usize];
        let mut i = 0u32;
        loop {
            let a = r;
            if r.intersect_rect(&a, &bounds) {
                for_each_vertex(&r, |x, z| {
                    let k = vx.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
                    map[k] = if cur > map[k] { cur } else { map[k] };
                });
            }
            r.x1 = r.x1.wrapping_sub(1);
            r.y1 = r.y1.wrapping_sub(1);
            r.x2 = r.x2.wrapping_add(1);
            r.y2 = r.y2.wrapping_add(1);
            cur *= scale;
            let more = i != radius;
            i = i.wrapping_add(1);
            if !more {
                break;
            }
        }
        self.dirty.set(1);
    }

    /// Sets the rect clipped to the bounds to 0 in map `idx` (1-based; out-of-range indices return early without marking the maps dirty).
    pub fn reset_value_to_terrain(&self, idx: u32, rect: &GridRect<i32>) {
        let mut r = *rect;
        let mut maps = self.maps.borrow_mut();
        if maps.len() as u64 <= u64::from(idx.wrapping_sub(1)) {
            return;
        }
        let vx = self.verts_x.get();
        let map = &mut maps[idx.wrapping_sub(1) as usize];
        let a = r;
        if r.intersect_rect(&a, &self.bounds.get()) {
            for_each_vertex(&r, |x, z| {
                map[vx.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize] = 0.0;
            });
        }
        self.dirty.set(1);
    }

    /// Zeroes map 0.
    pub fn clear_maps(&self) {
        let mut maps = self.maps.borrow_mut();
        maps[0].fill(0.0);
    }
}

impl Drop for EffectMaps {
    /// Drops the mesh builder and the maps with the fields, then releases the terrain map.
    fn drop(&mut self) {
        drop(self.terrain_map.borrow_mut().take());
    }
}

impl Object for EffectMaps {
    // Answers the EffectMapsInterface interface (IID 0x0a5eaa1a) at the object's base.
    // Otherwise answers the base unknown interface (IID 1) at the second sub-object.
    // AddRef and Release are the base's defaults with no side effect.
    // The Object defaults.
    framework::interfaces! { EffectMaps {
        dyn EffectMapsInterface,
        dyn Object,
    } }
}

impl EffectMapsInterface for EffectMaps {
    /// Returns the constant 2; [`init`] only creates one map.
    fn map_count(&self) -> i32 {
        2
    }

    /// Returns the x vertex count.
    fn map_verts_x(&self) -> i32 {
        self.verts_x.get().cast_signed()
    }

    /// Returns the z vertex count.
    fn map_verts_z(&self) -> i32 {
        self.verts_z.get().cast_signed()
    }

    /// Interpolates the height around `(x, z) / width`, floored to a vertex index.
    /// The four neighbours come from [`map_vertex_height`], in the order (i, j), (i, j+1), (i+1, j), (i+1, j+1).
    /// The fractions subtract the integer index as an unsigned value.
    /// The x fraction interpolates along z: `a = fx * (h11 - h10) + h10`, `b = fx * (h01 - h00) + h00`, result `(a - b) * fz + b`.
    fn map_lerped_height(&self, idx: u32, q1: f32, q2: f32) -> f32 {
        let inv = self.inv_cell_width.get();
        let x = q1 * inv;
        let z = q2 * inv;
        let ix = floor_magic(x).cast_unsigned();
        let iz = floor_magic(z).cast_unsigned();
        let fx = x - ix.to_f32_lossy();
        let fz = z - iz.to_f32_lossy();
        let h00 = self.map_vertex_height(idx, ix, iz);
        let h01 = self.map_vertex_height(idx, ix, iz.wrapping_add(1));
        let h10 = self.map_vertex_height(idx, ix.wrapping_add(1), iz);
        let h11 = self.map_vertex_height(idx, ix.wrapping_add(1), iz.wrapping_add(1));
        let a = fx * (h11 - h10) + h10;
        let b = fx * (h01 - h00) + h00;
        (a - b) * fz + b
    }

    /// Always reads map 0; the index is ignored.
    /// With terrain altitude `t` and map value `m`: under the sea the result is `max(t, (m + sea) + UNDER_SEA_OFFSET)`, keeping `t` only when it is strictly greater.
    /// Otherwise the result is `t + m`.
    fn map_vertex_height(&self, _idx: u32, x: u32, z: u32) -> f32 {
        let t = self.terrain().get_altitude_at_vertex(x.cast_signed(), z.cast_signed());
        let m = self.maps.borrow()[0][z.wrapping_mul(self.verts_x.get()).wrapping_add(x) as usize];
        let sea = self.sea_level.get();
        if sea > t {
            let v = m + sea + UNDER_SEA_OFFSET;
            if t > v { t } else { v }
        } else {
            t + m
        }
    }

    /// Computes the surface normal from central differences of [`map_vertex_height`] over a 4x4 neighbourhood clamped to [0, cells], lerped by the fractions in a fixed order (12 calls).
    /// With `k = 1 / sqrt(dz'^2 + 1 + dx'^2)`, where the slopes are scaled by `inv_width * 0.5`, the normal is `(-(dz' * k), k, -(k * dx'))`.
    fn map_lerped_normal(&self, idx: u32, q1: f32, q2: f32) -> Vector3 {
        let inv = self.inv_cell_width.get();
        let x = q1 * inv;
        let z = q2 * inv;
        let ix = floor_magic(x);
        let iz = floor_magic(z);
        let fx = x - ix.cast_unsigned().to_f32_lossy();
        let fz = z - iz.cast_unsigned().to_f32_lossy();
        let cx = self.cell_count_x.get().cast_signed();
        let cz = self.cell_count_z.get().cast_signed();
        let x0 = ix.wrapping_sub(1).max(0);
        let x2 = {
            let v = ix.wrapping_add(1);
            if v > cx { cx } else { v }
        };
        let x3 = {
            let v = ix.wrapping_add(2);
            if v < cx { v } else { cx }
        };
        let z0 = iz.wrapping_sub(1).max(0);
        let z2 = {
            let v = iz.wrapping_add(1);
            if v > cz { cz } else { v }
        };
        let z3 = {
            let v = iz.wrapping_add(2);
            if v < cz { v } else { cz }
        };
        let h = |a: i32, b: i32| self.map_vertex_height(idx, a.cast_unsigned(), b.cast_unsigned());
        let h_i_zlo = h(ix, z0);
        let h_i_z = h(ix, iz);
        let h_i_zhi = h(ix, z2);
        let h_i_zhi2 = h(ix, z3);
        let dz_lo = h_i_zhi - h_i_zlo;
        let zlerp_lo = (h_i_zhi2 - h_i_z - dz_lo) * fz + dz_lo;
        let h_x2_zlo = h(x2, z0);
        let h_x2_z = h(x2, iz);
        let h_x2_zhi = h(x2, z2);
        let h_x2_zhi2 = h(x2, z3);
        let dz_hi = h_x2_zhi - h_x2_zlo;
        let slope_z = ((h_x2_zhi2 - h_x2_z - dz_hi) * fz + dz_hi - zlerp_lo) * fx + zlerp_lo;
        let h_x0_z = h(x0, iz);
        let h_x3_z = h(x3, iz);
        let dx_lo = h_x2_z - h_x0_z;
        let xlerp_lo = (h_x3_z - h_i_z - dx_lo) * fx + dx_lo;
        let h_x0_zhi = h(x0, z2);
        let h_x3_zhi = h(x3, z2);
        let dx_hi = h_x2_zhi - h_x0_zhi;
        let slope_x = ((h_x3_zhi - h_i_zhi - dx_hi) * fx + dx_hi - xlerp_lo) * fz + xlerp_lo;
        let half_scale = inv * 0.5f32;
        let scaled_x = slope_x * half_scale;
        let scaled_z = half_scale * slope_z;
        let k = 1.0f32 / (scaled_x * scaled_x + 1.0f32 + scaled_z * scaled_z).sqrt();
        Vector3 { x: -(scaled_x * k), y: k, z: -(k * scaled_z) }
    }

    /// Adds to map `idx` (1-based; out-of-range indices return early without marking the maps dirty).
    /// For `radius + 1` rings, every vertex of the rect clipped to the bounds gets `cell + value / (radius + 1)`.
    /// After each ring the clipped rect grows by one on each side.
    fn add_rect_to_map(&self, idx: u32, rect: &GridRect<i32>, value: f32, radius: u32) {
        let mut r = *rect;
        let mut maps = self.maps.borrow_mut();
        if maps.len() as u64 <= u64::from(idx.wrapping_sub(1)) {
            return;
        }
        let rings = radius.wrapping_add(1);
        let add = value / rings.to_f32_lossy();
        let bounds = self.bounds.get();
        let vx = self.verts_x.get();
        let map = &mut maps[idx.wrapping_sub(1) as usize];
        let mut i = 0u32;
        loop {
            let a = r;
            if r.intersect_rect(&a, &bounds) {
                for_each_vertex(&r, |x, z| {
                    let k = vx.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
                    map[k] += add;
                });
            }
            r.x1 = r.x1.wrapping_sub(1);
            r.y1 = r.y1.wrapping_sub(1);
            r.x2 = r.x2.wrapping_add(1);
            r.y2 = r.y2.wrapping_add(1);
            i = i.wrapping_add(1);
            if i == rings {
                break;
            }
        }
        self.dirty.set(1);
    }
}
