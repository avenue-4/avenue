//! Layout: an initialized flag, three behaviour flags (ignore depth buffer, use water altitude, use network altitude), the marked cells, the cell size and its inverse, the cell color, optional per-cell colors, the packed render state, a depth-inverted color flag and color, and the network occupant filter.
//! Init takes the renderer from the global renderer slot, packs the render state, and creates the network occupant filter.

use av_iface::prelude::ctx;
use framework::cast::*;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{CellRegion, GridPoint};

/// The default cell color the ctor writes at `cell_color` (-2134900544).
pub const DEFAULT_CELL_COLOR: u32 = 0x80c0_00c0;
/// The network flags of the NetworkOccupantFilter Init builds (8015).
pub const MARKED_CELL_NETWORK_FLAGS: u32 = 0x1f4f;

/// Plain-data state of a [`MarkedCellView`] (everything except the occupant filter handle).
#[derive(Clone, Debug, PartialEq)]
pub struct MarkedCellState {
    pub initialized: bool,
    pub ignore_depth_buffer: bool,
    pub use_water_altitude: bool,
    pub use_network_altitude: bool,
    pub cells: Vec<GridPoint<i32>>,
    pub cell_size: [f32; 2],
    /// Holds the reciprocal of the cell size, `1.0f / size`.
    pub inv_cell_size: [f32; 2],
    /// Packed ABGR color (r in the low byte).
    pub cell_color: u32,
    pub cell_colors: Vec<u32>,
    /// The packed render state that Init fills in (8 bytes, av_scene3d's layout).
    pub render_state: u64,
    pub depth_invert: bool,
    pub cell_color_depth_invert: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<MarkedCellState>();
};

impl Default for MarkedCellState {
    /// Uninitialized, ignore-depth set, other flags clear, 16x16 cells, default color, no cells.
    fn default() -> Self {
        Self {
            initialized: false,
            ignore_depth_buffer: true,
            use_water_altitude: false,
            use_network_altitude: false,
            cells: Vec::new(),
            cell_size: [16.0, 16.0],
            inv_cell_size: [0.0625, 0.0625],
            cell_color: DEFAULT_CELL_COLOR,
            cell_colors: Vec::new(),
            render_state: 0,
            depth_invert: false,
            cell_color_depth_invert: 0,
        }
    }
}

/// `MarkedCellView`.
#[derive(Default)]
pub struct MarkedCellView {
    /// Plain-data state; never borrowed across calls into the draw context or the occupant manager except for read-only cell iteration.
    pub st: RefCell<MarkedCellState>,
    /// The network occupant filter; the old one is released when it is replaced.
    pub filter: RefCell<Option<Rc<dyn av_iface::OccupantFilterInterface>>>,
}

/// The float -> byte conversion `SetCellColor` inlines: the bits of `x + 49152.0f` minus those of
/// 49152.0f (0x47400000) are `round(x * 256)`, and `v - (v >> 8)` folds 256 to 255.
fn color_channel(x: f32) -> u32 {
    let v = (x + 49152.0f32).to_bits().wrapping_sub(0x4740_0000);
    v.wrapping_sub(v >> 8)
}

/// The packing SetCellColor/SetCellColorDepthInvert share (r low byte .. a high byte).
fn pack_color(c: &[f32; 4]) -> u32 {
    let r = u32::from(color_channel(c[0]).trunc::<u8>());
    let g = u32::from((color_channel(c[1]) << 8).trunc::<u16>());
    let b = (color_channel(c[2]) << 16) & 0xff_0000;
    let a = color_channel(c[3]) << 24;
    r | g | b | a
}

impl MarkedCellView {
    /// Starts uninitialized, with the ignore-depth flag set, the other flags clear, and no cells or per-cell colors. The cell size is 16x16 (inverse 0.0625), the color is 0x80c000c0, and there is no occupant filter.
    pub fn new() -> Self {
        MarkedCellView::default()
    }

    /// Returns true straight away when already initialized.
    /// Otherwise, with a renderer present, fetches its draw context (result unused), packs the render state (depth compare -1 instead of 3 when the ignore-depth flag is set), and replaces the network occupant filter with a new one using flags 8015, releasing the old one. Then marks itself initialized and returns true.
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        if let Some(any) = ctx().try_renderer() {
            let renderer = any.clone();
            // Fetches the renderer's draw context; the result is not used.
            renderer.get_draw_context();
            // Packs the render state. When the ignore-depth flag is set, the first parameter is 0 and the depth compare is -1; otherwise they are 1 and 3.
            let (b2, depth) = if self.st.borrow().ignore_depth_buffer { (false, -1) } else { (true, 3) };
            let rs = self.st.borrow().render_state;
            let mut packed = ::av_scene3d::packed_render_state::PackedRenderStateBits {
                state: rs.trunc::<u32>(),
                mask: (rs >> 32) as u32,
            };
            packed.pack_render_state(true, false, b2, false, true, 0, true, depth, 4, 5, -1, -1.0f32, 1, -1);
            self.st.borrow_mut().render_state = u64::from(packed.state) | u64::from(packed.mask) << 32;
            // A new network occupant filter is created, with `flags` set to 8015; when it is
            // not the current `filter`: it is stored, and the old one is released (the Rc's drop).
            let filter = ::av_lib::occupant_filter::NetworkOccupantFilter::default();
            filter.flags.set(MARKED_CELL_NETWORK_FLAGS);
            let filter: Rc<dyn av_iface::OccupantFilterInterface> = Rc::new(filter);
            let old = self.filter.borrow_mut().replace(filter);
            drop(old);
        }
        self.st.borrow_mut().initialized = true;
        true
    }

    /// Shutdown: when initialized, releases the network occupant filter and clears the initialized flag.
    pub fn shutdown(&self) {
        if !self.st.borrow().initialized {
            return;
        }
        let f = self.filter.borrow_mut().take();
        drop(f);
        self.st.borrow_mut().initialized = false;
    }

    /// Sets the ignore-depth-buffer flag.
    pub fn set_should_ignore_depth_buffer(&self, v: bool) {
        self.st.borrow_mut().ignore_depth_buffer = v;
    }

    /// Sets the use-water-altitude flag.
    pub fn set_should_use_water_altitude(&self, v: bool) {
        self.st.borrow_mut().use_water_altitude = v;
    }

    /// Sets the use-network-altitude flag.
    pub fn set_should_use_network_altitude(&self, v: bool) {
        self.st.borrow_mut().use_network_altitude = v;
    }

    /// Sets the cell color (packed RGBA) and clears the per-cell colors, so the single color is used.
    pub fn set_cell_color(&self, c: &[f32; 4]) {
        let mut st = self.st.borrow_mut();
        st.cell_color = pack_color(c);
        st.cell_colors.clear();
    }

    /// Sets the depth-inverted color (packed RGBA) and enables the depth-inverted color flag.
    pub fn set_cell_color_depth_invert(&self, c: &[f32; 4]) {
        let mut st = self.st.borrow_mut();
        st.cell_color_depth_invert = pack_color(c);
        st.depth_invert = true;
    }

    /// Replaces the per-cell colors with the given list; a no-op when it is the same vector.
    pub fn set_cell_colors(&self, colors: &[u32]) {
        let mut st = self.st.borrow_mut();
        let v = &mut st.cell_colors;
        if std::ptr::eq(v.as_ptr(), colors.as_ptr()) && v.len() == colors.len() {
            return;
        }
        v.clear();
        v.extend_from_slice(colors);
    }

    /// Sets the cell size.
    pub fn set_cell_size(&self, x: f32, y: f32) {
        let mut st = self.st.borrow_mut();
        st.cell_size = [x, y];
        st.inv_cell_size = [1.0f32 / x, 1.0f32 / y];
    }

    /// Adds one marked cell at (x, z).
    pub fn add_marked_cell(&self, x: i32, z: i32) {
        self.st.borrow_mut().cells.push(GridPoint { x, y: z });
    }

    /// Removes all marked cells.
    pub fn clear_marked_cells(&self) {
        self.st.borrow_mut().cells.clear();
    }

    /// Adds every cell in the region, with x from x1 to x2 and y from y1 to y2 inclusive, in that order. A cell is added only when its bit is set and it lies within the region's width and height.
    /// The bit is read from the row word at dy / 32, shifted by dy, with the shift count taken mod 32.
    pub fn add_marked_cell_region(&self, r: &CellRegion<i32>) {
        let b = r.bounds;
        if b.x1 > b.x2 {
            return;
        }
        let mut st = self.st.borrow_mut();
        let cells = &mut st.cells;
        let mut x = b.x1;
        loop {
            let mut y = b.y1;
            if y <= b.y2 {
                loop {
                    let dx = x.wrapping_sub(b.x1).cast_unsigned();
                    let dy = y.wrapping_sub(b.y1).cast_unsigned();
                    if r.width > dx && r.height > dy && (r.rows[dx as usize][(dy >> 5) as usize] >> (dy & 31)) & 1 != 0
                    {
                        cells.push(GridPoint { x, y });
                    }
                    if y >= b.y2 {
                        break;
                    }
                    y += 1;
                }
            }
            let more = x < b.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Appends each of the given cells, in order.
    pub fn add_marked_cells(&self, cells: &[GridPoint<i32>]) {
        self.st.borrow_mut().cells.extend_from_slice(cells);
    }

    /// With no cells, returns true and draws nothing.
    /// Otherwise saves the depth offset and sets it to 4, resets the model-view transform, applies the render state and an identity model transform, and draws the cells with the cell color when there are no per-cell colors, or with the per-cell colors otherwise.
    /// When the depth-inverted flag is set and render property 33 is off, enables the depth test, sets the depth func to 4, enables blending with blend (1, 1), and draws the cells with the depth-inverted color.
    /// Restores the saved depth offset and returns true.
    pub fn update_with(&self, dc: &mut dyn MarkedCellDrawContext) -> bool {
        let (per_cell, render_state, cell_color, depth_invert, invert_color) = {
            let st = self.st.borrow();
            if st.cells.is_empty() {
                return true;
            }
            (!st.cell_colors.is_empty(), st.render_state, st.cell_color, st.depth_invert, st.cell_color_depth_invert)
        };
        let saved = dc.depth_offset();
        dc.set_depth_offset(4);
        dc.reset_model_view_transform();
        dc.set_render_state(render_state);
        let row = |x: f32, y: f32, z: f32| av_iface::types::Vector3 { x, y, z };
        let identity = av_iface::types::Transform {
            generation: 0,
            flags: 0,
            rot: av_iface::types::Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        dc.set_model_transform(&identity);
        let color = if per_cell { None } else { Some(cell_color) };
        self.draw_cells(dc, color);
        if depth_invert && !dc.render_property_bool(33) {
            dc.enable_depth_test_flag(true);
            dc.set_depth_func(4);
            dc.enable_blend_state_flag(true);
            dc.set_blend_func(1, 1);
            self.draw_cells(dc, Some(invert_color));
        }
        dc.set_depth_offset(saved);
        true
    }

    /// `MarkedCellView::Update` over the `DrawContext` the interfaces pass: every call on it
    /// goes through its interior cells, so the shared reference is its
    /// [`MarkedCellDrawContext`] view.
    pub fn update(&self, dc: &::av_scene3d::draw_context::DrawContext) -> bool {
        let mut r = dc;
        self.update_with(&mut r)
    }

    /// Draws the marked cells as quads. When `color` is given it is used for every cell; `None` uses each cell's own per-cell color.
    /// Each quad has four vertices (x, altitude, z, color) in a buffer of 1024 vertices, drawn as two triangles (six indices). The buffer is submitted when full and at the end.
    /// With a cell size of 16x16, cells outside the terrain (x at or beyond the cell count in x, or z beyond the count in z; compared unsigned) are skipped. Vertex positions are (x * 16, z * 16) plus the corner offsets. Altitude comes from the terrain, raised to the water level when the water-altitude flag is set and the water is higher. A quad is drawn only if vertex 0 or 2 is inside the view frustum.
    /// With the network-altitude flag, the cell's first network occupant sets the altitudes: its altitude at (x, z), plus 15.5 when the flags include 0x304. The cell is skipped when the flags include `0x10_0000` and the low byte of its active edges is 0.
    /// Triangles use the reversed split when the terrain triangulation is flipped at (x, z), otherwise the forward split. The buffer is flushed when its count before the addition is at least 1020.
    /// For other cell sizes, the corners (cell plus integer offsets) are clamped to [0, cell count] and multiplied by the cell size. The terrain index is the floor of position / 16, computed with the float rounding trick. Triangles use the forward split, and the buffer is flushed when its count before the addition is greater than 1019.
    pub fn draw_cells(&self, dc: &mut dyn MarkedCellDrawContext, color: Option<u32>) {
        let terrain = ctx().terrain();
        let cx = terrain.cell_count_x().cast_unsigned();
        let cz = terrain.cell_count_z().cast_unsigned();
        let row = cx.wrapping_add(1);
        // Read-only borrow of the plain state; the draw context never re-enters this view.
        let st = self.st.borrow();
        let cells = &st.cells;
        // `(end - begin) >> 3` in eax, then `testl; jle`.
        let n = (cells.len().trunc::<u32>()).cast_signed();
        let size = st.cell_size;
        let mut vb = vec![MarkedCellVertex::default(); 1024];
        let mut ib = vec![0u16; 1536];
        let mut nv: i32 = 0;
        let mut ni: i32 = 0;
        let cell_color = |i: usize| match color {
            Some(c) => c,
            None => st.cell_colors[i],
        };
        let flush = |dc: &mut dyn MarkedCellDrawContext, vb: &[MarkedCellVertex], ib: &[u16], nv: i32, ni: i32| {
            dc.set_vertex_buffer(1, nv.cast_unsigned(), &vb[..nv.wrap::<usize>()]);
            dc.draw_prims_indexed(0, ni, &ib[..ni.wrap::<usize>()]);
        };
        if n <= 0 {
            return;
        }
        let in_frustum =
            |dc: &dyn MarkedCellDrawContext, v: &MarkedCellVertex| dc.is_point_in_view_frustum(&[v.x, v.y, v.z]);
        let water = st.use_water_altitude;
        if size[0] == 16.0 && size[1] == 16.0 {
            let walk = [row, 1, !cx];
            for i in 0..n.wrap::<usize>() {
                let b = nv.wrap::<usize>();
                let c = cell_color(i);
                for v in &mut vb[b..b + 4] {
                    v.color = c;
                }
                let (x, z) = (cells[i].x.cast_unsigned(), cells[i].y.cast_unsigned());
                if x >= cx || z >= cz {
                    continue;
                }
                let mut idx = z.wrapping_mul(row).wrapping_add(x);
                let fx = (x << 4).cast_signed().to_f32_lossy();
                let fz = (z << 4).cast_signed().to_f32_lossy();
                let flipped = terrain.is_triangulation_flipped(x, z);
                for k in 0..4 {
                    if k > 0 {
                        idx = walk[k - 1].wrapping_add(idx);
                    }
                    let v = &mut vb[b + k];
                    v.x = DRAW_CELLS_OFFSETS_F[k][0] + fx;
                    v.z = DRAW_CELLS_OFFSETS_F[k][1] + fz;
                    v.y = terrain.get_altitude_by_index(idx.cast_signed());
                    if water {
                        let w = terrain.get_water_level_by_index(idx.cast_signed());
                        if w > v.y {
                            v.y = w;
                        }
                    }
                }
                if !in_frustum(dc, &vb[b]) && !in_frustum(dc, &vb[b + 2]) {
                    continue;
                }
                if st.use_network_altitude
                    && self.network_altitudes(&mut vb[b..b + 4], x.cast_signed(), z.cast_signed())
                {
                    continue;
                }
                let tri = if flipped { N_TRI_REVERSE } else { N_TRI_FORWARD };
                for (j, t) in tri.iter().enumerate() {
                    ib[ni.wrap::<usize>() + j] = t.wrapping_add(nv.trunc::<u16>());
                }
                let old = nv;
                nv += 4;
                ni += 6;
                if old >= 1020 {
                    flush(dc, &vb, &ib, nv, ni);
                    nv = 0;
                    ni = 0;
                }
            }
        } else {
            for i in 0..n.wrap::<usize>() {
                let b = nv.wrap::<usize>();
                let c = cell_color(i);
                for v in &mut vb[b..b + 4] {
                    v.color = c;
                }
                for k in 0..4 {
                    let mut vx = (DRAW_CELLS_OFFSETS_I[k][0].cast_unsigned()).wrapping_add(cells[i].x.cast_unsigned());
                    let mut vz = (DRAW_CELLS_OFFSETS_I[k][1].cast_unsigned()).wrapping_add(cells[i].y.cast_unsigned());
                    if vx > cx {
                        vx = (((!vx).cast_signed()) >> 31).cast_unsigned() & cx;
                    }
                    if vz > cz {
                        vz = (((!vz).cast_signed()) >> 31).cast_unsigned() & cz;
                    }
                    let px = vx.cast_signed().to_f32_lossy() * size[0];
                    let pz = vz.cast_signed().to_f32_lossy() * size[1];
                    let gx = floor_by_magic(px * 0.0625);
                    let gz = floor_by_magic(pz * 0.0625);
                    let idx = gz.wrapping_mul(row).wrapping_add(gx);
                    let v = &mut vb[b + k];
                    v.x = px;
                    v.z = pz;
                    v.y = terrain.get_altitude_by_index(idx.cast_signed());
                    if water {
                        let w = terrain.get_water_level_by_index(idx.cast_signed());
                        if w > v.y {
                            v.y = w;
                        }
                    }
                }
                if !in_frustum(dc, &vb[b]) && !in_frustum(dc, &vb[b + 2]) {
                    continue;
                }
                for (j, t) in N_TRI_FORWARD.iter().enumerate() {
                    ib[ni.wrap::<usize>() + j] = t.wrapping_add(nv.trunc::<u16>());
                }
                let old = nv;
                nv += 4;
                ni += 6;
                if old > 1019 {
                    flush(dc, &vb, &ib, nv, ni);
                    nv = 0;
                    ni = 0;
                }
            }
        }
        if nv == 0 {
            return;
        }
        flush(dc, &vb, &ib, nv, ni);
    }

    /// Returns true when the cell should be skipped. Releases the network occupant, then the occupant.
    fn network_altitudes(&self, quad: &mut [MarkedCellVertex], x: i32, z: i32) -> bool {
        use av_iface::*;
        let om = ctx().occupant_manager();
        let filter = self.filter.borrow().clone();
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        if !om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, filter.as_ref()) {
            return false;
        }
        let Some(occ) = occ else { return false };
        let Some(net) = occ.as_network_occupant() else {
            return false;
        };
        let flags = net.get_network_flag();
        if flags & 0x10_0000 != 0 && net.get_active_edges().trunc::<u8>() == 0 {
            return true;
        }
        let lift = if flags.trunc::<u16>() & 0x304 != 0 { 15.5f32 } else { 0.0 };
        for v in quad.iter_mut() {
            v.y = net.get_altitude(v.x, v.z) + lift;
        }
        false
    }
}

/// Interface ID used to query for the network occupant interface.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;

/// Cell corner offsets as integers, used for cell sizes other than 16.
pub const DRAW_CELLS_OFFSETS_I: [[i32; 2]; 4] = [[0, 0], [0, 1], [1, 1], [1, 0]];
/// Cell corner offsets in world units, used for the 16x16 case.
pub const DRAW_CELLS_OFFSETS_F: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 16.0], [16.0, 16.0], [16.0, 0.0]];
/// Triangle indices for the forward split of a quad.
pub const N_TRI_FORWARD: [u16; 6] = [0, 1, 2, 0, 2, 3];
/// Triangle indices for the reversed split of a quad.
pub const N_TRI_REVERSE: [u16; 6] = [0, 1, 3, 3, 1, 2];

/// Computes floor(a) without a float-to-int conversion: adding 12582912.0 to a - 0.5 rounds it to an integer (ties to even), and one is added back when the result, as a float, equals a.
fn floor_by_magic(a: f32) -> u32 {
    let b = ((a + -0.5f32) + 12_582_912.0f32).to_bits();
    let lo = b.wrapping_sub(0x4b40_0000);
    let hi = b.wrapping_add(0xb4c0_0001);
    if a == hi.cast_signed().to_f32_lossy() { hi } else { lo }
}

/// A `DrawCells` vertex (eGDVertexFormat 1: position and diffuse, 16 B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarkedCellVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
}

/// What Update and `DrawCells` use from `DrawContext`.
pub trait MarkedCellDrawContext {
    /// The depth offset, read directly from the draw context.
    fn depth_offset(&self) -> i32;
    /// Sets the depth offset on the draw context.
    fn set_depth_offset(&mut self, d: i32);
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self);
    /// Sets the render state from its packed 64-bit value: state in the low half, mask in the high half.
    fn set_render_state(&mut self, rs: u64);
    /// `DrawContext::SetModelTransform(Transform` const&).
    fn set_model_transform(&mut self, t: &av_iface::types::Transform);
    /// Boolean value `i` of the render properties, at `0x40 * i + 0x38`.
    fn render_property_bool(&self, i: u32) -> bool;
    /// `DrawContext::EnableDepthTestFlag(bool)`.
    fn enable_depth_test_flag(&mut self, on: bool);
    /// `DrawContext::SetDepthFunc(int)`.
    fn set_depth_func(&mut self, f: i32);
    /// `DrawContext::EnableBlendStateFlag(bool)`.
    fn enable_blend_state_flag(&mut self, on: bool);
    /// `DrawContext::SetBlendFunc(int`, int).
    fn set_blend_func(&mut self, src: i32, dst: i32);
    /// Asks the view utilities whether a point is inside the view frustum.
    fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool;
    /// Sets the vertex buffer from the given vertices and format.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, vertices: &[MarkedCellVertex]);
    /// Draws indexed primitives of the given type.
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16]);
}

impl MarkedCellDrawContext for &::av_scene3d::draw_context::DrawContext {
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    /// Sets the depth offset on the draw context.
    fn set_depth_offset(&mut self, d: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, d);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    fn set_render_state(&mut self, rs: u64) {
        let s = ::av_scene3d::packed_render_state::PackedRenderStateBits {
            state: rs.trunc::<u32>(),
            mask: (rs >> 32) as u32,
        };
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, &s);
    }
    /// Sets the model transform.
    fn set_model_transform(&mut self, t: &av_iface::types::Transform) {
        ::av_scene3d::draw_context::DrawContext::set_model_transform(self, t);
    }
    fn render_property_bool(&self, i: u32) -> bool {
        self.render_properties.borrow().clone().expect("SC4DrawContext +0x50 (not checked)").bool_value(i)
    }
    /// Enables or disables the depth test.
    fn enable_depth_test_flag(&mut self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_depth_test_flag(self, on);
    }
    /// Sets the depth comparison function.
    fn set_depth_func(&mut self, f: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_func(self, f);
    }
    fn enable_blend_state_flag(&mut self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_blend_state_flag(self, on);
    }
    fn set_blend_func(&mut self, src: i32, dst: i32) {
        ::av_scene3d::draw_context::DrawContext::set_blend_func(self, src, dst);
    }
    /// Reads the view utilities from the draw context and asks whether the point is inside the view frustum. The renderer's init stores its view utilities in that slot; in this port it is an `Rc<ViewUtilitiesCell>`.
    fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool {
        let vu = self.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities, not checked)");
        vu.is_point_in_view_frustum(p)
    }
    /// Sets the vertex buffer from the given vertices and format.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, vertices: &[MarkedCellVertex]) {
        // SAFETY: the caller's vertices outlive the DrawPrimsIndexed that follows.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format,
                count,
                vertices.as_ptr().cast::<u8>(),
            );
        }
    }
    /// Draws indexed primitives of the given type.
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16]) {
        ::av_scene3d::draw_context::DrawContext::draw_prims_indexed(self, prim, count, indices);
    }
}

// This view implements the base unknown interface. Its query method answers only that base interface and keeps no self-reference, so no `Rc` is handed out. The trait default (`None`) applies, since no caller requests an interface from a marked cell view.
impl framework::Object for MarkedCellView {
    // Reference counting is handled by `Rc`, so releasing the last reference takes no extra action.
}

impl av_iface::ViewObject3DInterface for MarkedCellView {
    /// Forwards to [`MarkedCellView::update`].
    fn update(&self, draw_context: &::av_scene3d::draw_context::DrawContext) -> bool {
        MarkedCellView::update(self, draw_context)
    }
    /// The default pick ignores its arguments and reports no hit by returning `0`.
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

impl Drop for MarkedCellView {
    /// Dropping the view releases the filter, frees the two vectors, then drops the base fields.
    fn drop(&mut self) {
        self.filter.get_mut().take();
    }
}

#[cfg(test)]
mod tests;

/// `MarkedCellView` through its face, as the lower crates hold it: each method is the class's,
/// at the same address.
impl av_iface::MarkedCellViewInterface for MarkedCellView {
    /// Adds the given cells to the set of marked cells.
    fn add_marked_cells(&self, cells: &[GridPoint<i32>]) {
        MarkedCellView::add_marked_cells(self, cells);
    }
    /// Initialises the marked cell view.
    fn init(&self) -> bool {
        MarkedCellView::init(self)
    }
    /// Shuts the marked cell view down.
    fn shutdown(&self) {
        MarkedCellView::shutdown(self);
    }
    /// Sets whether marked cells ignore the depth buffer.
    fn set_should_ignore_depth_buffer(&self, value: bool) {
        MarkedCellView::set_should_ignore_depth_buffer(self, value);
    }
    /// Sets whether marked cells use water altitude.
    fn set_should_use_water_altitude(&self, value: bool) {
        MarkedCellView::set_should_use_water_altitude(self, value);
    }
    /// Sets whether marked cells use network altitude.
    fn set_should_use_network_altitude(&self, value: bool) {
        MarkedCellView::set_should_use_network_altitude(self, value);
    }
    /// Sets the colours used for marked cells.
    fn set_cell_colors(&self, colors: &[u32]) {
        MarkedCellView::set_cell_colors(self, colors);
    }
    /// Sets the width and depth of each marked cell.
    fn set_cell_size(&self, width: f32, depth: f32) {
        MarkedCellView::set_cell_size(self, width, depth);
    }
    /// Removes all marked cells.
    fn clear_marked_cells(&self) {
        MarkedCellView::clear_marked_cells(self);
    }
}

/// Constructor registered at startup and handed out by the context's marked-cell-view statics.
pub fn new_marked_cell_view() -> Rc<dyn av_iface::MarkedCellViewInterface> {
    Rc::new(MarkedCellView::new())
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<MarkedCellState>();
    }

    #[test]
    fn new_view_has_original_defaults() {
        let v = MarkedCellView::new();
        let st = v.st.borrow();
        assert!(!st.initialized);
        assert!(st.ignore_depth_buffer);
        assert!(!st.use_water_altitude && !st.use_network_altitude && !st.depth_invert);
        assert_eq!(st.cell_size, [16.0, 16.0]);
        assert_eq!(st.inv_cell_size, [0.0625, 0.0625]);
        assert_eq!(st.cell_color, DEFAULT_CELL_COLOR);
        assert!(st.cells.is_empty() && st.cell_colors.is_empty());
        assert!(v.filter.borrow().is_none());
    }

    #[test]
    fn set_cell_size_keeps_inverse_in_step() {
        let v = MarkedCellView::new();
        v.set_cell_size(4.0, 8.0);
        assert_eq!(v.st.borrow().inv_cell_size, [0.25, 0.125]);
    }
}
