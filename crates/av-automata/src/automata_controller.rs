//! Controller grid and controller queue info. The grid buckets the automata controllers in tracts of 128x128 world units (8x8 cells); the queue info keeps the automata waiting at a controller and the queue point.

use av_iface::msg::{Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::cast::*;
use framework::random::Random;

/// Same object: the original compares raw pointers (`cmp` of the node value with the argument).
fn same<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// Same `AutomatonInterface` (null equals null), as the node compare of the list walks.
fn same_automaton(a: Option<&Rc<dyn AutomatonInterface>>, b: Option<&Rc<dyn AutomatonInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Floors `v` without calling floor: adds `-0.5` and then `12582912.0` (two f32 adds), and reads the bit pattern of the sum. `lo` is that pattern minus `0x4b400000` (round-to-even of v - 0.5) and `hi` is it minus `0x4b3fffff`; `hi` is used when `v` equals `hi` as a float, otherwise `lo` (NaN and unordered cases pick `lo`). Callers that store a byte keep the low byte, which is the same for `bits` and `lo`.
fn fast_floor(v: f32) -> i32 {
    let t = v + -0.5f32 + 12582912.0f32;
    let bits = t.to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_sub(0x4b3f_ffff);
    if v == hi.to_f32_lossy() { hi } else { lo }
}

/// ControllerGrid (sizeof 0x28 by the accesses).
#[derive(Default)]
pub struct ControllerGrid {
    /// A list of controllers for each tract, row-major
    /// (`(z << tract_shift) + x`). Vec keeps the list order (`push_back`, erase in place).
    pub tracts: Vec<Vec<Rc<dyn AutomataControllerInterface>>>,
    /// Tracts along x (`CellCountX` / 8, at most 255).
    pub tract_count_x: u8,
    /// Tracts along z (`CellCountZ` / 8, at most 255).
    pub tract_count_z: u8,
    /// The row stride of `tracts` as a shift: log2 of `tract_count_x` rounded up to a whole power of two.
    pub tract_shift: u8,
    /// `CellCountX` * 16.
    pub world_size_x: f32,
    /// `CellCountZ` * 16.
    pub world_size_z: f32,
}

impl ControllerGrid {
    /// Sizes the grid from the city: the tract counts along x and z (cell counts divided by 8), the row shift, the
    /// tract vector and the world sizes.
    pub fn init(&mut self) -> bool {
        let city = ctx().city();
        let cell_count_x = city.cell_count_x();
        self.init_from(cell_count_x, || city.cell_count_z())
    }

    /// Body of init after the X cell count; `cell_count_z` supplies the Z cell count.
    ///
    /// Every city of the original is square with a power-of-two tract count (8, 16 or 32), so its grid is that
    /// count on both axes with the count's log2 as the row shift. A giant city may be wider than deep or the
    /// reverse, and its tract count need not be a power of two (a 640-cell side has 80 tracts): each axis keeps its
    /// own count, and the rows are as long as the next power of two, so no two tracts share a list. The counts stop
    /// at 255 tracts (2040 cells), the most a tract coordinate (one byte) holds.
    pub fn init_from(&mut self, cell_count_x: i32, cell_count_z: impl FnOnce() -> i32) -> bool {
        let tracts_along = |cells: i32| (cells / 8).clamp(0, i32::from(u8::MAX)).trunc::<u8>();
        let tract_count = tracts_along(cell_count_x);
        let cell_count_z_value = cell_count_z();
        self.tract_count_x = tract_count;
        self.tract_count_z = tracts_along(cell_count_z_value);
        self.tract_shift = match tract_count {
            0 => 32,
            n => (u8::BITS - (n - 1).leading_zeros()).trunc::<u8>(),
        };
        let rows = usize::from(self.tract_count_z);
        self.tracts.resize_with(if tract_count == 0 { 0 } else { rows << self.tract_shift }, Vec::new);
        self.world_size_x = cell_count_x.wrapping_shl(4).to_f32_lossy();
        self.world_size_z = cell_count_z_value.wrapping_shl(4).to_f32_lossy();
        true
    }

    /// Computes the controller's bounding box (its min and max corners) in tracts: floor of world position / 128, with the far edges clamped to the last tract (unsigned byte compare).
    pub fn get_grid_bounds_controller(
        &self,
        controller: &dyn AutomataControllerInterface,
        out_rect: &mut GridRect<u8>,
    ) {
        let mut l60 = [0f32; 3];
        let mut l72 = [0f32; 3];
        controller.get_bounding_box(&mut l60, &mut l72);
        out_rect.x1 = fast_floor(l60[0] * 0.0078125f32).trunc::<u8>();
        out_rect.y1 = fast_floor(l60[2] * 0.0078125f32).trunc::<u8>();
        let max_tx = fast_floor(l72[0] * 0.0078125f32).trunc::<u8>();
        out_rect.x2 = max_tx;
        let max_tz = fast_floor(0.0078125f32 * l72[2]).trunc::<u8>();
        out_rect.y2 = max_tz;
        let mut clamped_x = self.tract_count_x.wrapping_sub(1);
        if clamped_x >= max_tx {
            clamped_x = max_tx;
        }
        out_rect.x2 = clamped_x;
        let mut clamped_z = self.tract_count_z.wrapping_sub(1);
        if clamped_z >= max_tz {
            clamped_z = max_tz;
        }
        out_rect.y2 = clamped_z;
    }

    /// Computes the controller's tract rect and stores it in its own `TractRect` field, then appends the controller to every tract list in the rect that does not already hold it. The bounds are re-read from the rect on every pass; the byte counters wrap on overflow.
    pub fn add_controller(&mut self, controller: &Rc<dyn AutomataControllerInterface>) {
        let rect_cell = controller.tract_rect();
        let mut r = rect_cell.get();
        self.get_grid_bounds_controller(&**controller, &mut r);
        rect_cell.set(r);
        let mut tz = rect_cell.get().y1;
        if tz > rect_cell.get().y2 {
            return;
        }
        loop {
            if tz > rect_cell.get().y2 {
                return;
            }
            let mut tx = rect_cell.get().x1;
            if tx <= rect_cell.get().x2 {
                let mut idx = u32::from(tx).wrapping_add(u32::from(tz).wrapping_shl(u32::from(self.tract_shift)));
                loop {
                    let list = &mut self.tracts[idx as usize];
                    if !list.iter().any(|c| same(c, controller)) {
                        list.push(controller.clone());
                    }
                    tx = tx.wrapping_add(1);
                    idx = idx.wrapping_add(1);
                    if tx > rect_cell.get().x2 {
                        break;
                    }
                }
            }
            tz = tz.wrapping_add(1);
        }
    }

    /// Erases every node of the controller from every tract list, then zeroes its `TractRect` with a 4-byte store.
    pub fn remove_controller(&mut self, controller: &Rc<dyn AutomataControllerInterface>) {
        for list in &mut self.tracts {
            list.retain(|c| !same(c, controller));
        }
        controller.tract_rect().set(GridRect::default());
    }

    /// Computes the new rect; if it is unchanged, returns. Otherwise appends the controller (without searching) to the tracts of the new rect outside the old one, erases its first node from the tracts of the old rect outside the new one, and stores the new rect in `TractRect`.
    pub fn move_controller(&mut self, controller: &Rc<dyn AutomataControllerInterface>) {
        let old_rect = controller.tract_rect();
        let mut l68 = GridRect::<u8>::default();
        self.get_grid_bounds_controller(&**controller, &mut l68);
        if l68 == old_rect.get() {
            return;
        }
        let new_x1 = l68.x1;
        let new_y1 = l68.y1;
        let new_y2 = l68.y2;
        let new_x2 = l68.x2;
        let f1a = u32::from(self.tract_shift);
        if new_y1 <= new_y2 {
            let mut tz_new = new_y1;
            loop {
                if new_x1 <= new_x2 {
                    let row_base = u32::from(tz_new).wrapping_shl(f1a);
                    let mut tx_cur = u32::from(new_x1);
                    loop {
                        let tx_byte = tx_cur.trunc::<u8>();
                        let o = old_rect.get();
                        if o.x1 > tx_byte || o.y1 > tz_new || o.x2 < tx_byte || o.y2 < tz_new {
                            let slot = row_base.wrapping_add(tx_cur);
                            self.tracts[slot as usize].push(controller.clone());
                        }
                        tx_cur = tx_cur.wrapping_add(1);
                        if tx_cur.trunc::<u8>() > new_x2 {
                            break;
                        }
                    }
                }
                tz_new = tz_new.wrapping_add(1);
                if tz_new > new_y2 {
                    break;
                }
            }
        }
        let old_x2 = l68.x2;
        let mut tz_cur = old_rect.get().y1;
        while tz_cur <= old_rect.get().y2 {
            let mut tx_old = old_rect.get().x1;
            if tx_old <= old_rect.get().x2 {
                let mut old_idx = u32::from(tx_old).wrapping_add(u32::from(tz_cur).wrapping_shl(f1a));
                while tx_old <= old_rect.get().x2 {
                    if new_x1 > tx_old || new_y1 > tz_cur || new_y2 < tz_cur || old_x2 < tx_old {
                        let list = &mut self.tracts[old_idx as usize];
                        if let Some(i) = list.iter().position(|c| same(c, controller)) {
                            list.remove(i);
                        }
                    }
                    tx_old = tx_old.wrapping_add(1);
                    old_idx = old_idx.wrapping_add(1);
                }
            }
            tz_cur = tz_cur.wrapping_add(1);
        }
        old_rect.set(l68);
    }

    /// The square of half side `x1` around `center`, clipped to the city, in tracts. A negative near edge becomes 0
    /// before the scale. (The original clips z to the city's x size too; every city it opens is square, so the two
    /// agree there, and a city deeper than wide needs its own z size.)
    pub fn get_grid_bounds(&self, center: &Vector3, x1: f32, out_rect: &mut GridRect<u8>) {
        let city = ctx().city();
        let size_x = city.size_x();
        let size_z = city.size_z();
        self.get_grid_bounds_sized(size_x, size_z, center, x1, out_rect);
    }

    /// Body of `get_grid_bounds` with the city's sizes.
    pub fn get_grid_bounds_sized(
        &self,
        size_x: f32,
        size_z: f32,
        center: &Vector3,
        x1: f32,
        out_rect: &mut GridRect<u8>,
    ) {
        let cx = center.x;
        let cz = center.z;
        let lo_x = cx - x1;
        let clo_x = if size_x < lo_x { size_x } else { lo_x };
        let lo_z = cz - x1;
        let clo_z = if size_z < lo_z { size_z } else { lo_z };
        let hi_x = cx + x1;
        let chi_x = if size_x < hi_x { size_x } else { hi_x };
        let hi_z = cz + x1;
        let chi_z = if size_z < hi_z { size_z } else { hi_z };
        let f_x1 = if lo_x < 0.0 { 0.0 } else { clo_x * 0.0078125f32 };
        out_rect.x1 = fast_floor(f_x1).trunc::<u8>();
        let f_y1 = if lo_z < 0.0 { 0.0 } else { clo_z * 0.0078125f32 };
        out_rect.y1 = fast_floor(f_y1).trunc::<u8>();
        let f_x2 = if hi_x < 0.0 { 0.0 } else { chi_x * 0.0078125f32 };
        let x2_tract = fast_floor(f_x2).trunc::<u8>();
        out_rect.x2 = x2_tract;
        let f_y2 = if hi_z < 0.0 { 0.0 } else { chi_z * 0.0078125f32 };
        let y2_tract = fast_floor(f_y2).trunc::<u8>();
        out_rect.y2 = y2_tract;
        let mut x2_clamped = self.tract_count_x.wrapping_sub(1);
        if x2_clamped >= x2_tract {
            x2_clamped = x2_tract;
        }
        out_rect.x2 = x2_clamped;
        let mut y2_clamped = self.tract_count_z.wrapping_sub(1);
        if y2_clamped >= y2_tract {
            y2_clamped = y2_tract;
        }
        out_rect.y2 = y2_clamped;
    }

    /// Index of the tract list at a world position (negatives clamp to 0, the far side to the last tract, unsigned compares). `get_tract` gives the list itself.
    pub fn get_tract_by_world_pos(&self, x1: f32, x2: f32) -> usize {
        let cx = if 0.0f32 > x1 { 0.0 } else { x1 };
        let cz = if 0.0f32 > x2 { 0.0 } else { x2 };
        let ix = fast_floor(cx * 0.0078125f32).cast_unsigned();
        let iz = fast_floor(cz * 0.0078125f32).cast_unsigned();
        let max_x = u32::from(self.tract_count_x).wrapping_sub(1);
        let ux = if max_x >= ix { ix } else { max_x };
        let max_z = u32::from(self.tract_count_z).wrapping_sub(1);
        let uz = (if max_z >= iz { iz } else { max_z }).wrapping_shl(u32::from(self.tract_shift)).wrapping_add(ux);
        uz as usize
    }

    /// The tract list at a world position.
    pub fn get_tract(&self, x1: f32, x2: f32) -> &Vec<Rc<dyn AutomataControllerInterface>> {
        &self.tracts[self.get_tract_by_world_pos(x1, x2)]
    }

    /// The index of the tract list the spawn exclusion check reads for tract `(x, z)`, both clamped to the grid.
    ///
    /// On the original's cities (square, at most 32 tracts a side) the check reads the tract mirrored across the
    /// diagonal, `(x << shift) + z`, and keeps doing so. On a giant city that index can fall outside the grid (a
    /// 768 x 512 city has 96 columns but 64 rows), so there it reads the tract itself.
    pub fn exclusion_tract_index(&self, x: u8, z: u8) -> usize {
        let tx = self.tract_count_x.wrapping_sub(1).min(x);
        let tz = self.tract_count_z.wrapping_sub(1).min(z);
        let original = self.tract_count_x == self.tract_count_z && self.tract_count_x <= 32;
        let (major, minor) = if original { (tx, tz) } else { (tz, tx) };
        let idx = (u32::from(major).wrapping_shl(u32::from(self.tract_shift))).wrapping_add(u32::from(minor));
        (idx.cast_signed() as isize).cast_unsigned()
    }
}

/// tControllerQInfo (sizeof 0x38 by the accesses).
#[derive(Default)]
pub struct ControllerQInfo {
    /// A list of `AutomatonInterface`, in order (front is the leader).
    pub queue: Vec<Rc<dyn AutomatonInterface>>,
    pub queue_count: i32,
    /// The queue's location (x, 0, z).
    pub point: [f32; 3],
    /// The queue's direction.
    pub dir: [f32; 3],
    /// Queue point found.
    pub point_found: u8,
}

impl ControllerQInfo {
    /// Releases each queued automaton in order, then clears the list and the field after it.
    pub fn clear(&mut self) {
        // the Releases are the drops of the queued `Rc`s (Automaton's count: the `Rc`)
        self.queue.clear();
        self.queue_count = 0;
    }

    /// Runs once only. Finds the queue point beside the occupant. With a lot, it uses the lot's rect (cell * 16) and the side from the lot facing (1 -> 2, 2 -> 3, 3 -> 0, else 1: `770 >> (8 * (facing - 1))`). Without a lot, it uses the bounding box and a random side from a local random generator seeded from the clock. It tries up to 4 sides, clockwise: the middle of the side one unit outside is kept when the traffic network has a tile at its cell (checked with `SafeGetTileInfoAtCell`).
    pub fn init_queue_point(&mut self, occupant: &Rc<dyn OccupantInterface>) {
        if self.point_found != 0 {
            return;
        }
        let mut l120 = Random::new(u32::MAX);
        let city = ctx().city();
        let lots = city.get_lot_manager().expect("cISC4LotManager");
        let lot_opt = lots.get_occupant_lot(Some(occupant));
        let mut l68 = [0f32; 3];
        let mut l80 = [0f32; 3];
        let mut side: u8;
        match lot_opt {
            None => {
                occupant.get_bounding_box(&mut l68, &mut l80);
                side = l120.random_uint32_uniform(4).trunc::<u8>();
            }
            Some(lot) => {
                let mut l136 = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut l136);
                l68[0] = l136.x1.wrapping_shl(4).to_f32_lossy();
                l68[2] = l136.y1.wrapping_shl(4).to_f32_lossy();
                l80[0] = l136.x2.wrapping_shl(4).wrapping_add(16).to_f32_lossy();
                l80[2] = l136.y2.wrapping_shl(4).wrapping_add(16).to_f32_lossy();
                let facing_idx = (lot.get_facing().cast_unsigned()).wrapping_sub(1);
                side = if facing_idx >= 3 { 1 } else { (770u32 >> (facing_idx << 3)).trunc::<u8>() };
            }
        }
        let (mut side_z, mut end_z, mut side_x, mut end_x) = (0f32, 0f32, 0f32, 0f32);
        let mut attempt = -1;
        while attempt < 3 && self.point_found == 0 {
            match side {
                0 => {
                    side_x = l68[0] + -1.0;
                    end_z = l80[2];
                    side_z = l68[2];
                    end_x = side_x;
                    self.dir = [0.0, 0.0, -1.0];
                }
                1 => {
                    end_x = l68[0];
                    side_z = l68[2] + -1.0;
                    side_x = l80[0];
                    end_z = side_z;
                    self.dir = [1.0, 0.0, 0.0];
                }
                2 => {
                    side_x = l80[0] + 1.0;
                    end_z = l68[2];
                    side_z = l80[2];
                    end_x = side_x;
                    self.dir = [0.0, 0.0, 1.0];
                }
                3 => {
                    end_x = l80[0];
                    side_z = l80[2] + 1.0;
                    side_x = l68[0];
                    end_z = side_z;
                    self.dir = [-1.0, 0.0, 0.0];
                }
                _ => {}
            }
            let cand_x = side_x - end_x;
            let cand_z = side_z - end_z;
            let mid_x = cand_x * 0.5f32;
            let mid_z = cand_z * 0.5f32;
            let cell_x = mid_x + end_x;
            let cell_z = mid_z + end_z;
            self.point = [cell_x, 0.0, cell_z];
            let side_fwd = fast_floor(cell_x * 0.0625f32);
            let tile_x = fast_floor(cell_z * 0.0625f32);
            let tile_z = city.get_traffic_network().expect("cISC4TrafficNetworkMap");
            if tile_z.safe_get_tile_info_at_cell(side_fwd, tile_x).is_some() {
                self.point_found = 1;
                return;
            }
            side = side.wrapping_add(1) & 3;
            attempt += 1;
        }
    }

    /// If the automaton is already queued, returns. Otherwise pushes it to the back, takes a reference, and sets its leader to the previous back (null if the queue was empty).
    pub fn add_to_queue(&mut self, automaton: &Rc<dyn AutomatonInterface>) {
        if self.queue.iter().any(|a| same(a, automaton)) {
            return;
        }
        let prev_back = self.queue.last().cloned();
        self.queue.push(automaton.clone());
        automaton.set_leader(prev_back.as_ref());
    }

    /// If the automaton is not queued, returns. Otherwise, the follower (if any) gets its leader set to the node before the removed one (null when the front is removed); then the node is erased and the automaton's reference released.
    pub fn remove_from_queue(&mut self, automaton: &Rc<dyn AutomatonInterface>) {
        let Some(i) = self.queue.iter().position(|a| same(a, automaton)) else {
            return;
        };
        if i + 1 < self.queue.len() {
            let next = self.queue[i + 1].clone();
            let new_leader = if same(&self.queue[0], automaton) { None } else { Some(self.queue[i - 1].clone()) };
            next.set_leader(new_leader.as_ref());
        }
        self.queue.remove(i);
    }
}

/// Controller type identifier of the attractor, and its class ID. `SetAutomataGroups` compares the template's type against this.
pub const CONTROLLER_TYPE_ATTRACTOR: u32 = 0x6a1628ba;
/// Class ID reported for the base controller.
pub const CLSID_AUTOMATA_CONTROLLER: u32 = 0x4a18672b;
/// The interface ID used to query for automata: 0xa9b40f05 (-1447817467), matching the dispatch manager's automaton interface. The `av_iface` value 0x4a416254 is a different ID.
pub const IID_AUTOMATON_A9B40F05: u32 = 0xa9b40f05;
/// Message type and parameter identifying the automata controllers cheat message sent to controllers: `msg_type == 0x230e27ac && p1 == 0xaba2b5bb`.
pub const MSG_CHEAT_AUTOMATA_CONTROLLERS: (u32, u64) = (0x230e27ac, 0xaba2b5bb);

/// The av_iface response curve does not provide an output lookup yet, so the output for an input is computed here from the stored points, as the demand simulator does.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// Reads the point count, resizes the point vector to it (new points are (0, 0)), reads x then y as f32 for each point, then sets the curve data. The count starts at 0, so a failed read gives an empty curve.
pub fn read_response_curve(s: &dyn IStream, c: &mut ResponseCurve) {
    let mut n = 0u32;
    s.get_uint32(&mut n);
    if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || s.get_error() {
        c.set_response_curve_data(&[]);
        return;
    }
    let mut pts: Vec<GridPoint<f32>> = Vec::with_capacity((n as usize).min(4096));
    for _ in 0..n {
        let mut p = GridPoint::<f32>::default();
        s.get_float32(&mut p.x);
        s.get_float32(&mut p.y);
        if s.get_error() {
            c.set_response_curve_data(&[]);
            return;
        }
        pts.push(p);
    }
    c.set_response_curve_data(&pts);
}

/// Gets the curve data into an empty vector, writes its length as u32, then writes x and y as f32 for each point.
pub fn write_response_curve(s: &dyn OStream, c: &ResponseCurve) {
    let mut pts: Vec<GridPoint<f32>> = Vec::new();
    c.get_response_curve_data(&mut pts);
    let n = pts.len().trunc::<u32>();
    s.set_uint32(n);
    for p in pts.iter().take(n as usize) {
        s.set_float32(p.x);
        s.set_float32(p.y);
    }
}

/// tControllerTemplate: the record (`av_iface::tControllerTemplate`); the derived template's own
/// fields are in its `ext` ([`AttractorTemplateExt`], [`GeneratorTemplateExt`]).
pub type ControllerTemplate = av_iface::tControllerTemplate;
pub use av_iface::{AttractorTemplateExt, ControllerTemplateExt, GeneratorTemplateExt};

/// The derived templates of av_automata on the av_iface record: their constructors and the `ext`
/// part each controller reads.
pub trait ControllerTemplateParts {
    fn new_attractor() -> Self;
    fn new_generator() -> Self;
    fn generator(&self) -> &GeneratorTemplateExt;
    fn attractor(&self) -> &AttractorTemplateExt;
}

impl ControllerTemplateParts for ControllerTemplate {
    /// Builds a fresh attractor template with every field zeroed or empty: the base part, then the vector, the list and the curve.
    fn new_attractor() -> Self {
        Self { ext: Some(ControllerTemplateExt::Attractor(AttractorTemplateExt::default())), ..Default::default() }
    }

    /// Builds a fresh generator template: the base part, with the vector and the list empty.
    fn new_generator() -> Self {
        Self { ext: Some(ControllerTemplateExt::Generator(GeneratorTemplateExt::default())), ..Default::default() }
    }

    /// The generator part (the generator reads its data from whatever template it holds).
    fn generator(&self) -> &GeneratorTemplateExt {
        match &self.ext {
            Some(ControllerTemplateExt::Generator(g)) => g,
            _ => panic!("cSC4AutomataGenerator::tTemplate"),
        }
    }

    /// The attractor part (the original reads data from whatever template the attractor holds).
    fn attractor(&self) -> &AttractorTemplateExt {
        match &self.ext {
            Some(ControllerTemplateExt::Attractor(a)) => a,
            _ => panic!("cSC4AutomataAttractor::tTemplate"),
        }
    }
}

/// The template behind an `Rc<tControllerTemplate>` (the record itself).
pub fn template_of(t: &Rc<tControllerTemplate>) -> &ControllerTemplate {
    t
}

/// Base controller struct, shared by the attractor and generator. It is abstract: the controller type and group-setting methods are pure, so the derived struct embeds this and implements the controller trait. Methods that call virtuals on this take that object as `this`. The constructor belongs to the derived struct. Teardown releases one further member, frees the automata list (without releasing its entries directly), frees the name and releases the occupant; in Rust, the field drops do this, and dropping the automata also releases them.
#[derive(Default)]
pub struct AutomataController {
    pub(crate) st: RefCell<ControllerState>,
    /// The occupant, held by a reference.
    pub occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// A const `tControllerTemplate` pointer, no reference (the script system owns the templates).
    pub template: RefCell<Option<Rc<tControllerTemplate>>>,
    /// Tract rectangle the controller currently occupies in the grid.
    pub tract_rect: Cell<GridRect<u8>>,
    /// Name read from a save; returned as the template name when there is no template.
    pub name: RefCell<EngineString>,
    /// Automata held by the controller, holding references. Reading appends each entry read, including null entries.
    pub automata: RefCell<Vec<Option<Rc<dyn AutomatonInterface>>>>,
    /// A script system with a reference (set in Init).
    pub script_system: RefCell<Option<Rc<dyn AutomataScriptSystemInterface>>>,
    /// Port only: the derived object as `AutomataControllerInterface*` (what the original passes as
    /// `this`, e.g. to `MoveController` in Activate); set by the derived constructors (`set_me`).
    pub me_ctl: RefCell<Option<Weak<dyn AutomataControllerInterface>>>,
}

/// Plain-data state of [`AutomataController`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Default)]
pub(crate) struct ControllerState {
    /// Set once the controller is initialized; cleared on shutdown.
    pub initialized: bool,
    /// Position of the controller in world space.
    pub position: [f32; 3],
    /// Reference count, incremented by add-ref and decremented by release.
    pub ref_count: u32,
    /// The SFX id currently playing, set when a sound effect is played.
    pub sfx_id: u32,
    /// Controller flag bits, read and set individually.
    pub flags: u32,
    /// Count of automata; used to decide whether the controller is full, and written and read with the save data.
    pub count: u32,
    /// Age of the controller, advanced by the animation tick and used to decide expiry.
    pub age: f32,
    /// Lifetime (<= 0: none).
    pub lifetime: f32,
    /// Animation timer.
    pub anim_time: f32,
}

impl AutomataController {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&ControllerState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `initialized` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_initialized(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }
    /// Stores `position` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_position(&self, v: [f32; 3]) {
        self.st.borrow_mut().position = v;
    }
    /// Stores `ref_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_ref_count(&self, v: u32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Stores `sfx_id` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_sfx_id(&self, v: u32) {
        self.st.borrow_mut().sfx_id = v;
    }
    /// Stores `flags` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_flags(&self, v: u32) {
        self.st.borrow_mut().flags = v;
    }
    /// Stores `count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_count(&self, v: u32) {
        self.st.borrow_mut().count = v;
    }
    /// Stores `age` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_age(&self, v: f32) {
        self.st.borrow_mut().age = v;
    }
    /// Stores `lifetime` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lifetime(&self, v: f32) {
        self.st.borrow_mut().lifetime = v;
    }
    /// Stores `anim_time` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_anim_time(&self, v: f32) {
        self.st.borrow_mut().anim_time = v;
    }
}

/// Posts a sound event through the sound system's `PostEvent` slot. The arguments are unsigned 32-bit, so pointer and float values passed in are truncated to 32 bits.
fn sound_system_slot_0x50(ss: &dyn sl::SndSysInterface, msg: u32, a: u64, b: u64, c: u64, d: u64) {
    ss.post_event_data(msg, a.trunc::<u32>(), b.trunc::<u32>(), c.trunc::<u32>(), d.trunc::<u32>());
}

/// Returns the 3D view window as the controller view interface. This differs in structure: the window interface only reports whether it supports the view, so the view itself comes from the 3D view handle, which is the same object (set during 3D view init).
fn view3d_win() -> Option<Rc<dyn View3DWinInterface>> {
    let win = ctx().try_view3d_win()?;
    if !win.query_interface(0xfa47_b3f9) {
        return None;
    }
    ctx().try_view3d()
}

/// The occupant's lot (`SL::spCity` `GetLotManager`, then `GetOccupantLot`), injectable for the tests.
pub type LotOf<'a> = &'a dyn Fn(&Rc<dyn OccupantInterface>) -> Option<Rc<dyn LotInterface>>;

/// Queries the city for its size in X and Z, then for terrain and altitude at the min and max corners.
pub trait BoundingBoxCity {
    fn size_x(&self) -> f32;
    fn size_z(&self) -> f32;
    fn altitudes(&self, mn: [f32; 2], mx: [f32; 2]) -> (f32, f32);
}

impl BoundingBoxCity for Rc<dyn CityInterface> {
    fn size_x(&self) -> f32 {
        CityInterface::size_x(&**self)
    }
    fn size_z(&self) -> f32 {
        CityInterface::size_z(&**self)
    }
    fn altitudes(&self, mn: [f32; 2], mx: [f32; 2]) -> (f32, f32) {
        let ter = self.get_terrain().expect("cISTETerrain");
        let a = ter.get_altitude(mn[0], mn[1]);
        (a, ter.get_altitude(mx[0], mx[1]))
    }
}

impl AutomataController {
    /// Activates or deactivates the controller. It is called directly rather than through the interface vtable, by shutdown and by the effect-trigger check.
    pub fn activate(&self, this: &dyn AutomataControllerInterface, on: bool) {
        self.activate_impl(this, on);
    }

    /// Intentionally empty: the time-of-day check does nothing.
    pub fn check_time_of_day(&self, _a: &tControllerTime, _b: &tControllerTime) {}

    /// Increments the reference count and returns it. The attractor's `add_ref` has the same body.
    pub fn add_ref(&self) -> u32 {
        let n = self.rd(|s| s.ref_count).wrapping_add(1);
        self.put_ref_count(n);
        n
    }

    /// Decrements the reference count and returns it. When the count is below 2, it runs final release and returns 0 instead. The Rc owns the memory.
    pub fn release(&self, this: &dyn AutomataControllerInterface) -> u32 {
        let n = self.rd(|s| s.ref_count);
        if n < 2 {
            this.final_release();
            return 0;
        }
        self.put_ref_count(n - 1);
        n - 1
    }

    /// Returns the occupant without adding a reference.
    pub fn get_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.occupant.borrow().clone()
    }

    /// Returns the template.
    pub fn get_template(&self) -> Option<Rc<tControllerTemplate>> {
        self.template.borrow().clone()
    }

    /// Sets the lifetime.
    pub fn set_lifetime(&self, x: f32) {
        self.put_lifetime(x);
    }

    /// Returns the tract rectangle cell.
    pub fn tract_rect(&self) -> &Cell<GridRect<u8>> {
        &self.tract_rect
    }

    /// Always ready to expire.
    pub fn ready_to_expire(&self) -> bool {
        true
    }

    /// Returns the fixed CLSID `0x4a18672b`.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AUTOMATA_CONTROLLER
    }

    /// Returns the template's name, or the controller's own name string when there is no template.
    pub fn get_template_name(&self) -> EngineString {
        match self.template.borrow().as_ref() {
            Some(t) => EngineString::from_str(template_of(t).name.as_str()),
            None => EngineString::from_str(self.name.borrow().as_str()),
        }
    }

    /// Returns the template's radius, or 0 without a template.
    pub fn get_radius(&self) -> f32 {
        match self.template.borrow().as_ref() {
            Some(t) => template_of(t).radius,
            None => 0.0,
        }
    }

    /// Active when flags 1, 2 and 4 are set and flag 1024 is clear. The checks stop at the first failure.
    pub fn is_active(&self, this: &dyn AutomataControllerInterface) -> bool {
        use AutomataControllerControllerFlag as F;
        if !this.check_flag(F::FLAG_1) || !this.check_flag(F::FLAG_2) || !this.check_flag(F::FLAG_4) {
            return false;
        }
        !this.check_flag(F::FLAG_1024)
    }

    /// Returns whether any of the given flag bits are set.
    pub fn check_flag(&self, f: AutomataControllerControllerFlag) -> bool {
        self.rd(|s| s.flags) & f.0 != 0
    }

    /// Sets or clears the given flag bits.
    pub fn set_flag(&self, f: AutomataControllerControllerFlag, on: bool) {
        let v = self.rd(|s| s.flags);
        self.put_flags(if on { v | f.0 } else { !f.0 & v });
    }

    /// Stores the position.
    pub fn set_position(&self, p: &[f32; 3]) {
        self.put_position(*p);
    }

    /// Full when the template has a capacity and the count is at or above it.
    pub fn is_full(&self) -> bool {
        match self.template.borrow().as_ref() {
            Some(t) if template_of(t).capacity != 0 => self.rd(|s| s.count) >= template_of(t).capacity,
            _ => false,
        }
    }

    /// Expired when the lifetime is above 0 and the age has reached it.
    pub fn is_expired(&self) -> bool {
        let lt = self.rd(|s| s.lifetime);
        if lt > 0.0 {
            return self.rd(|s| s.age) >= lt;
        }
        false
    }

    /// Tickable when flag 1 is set.
    pub fn is_tickable(&self, this: &dyn AutomataControllerInterface) -> bool {
        this.check_flag(AutomataControllerControllerFlag::FLAG_1)
    }

    /// Final release: shuts the controller down, then deletes it when it is non-null. The Rc owns the memory, so nothing more is needed.
    pub fn final_release(&self, this: &dyn AutomataControllerInterface) {
        this.shutdown();
    }

    /// Gets the position. With an occupant and flag 32 clear, this is the occupant's position; otherwise it is the stored position.
    pub fn get_position(&self, this: &dyn AutomataControllerInterface, out: &mut [f32; 3]) {
        let occ = self.occupant.borrow().clone();
        if let Some(occ) = occ
            && !this.check_flag(AutomataControllerControllerFlag::FLAG_32)
        {
            occ.get_position(out);
            return;
        }
        *out = self.rd(|s| s.position);
    }

    /// Replaces the occupant. Setting the same occupant again does nothing. Otherwise the new one gains a reference and the old one is released.
    pub fn set_occupant(&self, a: Option<&Rc<dyn OccupantInterface>>) {
        let same = match (self.occupant.borrow().as_ref(), a) {
            (Some(o), Some(n)) => same(o, n),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.occupant.replace(a.cloned());
        drop(old);
    }

    /// Stores the template. Setting a template also clears the name string and copies its lifetime (as an integer) and flags.
    pub fn set_template(&self, t: Option<&Rc<tControllerTemplate>>) {
        *self.template.borrow_mut() = t.cloned();
        let Some(t) = t else { return };
        *self.name.borrow_mut() = EngineString::from_str("");
        let t = template_of(t);
        self.put_lifetime(f32::from_bits(t.lifetime.to_bits()));
        self.put_flags(t.flags);
    }

    /// Only runs when flag 1 is set. `dt` is `ms * 0.001`.
    /// With flag 1024 set, the animation timer grows by `dt`. With a template, reaching its limit clears flag 1024.
    /// If flag 1024 is still set, stop. Otherwise, with a lifetime above 0, the age grows by `dt`, and once it passes the lifetime, `activate(false)` is called through the vtable.
    pub fn do_animation_tick(&self, this: &dyn AutomataControllerInterface, ms: f32, _a1: u32, _a2: &tControllerTime) {
        use AutomataControllerControllerFlag as F;
        if !this.check_flag(F::FLAG_1) {
            return;
        }
        let dt = ms * 0.001f32;
        if this.check_flag(F::FLAG_1024) {
            let v = self.rd(|s| s.anim_time) + dt;
            self.put_anim_time(v);
            let len = self.template.borrow().as_ref().map(|t| template_of(t).anim_length);
            if let Some(len) = len
                && v >= len
            {
                this.set_flag(F::FLAG_1024, false);
            }
        }
        if this.check_flag(F::FLAG_1024) {
            return;
        }
        let lt = self.rd(|s| s.lifetime);
        if lt > 0.0 {
            let age = dt + self.rd(|s| s.age);
            self.put_age(age);
            if age > lt {
                this.activate(false);
            }
        }
    }

    /// With a template and an available 3D view window, runs the effect-trigger check.
    pub fn check_effect_triggers(&self, this: &dyn AutomataControllerInterface) {
        if self.template.borrow().is_none() {
            return;
        }
        let Some(view) = view3d_win() else { return };
        self.check_effect_triggers_with(this, &|id| view.get_global_effect_trigger_state(id), &|on| {
            self.activate(this, on);
        });
    }

    /// Body of the effect-trigger check. `on` is true when every trigger in the template's main list is on; the scan stops at the first off trigger. An empty list gives on without counting as decided.
    /// With no secondary list, `activate(on)` is called only when decided. Otherwise, when `on`, each trigger in the secondary list (in order, while they are off) sets `on = !state`, and `activate(on)` is always called.
    /// `state` is the view's global effect-trigger state. `activate` is the direct activate call.
    pub fn check_effect_triggers_with(
        &self,
        _this: &dyn AutomataControllerInterface,
        state: &dyn Fn(u32) -> bool,
        activate: &dyn Fn(bool),
    ) {
        let Some(t) = self.template.borrow().clone() else { return };
        let tp = template_of(&t);
        let (mut on, decided);
        if tp.triggers_on.is_empty() {
            on = true;
            decided = false;
        } else {
            on = true;
            for &id in &tp.triggers_on {
                on = state(id);
                if !on {
                    break;
                }
            }
            decided = true;
        }
        if tp.triggers_off.is_empty() {
            if decided {
                activate(on);
            }
        } else {
            if on {
                for &id in &tp.triggers_off {
                    on = !state(id);
                    if !on {
                        break;
                    }
                }
            }
            activate(on);
        }
    }

    /// Marks the source data as changed. With a template, sets its flags plus flag 2, resets the lifetime from the template, and resets the animation timer to 0.
    pub fn notify_source_data_changed(&self, this: &dyn AutomataControllerInterface) {
        let Some(t) = self.template.borrow().clone() else { return };
        let tp = template_of(&t);
        this.set_flag(AutomataControllerControllerFlag(tp.flags), true);
        this.set_flag(AutomataControllerControllerFlag::FLAG_2, true);
        self.put_lifetime(f32::from_bits(tp.lifetime.to_bits()));
        self.put_anim_time(0.0);
    }

    /// Plays or stops the SFX. Needs the sound system.
    /// Stopping: if an SFX is playing, sends a stop message.
    /// Starting: a template with SFX ids picks one at random and stores it as the playing SFX. It then sends a play message with the id and controller, and a position message with the controller's position.
    pub fn play_sfx(&self, this: &dyn AutomataControllerInterface, on: bool) {
        let Some(ss) = ctx().try_ss() else { return };
        let me = std::ptr::from_ref::<dyn AutomataControllerInterface>(this).cast::<()>() as u64;
        if !on {
            if self.rd(|s| s.sfx_id) == 0 {
                return;
            }
            sound_system_slot_0x50(&*ss, 0x6a451908, me, 0, 0, 0);
            return;
        }
        let Some(t) = self.template.borrow().clone() else { return };
        let tp = template_of(&t);
        if tp.sfx.is_empty() {
            return;
        }
        let mut rng = Random::new(u32::MAX);
        let i = rng.random_uint32_uniform(tp.sfx.len().trunc::<u32>());
        self.put_sfx_id(tp.sfx[i as usize]);
        let mut pos = [0.0f32; 3];
        self.get_position(this, &mut pos);
        sound_system_slot_0x50(&*ss, 0xea451903, u64::from(self.rd(|s| s.sfx_id)), me, 0, 0);
        sound_system_slot_0x50(
            &*ss,
            0xca45190f,
            me,
            u64::from(pos[0].to_bits()),
            u64::from(pos[1].to_bits()),
            u64::from(pos[2].to_bits()),
        );
    }

    /// Shuts down. Returns true without doing anything if not initialized.
    /// Otherwise deactivates, clears the initialized state, and for each automaton in order removes it (when flag 256 is set) and releases it. It then empties the list and count, releases the occupant and script system, and drops the template.
    pub fn shutdown(&self, this: &dyn AutomataControllerInterface) -> bool {
        self.activate(this, false);
        if !self.rd(|s| s.initialized) {
            return true;
        }
        self.put_initialized(false);
        let list = std::mem::take(&mut *self.automata.borrow_mut());
        for a in list {
            let a = a.expect("cISC4Automaton* (null crashes the original)");
            if this.check_flag(AutomataControllerControllerFlag::FLAG_256) {
                a.remove(false);
            }
            drop(a);
        }
        self.put_count(0);
        let occ = self.occupant.borrow_mut().take();
        drop(occ);
        let ss = self.script_system.borrow_mut().take();
        drop(ss);
        *self.template.borrow_mut() = None;
        true
    }

    /// The lot of the occupant: `SL::spCity` `GetLotManager` then `GetOccupantLot`.
    fn occupant_lot(occ: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn LotInterface>> {
        let lm = ctx().city().get_lot_manager()?;
        lm.get_occupant_lot(Some(occ))
    }

    /// Gets the lot facing point. A random generator is created but unused.
    /// With no occupant, this is the position. With the occupant's lot, it is the middle of the lot edge the occupant faces (in cells; a facing above 3 gives a zero rect), with y = 0. Without a lot, it is the occupant's position.
    pub fn get_lot_facing_point(&self, out: &mut [f32; 3]) {
        self.get_lot_facing_point_with(out, &Self::occupant_lot);
    }

    /// Body of the lot facing point, with the lot lookup injected.
    pub fn get_lot_facing_point_with(&self, out: &mut [f32; 3], lot_of: LotOf) {
        let _rng = Random::new(u32::MAX);
        let Some(occ) = self.occupant.borrow().clone() else {
            *out = self.rd(|s| s.position);
            return;
        };
        let Some(lot) = lot_of(&occ) else {
            occ.get_position(out);
            return;
        };
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let facing = lot.get_facing().cast_unsigned();
        let (mut x1, mut z1, mut x2, mut z2);
        if facing <= 3 {
            x1 = (r.x1 << 4).to_f32_lossy();
            z1 = (r.y1 << 4).to_f32_lossy();
            x2 = ((r.x2 << 4) + 16).to_f32_lossy();
            z2 = ((r.y2 << 4) + 16).to_f32_lossy();
            match facing {
                0 => {
                    z2 = z1 + -1.0f32;
                    z1 = z2;
                }
                1 => {
                    x2 += 1.0f32;
                    x1 = x2;
                }
                2 => {
                    z2 += 1.0f32;
                    let t1 = x1;
                    z1 = z2;
                    x1 = x2;
                    x2 = t1;
                }
                _ => {
                    x2 = x1 + -1.0f32;
                    let t2 = z1;
                    x1 = x2;
                    z1 = z2;
                    z2 = t2;
                }
            }
        } else {
            x1 = 0.0;
            z1 = 0.0;
            x2 = 0.0;
            z2 = 0.0;
        }
        let half_x = (x2 - x1) * 0.5f32;
        let half_z = (z2 - z1) * 0.5f32;
        *out = [half_x + x1, 0.0, half_z + z1];
    }

    /// Checks whether a line segment hits the occupant's bounding box. The box is tested as four 2D (x, z) edges (bottom, right, top, left), and the first hit returns true.
    pub fn get_bounding_box_intersection(
        &self,
        this: &dyn AutomataControllerInterface,
        p0: &[f32; 2],
        p1: &[f32; 2],
        out: Option<&mut [f32; 2]>,
    ) -> bool {
        self.get_bounding_box_intersection_with(this, p0, p1, out, &Self::occupant_lot)
    }

    /// Body of the bounding box intersection, with the lot lookup injected.
    pub fn get_bounding_box_intersection_with(
        &self,
        this: &dyn AutomataControllerInterface,
        p0: &[f32; 2],
        p1: &[f32; 2],
        mut out: Option<&mut [f32; 2]>,
        lot_of: LotOf,
    ) -> bool {
        use ::av_lib::geometry_utilities::GeometryUtilities as G;
        let (mut mn, mut mx) = ([0.0f32; 3], [0.0f32; 3]);
        self.get_occupant_bounding_box_with(this, &mut mn, &mut mx, lot_of);
        let mut l88 = [mn[0], mn[2]];
        let mut l96 = [mx[0], mn[2]];
        if G::lines_intersect_2d(p0, p1, &l88, &l96, out.as_deref_mut()) {
            return true;
        }
        l88 = [mx[0], mx[2]];
        if G::lines_intersect_2d(p0, p1, &l96, &l88, out.as_deref_mut()) {
            return true;
        }
        l96 = [mn[0], mx[2]];
        if G::lines_intersect_2d(p0, p1, &l88, &l96, out.as_deref_mut()) {
            return true;
        }
        l88 = [mn[0], mn[2]];
        G::lines_intersect_2d(p0, p1, &l96, &l88, out)
    }

    /// Gets the occupant's bounding box. With flags 32 and 64 clear and an occupant, it uses the occupant's bounding box. If the occupant has a lot, x and z come from the lot rect (cells times 16, with the far edges plus 16).
    /// Otherwise both corners are the position.
    pub fn get_occupant_bounding_box(
        &self,
        this: &dyn AutomataControllerInterface,
        mn: &mut [f32; 3],
        mx: &mut [f32; 3],
    ) {
        self.get_occupant_bounding_box_with(this, mn, mx, &Self::occupant_lot);
    }

    /// Body of the occupant bounding box, with the lot lookup injected.
    pub fn get_occupant_bounding_box_with(
        &self,
        this: &dyn AutomataControllerInterface,
        mn: &mut [f32; 3],
        mx: &mut [f32; 3],
        lot_of: LotOf,
    ) {
        use AutomataControllerControllerFlag as F;
        if !this.check_flag(F::FLAG_32) && !this.check_flag(F::FLAG_64) {
            let occ = self.occupant.borrow().clone();
            if let Some(occ) = occ {
                occ.get_bounding_box(mn, mx);
                let Some(lot) = lot_of(&occ) else { return };
                let mut r = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut r);
                mn[0] = (r.x1 << 4).to_f32_lossy();
                mn[2] = (r.y1 << 4).to_f32_lossy();
                mx[0] = ((r.x2 << 4) + 16).to_f32_lossy();
                mx[2] = ((r.y2 << 4) + 16).to_f32_lossy();
                return;
            }
        }
        self.get_position(this, mn);
        self.get_position(this, mx);
    }

    /// Gets the controller's bounding box: the occupant box grown by the radius in x and z, clamped to the city bounds, with y taken from the terrain altitude at each corner.
    pub fn get_bounding_box(&self, this: &dyn AutomataControllerInterface, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        let city = ctx().city();
        self.get_bounding_box_with(this, mn, mx, &city);
    }

    /// Body of the bounding box, with the city injected.
    pub fn get_bounding_box_with(
        &self,
        this: &dyn AutomataControllerInterface,
        mn: &mut [f32; 3],
        mx: &mut [f32; 3],
        city: &dyn BoundingBoxCity,
    ) {
        this.get_occupant_bounding_box(mn, mx);
        // The radius is the concrete controller's own (a generator answers its template's radius), not the base template's.
        let r = this.get_radius();
        mn[0] -= r;
        mx[0] += r;
        let new_min_y = mn[2] - r;
        mn[2] = new_min_y;
        let new_max_z = r + mx[2];
        mx[2] = new_max_z;
        let sx = city.size_x();
        let sz = city.size_z();
        let clamp = |v: f32, s: f32| {
            if v < 0.0 {
                0.0
            } else if s < v {
                s
            } else {
                v
            }
        };
        mn[0] = clamp(mn[0], sx);
        mn[2] = clamp(mn[2], sz);
        mx[0] = clamp(mx[0], sx);
        mx[2] = clamp(mx[2], sz);
        let (a, b) = city.altitudes([mn[0], mn[2]], [mx[0], mx[2]]);
        mn[1] = a;
        mx[1] = b;
    }

    /// Serializes the controller: version 5, the occupant, the template name (empty without a template), the position, age and lifetime, the SFX id, flags and count, then each automaton. Returns true when the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(5);
        let occ = self.occupant.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, occ.as_ref());
        match self.template.borrow().as_ref() {
            None => s.set_gz_str(&EngineString::from_str("")),
            Some(t) => s.set_gz_str(&template_of(t).name),
        };
        let p = self.rd(|s| s.position);
        ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: p[0], y: p[1], z: p[2] });
        s.set_float32(self.rd(|s| s.age));
        s.set_float32(self.rd(|s| s.lifetime));
        s.set_uint32(self.rd(|s| s.sfx_id));
        s.set_uint32(self.rd(|s| s.flags));
        s.set_uint32(self.rd(|s| s.count));
        let list = self.automata.borrow().clone();
        for a in &list {
            ::av_lib::load_save::write_serializable_rc(s, a.as_ref());
        }
        !s.get_error()
    }

    /// Deserializes the controller. Reads the version (unused), releases and reads the occupant, then reads the template name, position, age, lifetime, SFX id, flags and count.
    /// Then reads `count` automata and appends them to the list as read (null entries too). Returns true when the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let old = self.occupant.borrow_mut().take();
        drop(old);
        let occ: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.occupant.borrow_mut() = occ;
        s.get_gz_str(&mut self.name.borrow_mut());
        let mut v = Vector3::default();
        ::av_lib::load_save_help::read_s3d_vector3(s, &mut v);
        self.put_position([v.x, v.y, v.z]);
        let mut f = self.rd(|s| s.age);
        s.get_float32(&mut f);
        self.put_age(f);
        let mut f = self.rd(|s| s.lifetime);
        s.get_float32(&mut f);
        self.put_lifetime(f);
        let mut u = self.rd(|s| s.sfx_id);
        s.get_uint32(&mut u);
        self.put_sfx_id(u);
        let mut u = self.rd(|s| s.flags);
        s.get_uint32(&mut u);
        self.put_flags(u);
        let mut u = self.rd(|s| s.count);
        s.get_uint32(&mut u);
        self.put_count(u);
        let mut i = 0u32;
        while i < self.rd(|s| s.count) {
            let a: Option<Rc<dyn AutomatonInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            self.automata.borrow_mut().push(a);
            i += 1;
        }
        !s.get_error()
    }
}

/// Attractor: the controller's fields plus the distance curve.
/// Dropping the attractor frees the distance curve's vector, then the base controller's fields are dropped.
pub struct AutomataAttractor {
    pub base: AutomataController,
    /// Response curve giving strength by distance (see `get_current_strength`).
    pub distance_curve: RefCell<ResponseCurve>,
}

framework::concrete_slot!(AutomataAttractor);

impl AutomataAttractor {
    /// Starts every base controller field at zero except the 8-byte value `0x2_0000_0000` (SFX id 0, flags 2), with an empty list and an empty string, then an empty distance curve.
    pub fn new() -> Rc<Self> {
        let rc = {
            let rc = Self::zeroed();
            rc.base.put_flags(2);
            rc
        };
        AutomataAttractor::publish_concrete(&rc);
        rc
    }

    /// Every field zeroed, unlike `new`: for code that builds one before the full construction path exists, and for the tests.
    pub fn zeroed() -> Rc<Self> {
        let rc = {
            let rc = Rc::new(Self {
                base: AutomataController::default(),
                distance_curve: RefCell::new(ResponseCurve::default()),
            });
            rc.base.set_me(&(rc.clone() as Rc<dyn AutomataControllerInterface>));
            rc
        };
        AutomataAttractor::publish_concrete(&rc);
        rc
    }

    /// Accepts only an occupant that is not the attractor itself and belongs to one of the template's occupant groups (first matching group counts).
    /// If excluded states are set, an automaton whose state is one of them is rejected too.
    pub fn test_automata_filter(&self, a: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let own = self.base.occupant.borrow().clone();
        let same_occ = match (own.as_ref(), a) {
            (Some(o), Some(n)) => same(o, n),
            (None, None) => true,
            _ => false,
        };
        if same_occ {
            return false;
        }
        let t = self.base.template.borrow().clone().expect("tControllerTemplate");
        let tp = template_of(&t);
        let a = a.expect("cISC4Occupant*");
        let groups = tp.attractor().groups.borrow().clone();
        let mut ok = false;
        for g in groups {
            if a.is_occupant_group(g) {
                ok = true;
                break;
            }
        }
        if ok
            && !tp.excluded_states.is_empty()
            && let Some(auto) = a.as_automaton()
            && let Some(st) = auto.get_state()
        {
            let id = st.borrow().base().qword_8.trunc::<u32>();
            if tp.excluded_states.contains(&id) {
                ok = false;
            }
        }
        ok
    }

    /// Returns 0 when the bit for the current day is clear in the template's day mask (the shift count is masked to 31).
    /// Otherwise returns the distance curve at `dist` times the template's hour curve at the current hour, times `1 - dist / radius`, computed in f32 in that order.
    pub fn get_current_strength(&self, time: &tControllerTime, dist: f32) -> f32 {
        let t = self.base.template.borrow().clone().expect("tControllerTemplate");
        let tp = template_of(&t);
        if (tp.day_mask.wrapping_shr(u32::from(time.day_of_week)) & 1) == 0 {
            return 0.0;
        }
        let dist_curve = curve_output(&self.distance_curve.borrow(), dist);
        let hour_curve = curve_output(&tp.time_curve, time.hour);
        let combined = hour_curve * dist_curve;
        let r = self.base.get_radius();
        (1.0f32 - dist / r) * combined
    }
}

impl Object for AutomataAttractor {
    // Interface queries delegate to the controller's implementation: the serializable interface comes from the embedded subobject, and the controller interface returns this.
    // AddRef and Release use the controller's counted implementation; the object is finalized when the count drops below 2.
    framework::interfaces! { AutomataAttractor {
        dyn Serializable,
        dyn Object,
        dyn AutomataControllerInterface,
        struct AutomataAttractor,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release(self),
            framework::refcount::Op::Get => self.base.rd(|s| s.ref_count),
        }
    }
}

impl Serializable for AutomataAttractor {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataControllerInterface::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataControllerInterface::read(self, istream)
    }
    framework::gzclsid! {
        return CONTROLLER_TYPE_ATTRACTOR
    }
}

impl AutomataControllerInterface for AutomataAttractor {
    /// Runs once. Sets the distance curve to a copy of the template's curve, then runs the base init and returns true.
    /// The template is not checked, so a null template crashes.
    fn init(&self) -> bool {
        if self.base.rd(|s| s.initialized) {
            return true;
        }
        let t = self.base.template.borrow().clone().expect("tControllerTemplate (not checked)");
        *self.distance_curve.borrow_mut() = template_of(&t).attractor().response_curve.clone();
        self.base.init(self);
        true
    }
    fn shutdown(&self) -> bool {
        self.base.shutdown(self)
    }
    /// Returns the controller type id 0x6a1628ba.
    fn get_controller_type(&self) -> i32 {
        CONTROLLER_TYPE_ATTRACTOR.cast_signed()
    }
    framework::delegate! { to self.base;
        fn get_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
        fn get_template_name(&self) -> EngineString;
        fn get_template(&self) -> Option<Rc<tControllerTemplate>>;
        fn get_radius(&self) -> f32;
    }
    fn is_active(&self) -> bool {
        self.base.is_active(self)
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.base.get_position(self, out_position);
    }
    framework::delegate! { to self.base;
        fn check_flag(&self, controller_flag: AutomataControllerControllerFlag) -> bool;
        fn set_flag(&self, controller_flag: AutomataControllerControllerFlag, enabled: bool);
        fn set_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>);
        fn set_template(&self, template: Option<&Rc<tControllerTemplate>>);
    }
    /// Only applies when the template is an attractor template: assigns the list to the template's occupant-groups vector. Assigning the same vector to itself does nothing.
    fn set_automata_groups(&self, values: &[u32]) {
        let Some(t) = self.base.template.borrow().clone() else { return };
        let tp = template_of(&t);
        if tp.controller_type != CONTROLLER_TYPE_ATTRACTOR {
            return;
        }
        let ext = tp.attractor();
        if std::ptr::eq(ext.groups.as_ptr().cast_const().cast::<u8>(), values.as_ptr().cast::<u8>()) {
            return;
        }
        let mut g = ext.groups.borrow_mut();
        g.clear();
        g.extend_from_slice(values);
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.base.set_position(vector);
    }
    fn activate(&self, active: bool) {
        self.base.activate(self, active);
    }
    fn set_lifetime(&self, lifetime: f32) {
        self.base.set_lifetime(lifetime);
    }
    fn get_occupant_bounding_box(&self, min_corner: &mut [f32; 3], max_corner: &mut [f32; 3]) {
        self.base.get_occupant_bounding_box(self, min_corner, max_corner);
    }
    fn get_bounding_box(&self, min_corner: &mut [f32; 3], max_corner: &mut [f32; 3]) {
        self.base.get_bounding_box(self, min_corner, max_corner);
    }
    fn get_lot_facing_point(&self, out_facing_point: &mut [f32; 3]) {
        self.base.get_lot_facing_point(out_facing_point);
    }
    fn is_point_within_radius(&self, vector: &[f32; 3], out_distance: Option<&mut f32>) -> bool {
        self.base.is_point_within_radius(self, vector, out_distance)
    }
    fn check_time_of_day(&self, controller_time: &tControllerTime, delta_time: &tControllerTime) {
        self.base.check_time_of_day(controller_time, delta_time);
    }
    framework::delegate! { to self.base, hooks self;
        fn check_effect_triggers(&self);
        fn notify_source_data_changed(&self);
        fn handle_view_changed(&self) -> bool;
    }
    /// Uses the base controller's implementation.
    fn handle_state_tick(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, ticks: u32, dt: f32) -> bool {
        self.base.handle_state_tick(automaton, ticks, dt)
    }
    /// If the template's capacity is above zero and the automaton is not already in the list, it is appended (taking a reference) and the count is incremented.
    /// Then the base handler runs. Returns false.
    fn handle_enter_state(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, state_id: u32) -> bool {
        let cap = self.base.template.borrow().as_ref().map_or(0, |t| template_of(t).capacity);
        if cap != 0 {
            let found = self.base.automata.borrow().iter().any(|x| same_automaton(x.as_ref(), automaton));
            if !found {
                self.base.automata.borrow_mut().push(automaton.cloned());
                self.base.put_count(self.base.rd(|s| s.count).wrapping_add(1));
            }
        }
        self.base.handle_enter_state(automaton, state_id);
        false
    }
    /// If the list is non-empty, the first entry matching the automaton is removed (releasing its reference) and the count is decremented.
    /// Then the base handler runs. Returns false.
    fn handle_exit_state(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, state_id: u32) -> bool {
        let pos = self.base.automata.borrow().iter().position(|x| same_automaton(x.as_ref(), automaton));
        if let Some(i) = pos {
            let gone = self.base.automata.borrow_mut().remove(i);
            self.base.put_count(self.base.rd(|s| s.count).wrapping_sub(1));
            drop(gone);
        }
        self.base.handle_exit_state(automaton, state_id);
        false
    }
    fn handle_remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.base.handle_remove_automaton(automaton)
    }
    fn get_behavior_template(&self, dist: f32, position: &Vector3) -> Option<Rc<tBehaviorTemplate>> {
        self.base.get_behavior_template(self, dist, position)
    }
    framework::delegate! { to self.base;
        fn is_full(&self) -> bool;
        fn tract_rect(&self) -> &Cell<GridRect<u8>>;
        fn is_expired(&self) -> bool;
        fn ready_to_expire(&self) -> bool;
    }
    fn is_tickable(&self) -> bool {
        self.base.is_tickable(self)
    }
    fn do_animation_tick(&self, dt: f32, ticks: u32, controller_time: &tControllerTime) {
        self.base.do_animation_tick(self, dt, ticks, controller_time);
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    /// Returns the class id 0x6a1628ba.
    fn get_gzclsid(&self) -> i32 {
        CONTROLLER_TYPE_ATTRACTOR.cast_signed()
    }
    fn final_release(&self) {
        self.base.final_release(self);
    }
}

/// Value of the manager's controller table (an [`OccupantMap`], looked up by the occupant's
/// address) holding a list of controllers: the occupant the key holds a reference to, and its
/// controllers.
#[derive(Default)]
pub struct OccupantControllers {
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub controllers: Vec<Rc<dyn AutomataControllerInterface>>,
}

/// Value of the manager's queue info table (an [`OccupantMap`] from an occupant's address to a
/// `ControllerQInfo`).
#[derive(Default)]
pub struct OccupantQInfo {
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub info: ControllerQInfo,
}

/// The key of both tables: the occupant's address, 0 for null. It identifies an entry and never
/// orders the walk.
pub fn occupant_key(o: Option<&Rc<dyn OccupantInterface>>) -> usize {
    o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize)
}

/// A value of an [`OccupantMap`]: it names the occupant its entry belongs to.
pub trait OccupantEntry {
    fn entry_occupant(&self) -> Option<&Rc<dyn OccupantInterface>>;
}

impl OccupantEntry for OccupantControllers {
    fn entry_occupant(&self) -> Option<&Rc<dyn OccupantInterface>> {
        self.occupant.as_ref()
    }
}

impl OccupantEntry for OccupantQInfo {
    fn entry_occupant(&self) -> Option<&Rc<dyn OccupantInterface>> {
        self.occupant.as_ref()
    }
}

/// A table keyed by occupant address ([`occupant_key`]) that is walked in occupant creation order
/// ([`OccupantInterface::creation_serial`]). The original's walk order follows heap addresses, which
/// cannot be reproduced. Entries with the same serial (the null occupant and occupants that keep
/// none count as 0) are walked in the order they were inserted.
pub struct OccupantMap<V> {
    /// Address to walk position; only used for lookups, never walked.
    index: BTreeMap<usize, (u64, u64)>,
    /// The entries by walk position: creation serial, then insertion number.
    entries: BTreeMap<(u64, u64), (usize, V)>,
    /// The insertion number of the next new entry.
    inserted: u64,
}

impl<V> Default for OccupantMap<V> {
    fn default() -> Self {
        Self { index: BTreeMap::new(), entries: BTreeMap::new(), inserted: 0 }
    }
}

impl<V: OccupantEntry> OccupantMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts only when the key is new (an existing value is kept); returns whether it inserted.
    pub fn insert(&mut self, k: usize, v: V) -> bool {
        if self.index.contains_key(&k) {
            return false;
        }
        let serial = v.entry_occupant().map_or(0, |o| o.creation_serial());
        let at = (serial, self.inserted);
        self.inserted += 1;
        self.index.insert(k, at);
        self.entries.insert(at, (k, v));
        true
    }

    pub fn get(&self, k: &usize) -> Option<&V> {
        self.index.get(k).and_then(|at| self.entries.get(at)).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, k: &usize) -> Option<&mut V> {
        let at = self.index.get(k)?;
        self.entries.get_mut(at).map(|(_, v)| v)
    }

    pub fn remove(&mut self, k: &usize) -> Option<V> {
        let at = self.index.remove(k)?;
        self.entries.remove(&at).map(|(_, v)| v)
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries in walk order.
    pub fn iter(&self) -> impl Iterator<Item = (&usize, &V)> {
        self.entries.values().map(|(k, v)| (k, v))
    }

    /// The entries in walk order, values mutable.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&usize, &mut V)> {
        self.entries.values_mut().map(|(k, v)| (&*k, v))
    }

    /// The keys in walk order.
    pub fn keys(&self) -> impl Iterator<Item = &usize> {
        self.iter().map(|(k, _)| k)
    }

    /// The values in walk order.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }
}

/// AutomataControllerManager (sizeof 0xd0). "Table order" in its methods is the walk order of
/// [`OccupantMap`]: occupant creation order.
pub struct AutomataControllerManager {
    pub(crate) st: RefCell<ControllerManagerState>,
    pub me: Weak<Self>,
    /// An `TwentyFourHourClockInterface` pointer (serialized with IID 0x681bd53a).
    pub clock: RefCell<Option<Rc<dyn TwentyFourHourClockInterface>>>,
    /// The controller grid.
    pub grid: RefCell<ControllerGrid>,
    /// A `AutomataScriptSystemInterface` pointer (Init).
    pub script_system: RefCell<Option<Rc<dyn AutomataScriptSystemInterface>>>,
    /// The controllers of each occupant.
    pub controllers: RefCell<OccupantMap<OccupantControllers>>,
    /// The queue info of each occupant.
    pub qinfo: RefCell<OccupantMap<OccupantQInfo>>,
    /// The second message-target subobject as the port's target (one per manager, so
    /// `RemoveNotification` finds it).
    target2: RefCell<Option<framework::message2::TargetRef>>,
    /// The first message-target subobject (the cheat's message handler).
    target1: RefCell<Option<Rc<dyn av_win::rz::MessageTarget>>>,
    /// Port plumbing (no original field): the reused snapshot of the controllers walked by
    /// `HandleViewChanged`, so a zoom frame does not allocate one `Vec` per occupant.
    view_scratch: RefCell<Vec<Rc<dyn AutomataControllerInterface>>>,
    /// Port plumbing (no original field): the flat walk list of the controller table.
    walk_cache: RefCell<Rc<ControllerWalkList>>,
}

/// Plain-data state of [`AutomataControllerManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct ControllerManagerState {
    /// Whether it has been set up (Init/Shutdown).
    pub initialized: bool,
    /// Set when the controller is loaded from a save; post-city-init handling only runs then.
    pub was_read: bool,
    /// Number of references.
    pub ref_count: u32,
    /// A `tControllerTime` value.
    pub time: tControllerTime,
    /// The second `tControllerTime`.
    pub time2: tControllerTime,
    /// A 3D vector: the view position of the last refresh (set when a message arrives).
    pub view_pos: [f32; 3],
    pub view_locked: bool,
    /// Whether controllers are on; toggled by the "on"/"off" cheat.
    pub enabled: bool,
    /// Port plumbing (no original field): bumped by every mutable access to `controllers`, so the
    /// flat walk list below knows when it is stale.
    pub walk_gen: u64,
    /// Port plumbing (no original field): the elapsed time and tick count of the frames whose
    /// controller update was folded into a later one in live play.
    pub pending_dt: f32,
    pub pending_ticks: u32,
    /// Port plumbing (no original field): live play spreads a view-change pass over the controllers
    /// across frames. `view_pass_gen` names the running pass (a new request replaces it) and
    /// `view_cursor` is how many of its controllers were handled.
    pub view_pass_gen: u64,
    pub view_pass_active: bool,
    pub view_cursor: usize,
}

impl AutomataControllerManager {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&ControllerManagerState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `initialized` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_initialized(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }
    /// Stores `was_read` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_was_read(&self, v: bool) {
        self.st.borrow_mut().was_read = v;
    }
    /// Stores `ref_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_ref_count(&self, v: u32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Stores `time` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_time(&self, v: tControllerTime) {
        self.st.borrow_mut().time = v;
    }
    /// Stores `time2` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_time2(&self, v: tControllerTime) {
        self.st.borrow_mut().time2 = v;
    }
    /// Stores `view_pos` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_view_pos(&self, v: [f32; 3]) {
        self.st.borrow_mut().view_pos = v;
    }
    /// Stores `view_locked` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_view_locked(&self, v: bool) {
        self.st.borrow_mut().view_locked = v;
    }
    /// Stores `enabled` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_enabled(&self, v: bool) {
        self.st.borrow_mut().enabled = v;
    }
    /// Stores `walk_gen` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_walk_gen(&self, v: u64) {
        self.st.borrow_mut().walk_gen = v;
    }
    /// Stores `pending_dt` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pending_dt(&self, v: f32) {
        self.st.borrow_mut().pending_dt = v;
    }
    /// Stores `pending_ticks` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pending_ticks(&self, v: u32) {
        self.st.borrow_mut().pending_ticks = v;
    }
    /// Stores `view_pass_gen` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_view_pass_gen(&self, v: u64) {
        self.st.borrow_mut().view_pass_gen = v;
    }
    /// Stores `view_pass_active` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_view_pass_active(&self, v: bool) {
        self.st.borrow_mut().view_pass_active = v;
    }
    /// Stores `view_cursor` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_view_cursor(&self, v: usize) {
        self.st.borrow_mut().view_cursor = v;
    }
}

/// Live play: the least elapsed time (milliseconds) between two controller updates.
const LIVE_CONTROLLER_TICK_MS: f32 = 32.0;

/// Live play: the longest one slice of a view-change pass over the controllers may run.
const LIVE_VIEW_PASS_SLICE: std::time::Duration = std::time::Duration::from_micros(1500);

/// A flat copy of the controller table in walk order (key by key, list order inside a key),
/// valid while the manager's `walk_gen` equals `generation`.
#[derive(Default)]
struct ControllerWalkList {
    generation: u64,
    /// Whether the list was built at all (a fresh manager starts with an empty, unbuilt list).
    built: bool,
    /// The table keys in walk order.
    keys: Vec<usize>,
    /// For each key, the end of its controllers inside `items`.
    ends: Vec<usize>,
    items: Vec<Rc<dyn AutomataControllerInterface>>,
}

/// Shared services that view-change handling reads for every controller (terrain, view utilities, city), fetched once per pass instead of once per controller.
/// Nothing in that loop sets or resets them, so the result is the same; only the lookups are hoisted.
pub(crate) struct ViewChangedEnv {
    terrain: Option<Rc<dyn TerrainInterface>>,
    vu: Rc<dyn av_iface::app::ViewUtilityStatics>,
    city: Rc<dyn CityInterface>,
}

impl ViewChangedEnv {
    /// The lookups of one `HandleViewChanged` call; `None` when `SL::spViewUtilities` or the city is
    /// not set (the per-controller path then runs unchanged).
    fn fetch() -> Option<Rc<Self>> {
        let c = ctx();
        Some(Rc::new(Self { terrain: c.try_terrain(), vu: c.try_view_utility_statics()?, city: c.try_city()? }))
    }
}

thread_local! {
    /// The env of the manager loop in progress (see [`ViewChangedEnv`]); empty outside it.
    static VIEW_CHANGED_ENV: RefCell<Option<Rc<ViewChangedEnv>>> = const { RefCell::new(None) };
}

/// Installs a [`ViewChangedEnv`] for the duration of the manager loop; restores the previous one on
/// drop (also on unwind), so a nested loop cannot leave a stale env behind.
struct ViewChangedScope(Option<Rc<ViewChangedEnv>>);
impl ViewChangedScope {
    fn enter(env: Option<Rc<ViewChangedEnv>>) -> Self {
        Self(VIEW_CHANGED_ENV.with(|e| std::mem::replace(&mut *e.borrow_mut(), env)))
    }
}
impl Drop for ViewChangedScope {
    fn drop(&mut self) {
        let prev = self.0.take();
        VIEW_CHANGED_ENV.with(|e| *e.borrow_mut() = prev);
    }
}

/// Second message-target face, handling two-argument messages.
struct ControllerTarget2(Weak<AutomataControllerManager>);
impl framework::message2::MessageTarget2Interface for ControllerTarget2 {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.0.upgrade().is_some_and(|m| m.do_message_ref(msg))
    }
}

/// First message-target face, handling generic messages.
struct ControllerTarget1(Weak<AutomataControllerManager>);
impl av_win::rz::MessageTarget for ControllerTarget1 {
    fn do_message(&self, msg: &mut Message) -> bool {
        self.0.upgrade().is_some_and(|m| m.do_message_2(msg))
    }
}

/// The 12 notifications sent during init and shutdown, in call order.
const CONTROLLER_MS2_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::CityPostInit,
    msg::NetworkOccupantChanged,
    msg::HourChanged,
    msg::CmSourceDataChanged,
    msg::ViewChanged,
    msg::ViewRotated,
    msg::GlobalEffectTrigger,
    msg::ScrollBegin,
    msg::ScrollEnd,
    msg::OccupantGroupAdded,
];
/// Cheat id and name that toggle controllers on and off.
const CHEAT_CONTROLLERS: (u32, &str) = (0xaba2b5bb, "controllers");

/// The message server (`SL::spMS2` is `dyn Any` in the av_iface), as `av-sim/protection_simulator.rs`.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

impl AutomataControllerManager {
    /// Starts with everything zero except the enabled flag (on); both tables are empty.
    /// Dropping the manager frees the two tables and the grid vector, and dropping what they hold releases it.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(ControllerManagerState {
                initialized: false,
                was_read: false,
                ref_count: 0,
                time: tControllerTime::default(),
                time2: tControllerTime::default(),
                view_pos: [0.0; 3],
                view_locked: false,
                enabled: true,
                walk_gen: 0,
                pending_dt: 0.0,
                pending_ticks: 0,
                view_pass_gen: 0,
                view_pass_active: false,
                view_cursor: 0,
            }),
            clock: RefCell::new(None),
            grid: RefCell::new(ControllerGrid::default()),
            script_system: RefCell::new(None),
            controllers: RefCell::new(OccupantMap::new()),
            qinfo: RefCell::new(OccupantMap::new()),
            target2: RefCell::new(None),
            target1: RefCell::new(None),
            view_scratch: RefCell::new(Vec::new()),
            walk_cache: RefCell::new(Rc::new(ControllerWalkList::default())),
        });
        CONTROLLER_MANAGERS.with(|s| s.publish(&rc));
        rc
    }

    /// The keys of the controller table in walk order (occupant creation order).
    fn controller_keys(&self) -> Vec<usize> {
        self.controllers.borrow().keys().copied().collect()
    }

    /// Mutable access to the controller table; marks the flat walk list stale.
    fn controllers_mut(&self) -> std::cell::RefMut<'_, OccupantMap<OccupantControllers>> {
        self.put_walk_gen(self.rd(|s| s.walk_gen).wrapping_add(1));
        self.controllers.borrow_mut()
    }

    /// The flat walk list, rebuilt (reusing its buffers when no walk still holds it) only when the
    /// table changed since it was built.
    fn walk_list(&self) -> Rc<ControllerWalkList> {
        let generation = self.rd(|s| s.walk_gen);
        let mut slot = self.walk_cache.borrow_mut();
        if slot.built && slot.generation == generation {
            return slot.clone();
        }
        if Rc::get_mut(&mut *slot).is_none() {
            *slot = Rc::new(ControllerWalkList::default());
        }
        let list = Rc::get_mut(&mut *slot).expect("unshared");
        list.keys.clear();
        list.ends.clear();
        list.items.clear();
        for (k, node) in self.controllers.borrow().iter() {
            list.keys.push(*k);
            list.items.extend(node.controllers.iter().cloned());
            list.ends.push(list.items.len());
        }
        list.generation = generation;
        list.built = true;
        slot.clone()
    }

    /// Calls `f` on every controller in walk order: the table keys are taken at the start, and each
    /// key's list is read when the walk reaches it. While the table is untouched that read comes
    /// from the flat list, with no allocation; once a callback changed the table, the remaining
    /// keys are read from the table itself, exactly as a fresh copy would be.
    fn walk_controllers(&self, mut f: impl FnMut(usize, &Rc<dyn AutomataControllerInterface>)) {
        let list = self.walk_list();
        let mut start = 0;
        for (i, &k) in list.keys.iter().enumerate() {
            let end = list.ends[i];
            if self.rd(|s| s.walk_gen) == list.generation {
                for c in &list.items[start..end] {
                    f(k, c);
                }
            } else {
                for c in self.controllers_of(k) {
                    f(k, &c);
                }
            }
            start = end;
        }
    }

    /// The controllers of one node (a copy: the calls below may reach the manager again).
    fn controllers_of(&self, k: usize) -> Vec<Rc<dyn AutomataControllerInterface>> {
        self.controllers.borrow().get(&k).map(|v| v.controllers.clone()).unwrap_or_default()
    }

    /// For each node in table order, releases the key's occupant and clears its queue info, then clears the table.
    pub fn clear_controller_q_info(&self) {
        let keys: Vec<usize> = self.qinfo.borrow().keys().copied().collect();
        for k in keys {
            let (occ, mut info) = {
                let mut m = self.qinfo.borrow_mut();
                let v = m.get_mut(&k).expect("node");
                (v.occupant.take(), std::mem::take(&mut v.info))
            };
            drop(occ);
            info.clear();
        }
        self.qinfo.borrow_mut().clear();
    }

    /// Empties the grid's tract vector. Then for each node in table order: shuts down and releases each controller in list order, clears the list, and releases the key's occupant. Finally clears the table.
    pub fn clear_controllers(&self) {
        self.grid.borrow_mut().tracts.clear();
        for k in self.controller_keys() {
            let (occ, list) = {
                let mut m = self.controllers_mut();
                let v = m.get_mut(&k).expect("node");
                (v.occupant.take(), std::mem::take(&mut v.controllers))
            };
            for c in list {
                c.shutdown();
                drop(c);
            }
            drop(occ);
        }
        self.controllers_mut().clear();
    }

    /// Runs only after a read. Each controller, in table then list order, looks up its template by name in the script system.
    /// If no template is found, a message is formatted ("Couldn't find automata controller template '%s' in scripts.  Removing controller.\n") but never output; the node is erased, and the controller is shut down and released.
    /// If found, the template is set, the controller is initialized, and it is added to the grid.
    pub fn handle_post_city_init(&self) {
        if !self.rd(|s| s.was_read) {
            return;
        }
        for k in self.controller_keys() {
            let mut i = 0usize;
            loop {
                let c = {
                    let m = self.controllers.borrow();
                    match m.get(&k).and_then(|v| v.controllers.get(i)) {
                        Some(c) => c.clone(),
                        None => break,
                    }
                };
                let name = c.get_template_name();
                let ss = self.script_system.borrow().clone().expect("cISC4AutomataScriptSystem*");
                match ss.get_controller_template(&name) {
                    None => {
                        self.controllers_mut().get_mut(&k).expect("node").controllers.remove(i);
                        c.shutdown();
                        drop(c);
                    }
                    Some(t) => {
                        c.set_template(Some(&t));
                        c.init();
                        self.grid.borrow_mut().add_controller(&c);
                        i += 1;
                    }
                }
            }
        }
    }

    /// Writes version 1 (u16), the clock, and the two controller times (hour as f32, day as i16).
    /// Then writes the occupants that have at least one controller without flag 8: their count, then for each such node in table order the occupant, the count of those controllers, and each of them.
    /// Then the queue table: its size, and per node the occupant, queue size, each automaton, queue point, direction and flag.
    pub fn write(&self, s: &dyn OStream) -> bool {
        use AutomataControllerControllerFlag as F;
        s.set_uint16(1);
        let clock = self.clock.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, clock.as_ref());
        let t = self.rd(|s| s.time);
        s.set_float32(t.hour);
        s.set_sint16(t.day_of_week.cast_signed());
        let t2 = self.rd(|s| s.time2);
        s.set_float32(t2.hour);
        s.set_sint16(t2.day_of_week.cast_signed());
        let keys = self.controller_keys();
        let mut n = 0u32;
        for &k in &keys {
            let any = self.controllers_of(k).iter().any(|c| !c.check_flag(F::FLAG_8));
            n += u32::from(any);
        }
        s.set_uint32(n);
        for &k in &keys {
            let list = self.controllers_of(k);
            let mut m = 0u32;
            for c in &list {
                m += u32::from(!c.check_flag(F::FLAG_8));
            }
            if m != 0 {
                let occ = self.controllers.borrow().get(&k).and_then(|v| v.occupant.clone());
                ::av_lib::load_save::write_serializable_rc(s, occ.as_ref());
                s.set_uint32(m);
                for c in &list {
                    if !c.check_flag(F::FLAG_8) {
                        ::av_lib::load_save::write_serializable_rc(s, Some(c));
                    }
                }
            }
        }
        let q = self.qinfo.borrow();
        s.set_uint32(q.len().trunc::<u32>());
        for (_, v) in q.iter() {
            ::av_lib::load_save::write_serializable_rc(s, v.occupant.as_ref());
            s.set_uint32(v.info.queue.len().trunc::<u32>());
            for a in &v.info.queue {
                ::av_lib::load_save::write_serializable_rc(s, Some(a));
            }
            let p = v.info.point;
            ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: p[0], y: p[1], z: p[2] });
            let d = v.info.dir;
            ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: d[0], y: d[1], z: d[2] });
            // Writes the bool as one byte.
            s.set_uint8(v.info.point_found);
        }
        !s.get_error()
    }

    /// Sets the was-read flag. Reads the version (u16, unused), the clock and the two controller times.
    /// Then per occupant: the occupant is inserted with an empty list (an occupant already present keeps its node, and controllers read for it are dropped), then the count and controllers are appended.
    /// Then per queue node: the occupant, inserted the same way; then the count, automata, point, direction and flag.
    /// Null controllers or automata read are dropped here, since a null in those lists would crash every later user.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.put_was_read(true);
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let clock: Option<Rc<dyn TwentyFourHourClockInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.clock.borrow_mut() = clock;
        let mut t = self.rd(|s| s.time);
        s.get_float32(&mut t.hour);
        let mut d = t.day_of_week.cast_signed();
        s.get_sint16(&mut d);
        t.day_of_week = d.cast_unsigned();
        self.put_time(t);
        let mut t2 = self.rd(|s| s.time2);
        s.get_float32(&mut t2.hour);
        let mut d2 = t2.day_of_week.cast_signed();
        s.get_sint16(&mut d2);
        t2.day_of_week = d2.cast_unsigned();
        self.put_time2(t2);
        let mut n = 0u32;
        s.get_uint32(&mut n);
        for _ in 0..n {
            let occ: Option<Rc<dyn OccupantInterface>> =
                ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let k = occupant_key(occ.as_ref());
            let inserted =
                self.controllers_mut().insert(k, OccupantControllers { occupant: occ, controllers: Vec::new() });
            let mut m = 0u32;
            s.get_uint32(&mut m);
            for _ in 0..m {
                let c: Option<Rc<dyn AutomataControllerInterface>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                if let (true, Some(c)) = (inserted, c) {
                    self.controllers_mut().get_mut(&k).expect("node").controllers.push(c);
                }
            }
        }
        let mut n = 0u32;
        s.get_uint32(&mut n);
        for _ in 0..n {
            let occ: Option<Rc<dyn OccupantInterface>> =
                ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let k = occupant_key(occ.as_ref());
            let inserted =
                self.qinfo.borrow_mut().insert(k, OccupantQInfo { occupant: occ, info: ControllerQInfo::default() });
            let mut m = 0u32;
            s.get_uint32(&mut m);
            if inserted {
                self.qinfo.borrow_mut().get_mut(&k).expect("node").info.queue_count = m.cast_signed();
            }
            for _ in 0..m {
                let a: Option<Rc<dyn AutomatonInterface>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                if let (true, Some(a)) = (inserted, a) {
                    self.qinfo.borrow_mut().get_mut(&k).expect("node").info.queue.push(a);
                }
            }
            let mut p = Vector3::default();
            ::av_lib::load_save_help::read_s3d_vector3(s, &mut p);
            let mut dir = Vector3::default();
            ::av_lib::load_save_help::read_s3d_vector3(s, &mut dir);
            // Reads a byte from the stream; any non-zero value is true.
            let mut b = 0u8;
            s.get_uint8(&mut b);
            if inserted {
                let mut q = self.qinfo.borrow_mut();
                let info = &mut q.get_mut(&k).expect("node").info;
                info.point = [p.x, p.y, p.z];
                info.dir = [dir.x, dir.y, dir.z];
                info.point_found = u8::from(b != 0);
            }
        }
        !s.get_error()
    }

    /// Handles the message with ID 0x230e27ac or 0xaba2b5bb by reading its string as a command line. With two or more arguments, "off" turns the controllers off and "on" turns them on. Returns true for that message and false for any other.
    pub fn do_message_2(&self, msg: &mut Message) -> bool {
        if msg.msg_type != MSG_CHEAT_AUTOMATA_CONTROLLERS.0 || msg.p1 != MSG_CHEAT_AUTOMATA_CONTROLLERS.1 {
            return false;
        }
        let text = msg.text().map(|s| s.as_str().to_string()).expect("cIGZString* (+0x10)");
        let cmd = cmd_line_from_str(&text);
        if cmd.argc() >= 2 {
            let a1 = cmd.argv(1).unwrap_or("");
            if a1.len() == 3 && a1 == "off" {
                self.put_enabled(false);
            } else {
                let a1 = cmd.argv(1).unwrap_or("");
                if a1.len() == 2 && a1 == "on" {
                    self.put_enabled(true);
                }
            }
        }
        true
    }

    /// Calls `HandleViewChanged` on every controller, in table order and then list order.
    /// The controllers are first copied into a reused buffer, in table order and then list order, and the table borrow is released before any call, so a controller that re-enters the manager cannot panic. Shared services are fetched once ([`ViewChangedEnv`]). A nested call finds the buffer already taken and uses a fresh one.
    pub fn handle_view_changed(&self) {
        if framework::vanilla::enhancements() {
            // Live play: a new pass replaces the one still running, and the first slice runs now.
            self.put_view_pass_gen(self.rd(|s| s.view_pass_gen).wrapping_add(1));
            let mut list = std::mem::take(&mut *self.view_scratch.borrow_mut());
            list.clear();
            for v in self.controllers.borrow().values() {
                list.extend(v.controllers.iter().cloned());
            }
            *self.view_scratch.borrow_mut() = list;
            self.put_view_cursor(0);
            self.put_view_pass_active(true);
            self.continue_view_pass(LIVE_VIEW_PASS_SLICE);
            return;
        }
        let mut list = std::mem::take(&mut *self.view_scratch.borrow_mut());
        list.clear();
        {
            let table = self.controllers.borrow();
            for v in table.values() {
                list.extend(v.controllers.iter().cloned());
            }
        }
        {
            let _scope = ViewChangedScope::enter(ViewChangedEnv::fetch());
            for c in &list {
                c.handle_view_changed();
            }
        }
        list.clear();
        *self.view_scratch.borrow_mut() = list;
    }

    /// Live play: handles the controllers of the running view-change pass for at most `budget`,
    /// then leaves the rest for the next call (every animation tick makes one). Does nothing when no
    /// pass is running. A pass requested while a slice runs replaces it.
    fn continue_view_pass(&self, budget: std::time::Duration) {
        if !self.rd(|s| s.view_pass_active) {
            return;
        }
        let pass = self.rd(|s| s.view_pass_gen);
        let list = std::mem::take(&mut *self.view_scratch.borrow_mut());
        let start = std::time::Instant::now();
        let mut i = self.rd(|s| s.view_cursor);
        {
            let _scope = ViewChangedScope::enter(ViewChangedEnv::fetch());
            while i < list.len() && self.rd(|s| s.view_pass_gen) == pass {
                let end = (i + 64).min(list.len());
                for c in &list[i..end] {
                    c.handle_view_changed();
                }
                i = end;
                if start.elapsed() >= budget {
                    break;
                }
            }
        }
        if self.rd(|s| s.view_pass_gen) != pass {
            return;
        }
        if i >= list.len() {
            let mut list = list;
            list.clear();
            *self.view_scratch.borrow_mut() = list;
            self.put_view_pass_active(false);
            self.put_view_cursor(0);
        } else {
            *self.view_scratch.borrow_mut() = list;
            self.put_view_cursor(i);
        }
    }

    /// Moves every controller whose flag bit 1 is set in the grid, then calls `HandleViewChanged` on it.
    pub fn update_controllers(&self) {
        self.walk_controllers(|_, c| {
            if c.check_flag(AutomataControllerControllerFlag::FLAG_1) {
                self.grid.borrow_mut().move_controller(c);
                c.handle_view_changed();
            }
        });
    }

    /// Builds a standard message with the given type and the controller as its payload, sends it through the shared message service, then releases it.
    pub fn send_controller_message(&self, msg_type: u32, c: Option<&Rc<dyn AutomataControllerInterface>>) {
        use framework::message2::Message2 as _;
        let ms2 = sl_ms2().expect("SL::spMS2");
        let m = framework::message2::StandardMessage::with_type(msg_type);
        m.set_void_object(1, c.map(|c| framework::concrete_slot::published(c.clone()) as Rc<dyn Object>));
        let mr: framework::message2::MessageRef = m;
        ms2.message_send(&mr);
    }
}

/// Builds a framework command line from a string.
fn cmd_line_from_str(s: &str) -> framework::cmdline::CmdLine {
    framework::cmdline::CmdLine::from_command_line(s)
}

// ---- R7-O0-11b: the manager's lookups and creation, and AutomataGenerator ----

/// The controller manager's class ID: 0xca14ca03.
pub const CLSID_AUTOMATA_CONTROLLER_MANAGER: u32 = 0xca14ca03;
/// Controller type and class ID of generators: 0x4a1628c5, also used for the generator template's type and class ID fields.
pub const CONTROLLER_TYPE_GENERATOR: u32 = 0x4a1628c5;
/// Property ID of the occupant groups: 0xaa1dd396 (-1440885866).
const PROP_OCCUPANT_GROUPS: u32 = 0xaa1dd396;

/// Creates a controller instance for the given class ID through the component manager. The automata director registers 0x6a1628ba (attractor) and 0x4a1628c5 (generator). For no framework or an unknown class ID, returns None, as a failed creation does.
fn gzcom_create_controller(clsid: u32) -> Option<Rc<dyn AutomataControllerInterface>> {
    ctx().create::<dyn AutomataControllerInterface>(clsid)
}

/// Adds hours to the time. The increment is brought into [0, 24) in steps of 24 (f32), each step moving the day by one (u16, wrapping), then added to the hour without normalizing.
/// The implementation lives with the value type in `av_iface::types` as `add_assign`.
pub fn controller_time_add_assign(t: &mut tControllerTime, hours: f32) {
    t.add_assign(hours);
}

fn same_opt<T: ?Sized, U: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<U>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl AutomataControllerManager {
    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.rd(|s| s.ref_count).wrapping_add(1);
        self.put_ref_count(n);
        n
    }

    /// Returns a copy of the stored controller time.
    pub fn get_controller_time(&self) -> tControllerTime {
        self.rd(|s| s.time)
    }

    /// Returns the controller manager's class ID, 0xca14ca03.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AUTOMATA_CONTROLLER_MANAGER
    }

    /// The controller templates of an occupant group, each to
    /// `AddControllerFromTemplate` in list order.
    fn add_group_templates(
        &self,
        g: &OccupantGroupTemplate,
        occ: Option<&Rc<dyn OccupantInterface>>,
        pos: Option<&[f32; 3]>,
    ) {
        let list = g.controllers.borrow().clone();
        for t in list {
            self.add_controller_from_template(occ, Some(&t), pos);
        }
    }

    /// A null occupant returns true. Otherwise, reads the occupant's group-ID property, and for each group in the script system adds its templates with no position. Then every special filter group that includes the occupant adds its templates. Returns true.
    pub fn add_controllers(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(o) = occ else { return true };
        let h = o.as_property_holder().expect("AsPropertyHolder (not checked in the original)");
        if let Some(p) = h.get_property(PROP_OCCUPANT_GROUPS) {
            let var = p.get_property_value_mut();
            let data = var.uint32_values();
            if var.get_count() != 0 {
                let mut i = 0u32;
                loop {
                    let ss = self.script_system.borrow().clone().expect("cISC4AutomataScriptSystem* (+0x68)");
                    let id = data[i as usize];
                    if let Some(g) = ss.get_occupant_group_by_id(id) {
                        self.add_group_templates(&g, occ, None);
                    }
                    i += 1;
                    if i >= var.get_count() {
                        break;
                    }
                }
            }
        }
        let ss = self.script_system.borrow().clone().expect("cISC4AutomataScriptSystem* (+0x68)");
        let groups = ss.get_special_filter_occupant_groups().clone();
        for g in groups {
            if g.is_occupant_included(&**o) {
                self.add_group_templates(&g, occ, None);
            }
        }
        true
    }

    /// Returns false if there is no script system or no group with this name. Otherwise adds the group's templates through `AddControllerFromTemplate`.
    pub fn add_controllers_from_occupant_group_by_name(
        &self,
        name: &EngineString,
        occ: Option<&Rc<dyn OccupantInterface>>,
        pos: Option<&[f32; 3]>,
    ) -> bool {
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let Some(g) = ss.get_occupant_group_by_name(name) else { return false };
        self.add_group_templates(&g, occ, pos);
        true
    }

    /// Same as the by-name version, but looks the group up by numeric ID.
    pub fn add_controllers_from_occupant_group_by_id(
        &self,
        id: u32,
        occ: Option<&Rc<dyn OccupantInterface>>,
        pos: Option<&[f32; 3]>,
    ) -> bool {
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let Some(g) = ss.get_occupant_group_by_id(id) else { return false };
        self.add_group_templates(&g, occ, pos);
        true
    }

    /// Looks up the occupant's controller list. If there is none, returns true. Otherwise moves each controller in the grid and calls `HandleViewChanged` on it, in list order. Returns true.
    pub fn move_controllers(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let k = occupant_key(occ);
        if self.controllers.borrow().get(&k).is_none() {
            return true;
        }
        for c in self.controllers_of(k) {
            self.grid.borrow_mut().move_controller(&c);
            c.handle_view_changed();
        }
        true
    }

    /// A null controller returns true. Otherwise moves it in the grid and calls `HandleViewChanged`, then returns true.
    pub fn move_controller(&self, c: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        let Some(c) = c else { return true };
        self.grid.borrow_mut().move_controller(c);
        c.handle_view_changed();
        true
    }

    /// Looks up the template by name through the script system, which is not null-checked. If no template is found, nothing is created. Otherwise delegates to `AddControllerFromTemplate`.
    pub fn add_controller_from_template_name(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        name: &EngineString,
        pos: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let ss = self.script_system.borrow().clone().expect("cISC4AutomataScriptSystem* (+0x68)");
        let t = ss.get_controller_template(name)?;
        self.add_controller_from_template(occ, Some(&t), pos)
    }

    /// Creates a controller from a template for the occupant, if allowed. First fetches the lot manager from the city service. With a template:
    /// - If there is an occupant and the template's 0x40 flag is clear, and the occupant has a lot, any controller already using this template on an occupant in the same lot makes the call fail (null).
    /// - If the template's exclusion radius is at least 1.0, the position (from the occupant or the given coordinates) and the grid bounds are used. The tracts covering that area are searched for a controller of this template, and any match fails the call.
    ///   Then the controller instance is created; failure builds a failure message and returns null. The controller is appended to the occupant's list (the new entry holds a reference to the occupant), then given its occupant or position, its template, and initialized, and added to the grid. The list keeps the creation reference.
    pub fn add_controller_from_template(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        t: Option<&Rc<tControllerTemplate>>,
        pos: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let lm = ctx().city().get_lot_manager();
        if let Some(t) = t {
            let tp = template_of(t);
            if let Some(o) = occ
                && tp.flags & 0x40 == 0
            {
                let lm = lm.as_ref().expect("cISC4LotManager (not checked in the original)");
                if let Some(lot) = lm.get_occupant_lot(Some(o)) {
                    for k in self.controller_keys() {
                        let ko = self.controllers.borrow().get(&k).and_then(|v| v.occupant.clone());
                        let other_lot = match ko {
                            None => None,
                            Some(ko) => lm.get_occupant_lot(Some(&ko)),
                        };
                        if other_lot.as_ref().is_some_and(|l| same(l, &lot)) {
                            for c in self.controllers_of(k) {
                                if same_opt(c.get_template().as_ref(), Some(t)) {
                                    return None;
                                }
                            }
                        }
                    }
                }
            }
            if tp.exclusion_radius >= 1.0f32 {
                let p = match occ {
                    None => *pos.expect("float const* (read without a check)"),
                    Some(o) => {
                        let mut q = [0.0f32; 3];
                        o.get_position(&mut q);
                        q
                    }
                };
                let r = tp.exclusion_radius;
                let mut rect = GridRect::<u8>::default();
                self.grid.borrow().get_grid_bounds(&Vector3 { x: p[0], y: p[1], z: p[2] }, r, &mut rect);
                let mut z = rect.y1;
                if z <= rect.y2 {
                    let mut found = false;
                    loop {
                        let mut x = rect.x1;
                        while x <= rect.x2 {
                            let list = {
                                let g = self.grid.borrow();
                                g.tracts[g.exclusion_tract_index(x, z)].clone()
                            };
                            for c in list {
                                if same_opt(c.get_template().as_ref(), Some(t)) {
                                    found = true;
                                    break;
                                }
                            }
                            x = x.wrapping_add(1);
                        }
                        z = z.wrapping_add(1);
                        if z > rect.y2 {
                            break;
                        }
                    }
                    if found {
                        return None;
                    }
                }
            }
        }
        let t = t.expect("tControllerTemplate (+0x34 read without a check)");
        let c = gzcom_create_controller(template_of(t).class_id)?;
        let k = occupant_key(occ);
        let exists = self.controllers.borrow().get(&k).is_some();
        if !exists {
            self.controllers_mut().insert(k, OccupantControllers { occupant: occ.cloned(), controllers: Vec::new() });
        }
        self.controllers_mut().get_mut(&k).expect("node").controllers.push(c.clone());
        match occ {
            None => {
                if let Some(p) = pos {
                    c.set_position(p);
                }
            }
            Some(o) => c.set_occupant(Some(o)),
        }
        c.set_template(Some(t));
        c.init();
        self.grid.borrow_mut().add_controller(&c);
        Some(c)
    }

    /// Looks up the template by name through the script system, which is not null-checked. If none is found, returns null. Otherwise returns the controller for the occupant and that template.
    pub fn get_controller_by_name(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        name: &EngineString,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let ss = self.script_system.borrow().clone().expect("cISC4AutomataScriptSystem* (+0x68)");
        let t = ss.get_controller_template(name)?;
        self.get_controller_by_template(occ, Some(&t))
    }

    /// Looks up the occupant's controller list first. A null template or a missing list gives null. Otherwise returns the first controller whose template is the given one.
    pub fn get_controller_by_template(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        t: Option<&Rc<tControllerTemplate>>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let k = occupant_key(occ);
        let found = self.controllers.borrow().get(&k).is_some();
        let t = t?;
        if !found {
            return None;
        }
        self.controllers_of(k).into_iter().find(|c| same_opt(c.get_template().as_ref(), Some(t)))
    }

    /// Returns the first controller in the tract at (x, z), in list order, whose template name matches and whose position is within `radius` of the given point. The position is read into a zeroed vector, and distance is computed as sqrt(dx² + dy² + dz²). A controller is within the radius if the radius is at least the distance, so a NaN distance fails.
    pub fn get_controller_by_position(
        &self,
        p: Vector3,
        name: &EngineString,
        radius: f32,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let list = self.grid.borrow().get_tract(p.x, p.z).clone();
        for c in list {
            let n = c.get_template_name();
            if n.as_str().as_bytes() != name.as_str().as_bytes() {
                continue;
            }
            let mut q = [0.0f32; 3];
            c.get_position(&mut q);
            let dy = q[1] - p.y;
            let dx = q[0] - p.x;
            let dz = q[2] - p.z;
            let d = (dz * dz + (dy * dy + dx * dx)).sqrt();
            if radius >= d {
                return Some(c);
            }
        }
        None
    }

    /// With controllers enabled, collects each controller in the tract at (x, z), in list order, that is active, has the given type, and passes the point-within-radius check for (x, 0, z). Each collected controller gets a reference added. Returns true when the list is non-empty, which can include entries already present.
    pub fn get_relevant_controllers_by_world_pos(
        &self,
        x: f32,
        z: f32,
        ty: u32,
        out: &mut Vec<Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        if !self.rd(|s| s.enabled) {
            return !out.is_empty();
        }
        let list = self.grid.borrow().get_tract(x, z).clone();
        let p = [x, 0.0f32, z];
        for c in list {
            if c.is_active() && c.get_controller_type().cast_unsigned() == ty && c.is_point_within_radius(&p, None) {
                out.push(c.clone());
            }
        }
        !out.is_empty()
    }

    /// Releases each controller in the list in order, then clears the list.
    pub fn release_controller_list(&self, l: &mut Vec<Rc<dyn AutomataControllerInterface>>) {
        l.clear();
    }

    /// Returns the occupant's queue info. If it is absent and `create` is set, inserts an empty entry for the occupant, adds a reference to the occupant (held by the entry), zeroes two fields, and initializes the queue point for the occupant. If it is absent and `create` is not set, returns None.
    pub fn get_controller_q_info(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        create: bool,
    ) -> Option<std::cell::RefMut<'_, ControllerQInfo>> {
        let k = occupant_key(occ);
        let found = self.qinfo.borrow().get(&k).is_some();
        if !found {
            if !create {
                return None;
            }
            self.qinfo
                .borrow_mut()
                .insert(k, OccupantQInfo { occupant: occ.cloned(), info: ControllerQInfo::default() });
            let mut m = self.qinfo.borrow_mut();
            let info = &mut m.get_mut(&k).expect("node").info;
            info.point_found = 0;
            info.queue_count = 0;
            info.init_queue_point(occ.expect("InitQueuePoint(null) dereferences it"));
        }
        Some(std::cell::RefMut::map(self.qinfo.borrow_mut(), |m| &mut m.get_mut(&k).expect("node").info))
    }
}

// ---- T-Automata-09: DoMessage(Message2*), RemoveControllers*, Release ------------------

/// Squared scroll-distance threshold for each zoom level.
pub const CONTROLLER_SCROLL_GRANULARITY_SQUARED: [f32; 5] = [
    f32::from_bits(0x488a_9c7a),
    f32::from_bits(0x4797_6147),
    f32::from_bits(0x46bc_2e14),
    f32::from_bits(0x45f2_0000),
    f32::from_bits(0x452e_3d70),
];
/// Message ID of the occupant-removed message handled by `DoMessage`.
pub const MSG_CM_OCCUPANT_REMOVED: u32 = <av_iface::msg::OccupantRemoved as av_iface::msg::MessageId>::ID;
pub const MSG_CM_OCCUPANT_INSERTED: u32 = <av_iface::msg::OccupantInserted as av_iface::msg::MessageId>::ID;
pub const MSG_CM_VIEW_CHANGED: u32 = <av_iface::msg::ViewChanged as av_iface::msg::MessageId>::ID;
pub const MSG_CM_VIEW_SCROLLED: u32 = <av_iface::msg::ViewRotated as av_iface::msg::MessageId>::ID;
pub const MSG_CM_SOURCE_DATA_CHANGED: u32 = <av_iface::msg::CmSourceDataChanged as av_iface::msg::MessageId>::ID;
pub const MSG_CM_ANIMATION_TICK: u32 = <av_iface::msg::AnimationTick as av_iface::msg::MessageId>::ID;
pub const MSG_CM_NETWORK_OCCUPANT: u32 = <msg::NetworkOccupantChanged as framework::message2::MessageId>::ID;
pub const MSG_CM_AUTOMATON: u32 = <av_iface::msg::AutomatonCallback as av_iface::msg::MessageId>::ID;
pub const MSG_CM_VIEW_UNLOCKED: u32 = <av_iface::msg::ScrollEnd as av_iface::msg::MessageId>::ID;
pub const MSG_CM_HOUR: u32 = <av_iface::msg::HourChanged as av_iface::msg::MessageId>::ID;
pub const MSG_CM_OCCUPANT_GROUP: u32 = <av_iface::msg::OccupantGroupAdded as av_iface::msg::MessageId>::ID;
pub const MSG_CM_EFFECT_TRIGGERS: u32 = <av_iface::msg::GlobalEffectTrigger as av_iface::msg::MessageId>::ID;
pub const MSG_CM_VIEW_LOCKED: u32 = <av_iface::msg::ScrollBegin as av_iface::msg::MessageId>::ID;
pub const MSG_CM_POST_CITY_INIT: u32 = <av_iface::msg::CityPostInit as av_iface::msg::MessageId>::ID;
/// The automaton-removed reason of `MSG_CM_AUTOMATON`: data value 3.
const AUTOMATON_REMOVED: u64 = 3;

/// The occupant behind a message's `GetVoid1` (the port carries it as the message's `Object`).
fn msg_void_occupant(msg: &framework::message2::MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}
/// The automaton behind a message's `GetVoid1` (`MSG_CM_AUTOMATON`).
fn msg_void_automaton(msg: &framework::message2::MessageRef) -> Option<Rc<dyn AutomatonInterface>> {
    framework::message2::take_unknown::<dyn AutomatonInterface>(&**msg)
}
/// Camera position and zoom level from the view utilities service, read by the scroll handling.
fn view_utilities_camera_and_zoom() -> ([f32; 3], usize) {
    let v = ctx().view_utilities();
    (v.eye(), v.zoom().wrap::<usize>())
}

/// Computes time − time2 as the time-of-day check does. time2's hour is brought into [0, 24) in steps of 24 (f32), with time's day moving the other way by one per step (u16). The hour is time.hour − the adjusted hour, and the day is time.day − time2.day (u16, wrapping).
pub fn controller_time_minus(a: tControllerTime, b: tControllerTime) -> tControllerTime {
    let mut day = a.day_of_week;
    let mut x = b.hour;
    if 0.0 > x {
        loop {
            x += 24.0f32;
            day = day.wrapping_add(1);
            if !(0.0 > x) {
                break;
            }
        }
    }
    if x >= 24.0 {
        loop {
            x += -24.0f32;
            day = day.wrapping_sub(1);
            if !(x >= 24.0) {
                break;
            }
        }
    }
    tControllerTime { hour: a.hour - x, day_of_week: day.wrapping_sub(b.day_of_week) }
}

impl AutomataControllerManager {
    /// Releases one reference. If the count is 2 or more, it is decremented and returned. Otherwise the manager is shut down and 0 is returned.
    pub fn release(&self) -> u32 {
        let n = self.rd(|s| s.ref_count);
        if n >= 2 {
            self.put_ref_count(n - 1);
            return n - 1;
        }
        self.final_release();
        0
    }

    /// Returns false if there is no script system or no group with this name. Otherwise removes the group's controllers for the occupant, using the template-based removal.
    pub fn remove_controllers_from_occupant_group_by_name(
        &self,
        name: &EngineString,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let Some(g) = ss.get_occupant_group_by_name(name) else { return false };
        self.remove_controllers_from_occupant_group(Some(&g), occ)
    }

    /// Same as the by-name version, but looks the group up by numeric ID.
    pub fn remove_controllers_from_occupant_group_by_id(
        &self,
        id: u32,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let Some(g) = ss.get_occupant_group_by_id(id) else { return false };
        self.remove_controllers_from_occupant_group(Some(&g), occ)
    }

    /// Removes every controller of the occupant: the template-based removal with no group filter.
    pub fn remove_controllers(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.remove_controllers_from_occupant_group(None, occ)
    }

    /// Runs the animation tick. The clock time (hour + minute / 60) becomes the current time; if it is earlier than the last one, the day is advanced. The delta given to controllers is the current time minus the previous time. The previous time's hour is first brought into [0, 24), each +24 adding a day and each -24 removing one, and its day is subtracted (16-bit). The current time is then normalized and copied to the previous time.
    /// If controllers are enabled and the vehicle manager is active, or else the pedestrian manager is active: `UpdateControllers` runs, then each controller in table order is handled. A tickable controller gets a tick with the tick count, the ticks and the delta. A controller that is expired and ready to expire is removed from the list, sent message 0xea298d50, removed from the grid, shut down, and released.
    fn do_animation_tick_manager(&self, ticks: u32, dt: f32) {
        self.continue_view_pass(LIVE_VIEW_PASS_SLICE);
        // Live play only: controllers (lifetimes, effect timers, time of day) have no per-frame
        // visual state, so at a high frame rate their update runs once per
        // `LIVE_CONTROLLER_TICK_MS` of accumulated time, handing over the summed elapsed time and
        // tick count. Deterministic runs tick every frame, unchanged.
        let (ticks, dt) = if framework::clock::deterministic() {
            (ticks, dt)
        } else {
            let acc_dt = self.rd(|s| s.pending_dt) + dt;
            let acc_ticks = self.rd(|s| s.pending_ticks).saturating_add(ticks);
            if acc_dt < LIVE_CONTROLLER_TICK_MS {
                self.put_pending_dt(acc_dt);
                self.put_pending_ticks(acc_ticks);
                return;
            }
            self.put_pending_dt(0.0);
            self.put_pending_ticks(0);
            (acc_ticks, acc_dt)
        };
        let clock = self.clock.borrow().clone().expect("+0x28 cISC424HourClock");
        let hour = clock.get_hour();
        let minute = clock.get_minute();
        let now = hour.to_f32_lossy() + minute.to_f32_lossy() / 60.0f32;
        let mut time = self.rd(|s| s.time);
        let mut day = u32::from(time.day_of_week);
        if time.hour > now {
            day = day.wrapping_add(1);
            time.day_of_week = day.trunc::<u16>();
        }
        time.hour = now;
        let time2 = self.rd(|s| s.time2);
        let mut adj_hour = time2.hour;
        if adj_hour < 0.0 {
            loop {
                let raised_hour = adj_hour + 24.0f32;
                day = day.wrapping_add(1);
                adj_hour = raised_hour;
                if !(raised_hour < 0.0) {
                    break;
                }
            }
        }
        if adj_hour >= 24.0 {
            loop {
                let lowered_hour = adj_hour + -24.0f32;
                day = day.wrapping_sub(1);
                adj_hour = lowered_hour;
                if !(lowered_hour >= 24.0) {
                    break;
                }
            }
        }
        let delta =
            tControllerTime { hour: now - adj_hour, day_of_week: (day.trunc::<u16>()).wrapping_sub(time2.day_of_week) };
        time.normalize();
        self.put_time(time);
        let city = ctx().city();
        let vm = city.get_vehicle_manager();
        let pm = city.get_pedestrian_manager();
        if self.rd(|s| s.enabled) {
            let on = vm.as_ref().is_some_and(|m| m.is_active()) || pm.as_ref().is_some_and(|m| m.is_active());
            if on {
                self.update_controllers();
                self.walk_controllers(|k, c| {
                    if c.is_tickable() {
                        c.do_animation_tick(dt, ticks, &delta);
                    }
                    if c.is_expired() && c.ready_to_expire() {
                        if let Some(node) = self.controllers_mut().get_mut(&k)
                            && let Some(i) = node.controllers.iter().position(|x| Rc::ptr_eq(x, c))
                        {
                            node.controllers.remove(i);
                        }
                        self.send_controller_message(0xea29_8d50, Some(c));
                        self.grid.borrow_mut().remove_controller(c);
                        c.shutdown();
                    }
                });
            }
        }
        self.put_time2(self.rd(|s| s.time));
    }

    /// The queue-info table's "queue point found" (`point_found` of each entry) cleared,
    /// entry by entry.
    fn clear_queue_points(&self) {
        for (_, v) in self.qinfo.borrow_mut().iter_mut() {
            v.info.point_found = 0;
        }
    }

    /// The message's void payload is passed as its unknown-object reference, and all calls go through the trait. Always returns true. Handled messages:
    /// - 0x99ef1143 (occupant removed) and 0x99ef1142 (occupant inserted): the occupant from the payload. For removal, a network occupant first has every queue point cleared. Occupants whose property holder has 0x029244db are skipped; otherwise their controllers are removed (removal) or added (insertion).
    /// - 0xa6b79602 (view changed) and 0xead61e16 (which also clears the flag): `HandleViewChanged`. 0xcad61e00 sets the flag.
    /// - 0xa6b79612 (scrolled): if the flag is clear and the camera has moved farther than the zoom level's threshold from the stored point, the stored point becomes the camera position and `HandleViewChanged` runs.
    /// - 0xaa1d07f3: `NotifySourceDataChanged` on every controller. 0xaa375fe8: `CheckEffectTriggers` on every controller, reading the message's data1 and data2. 0x09d92fc3 with data2 == 3: `HandleRemoveAutomaton` with the payload. Table order, then list order.
    /// - 0x86ad10ee: an animation tick, with data2 as the tick count and the low 32 bits of data3 as a float delta.
    /// - 0x89d3e9f3: if both the unknown-object and data1 are set, clears every queue point.
    /// - 0x44778230: the hour is increased by 1.0 (not normalized), then each controller's `CheckTimeOfDay` runs with the current time and the difference from the previous time, recomputed for each controller.
    /// - 0xebff18a3: data4 is a group ID from the script system for the occupant (skipped as above with 0x029244db). If the group exists, a random draw is made: when the group's chance value is at least a uniform random double, each of its templates is added with no position.
    /// - 0x26d31ec1: `HandlePostCityInit`.
    pub fn do_message_ref(&self, msg: &framework::message2::MessageRef) -> bool {
        match msg.get_type() {
            t @ (MSG_CM_OCCUPANT_REMOVED | MSG_CM_OCCUPANT_INSERTED) => {
                let occ = msg_void_occupant(msg).expect("GetVoid1 null: the original dereferences it");
                if t == MSG_CM_OCCUPANT_REMOVED {
                    let net = occ.as_network_occupant();
                    if net.is_some() {
                        self.clear_queue_points();
                    }
                    drop(net);
                }
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if h.has_property(crate::automata::PROP_SKIP_AUTOMATA_TRACKING) {
                    return true;
                }
                if t == MSG_CM_OCCUPANT_REMOVED {
                    AutomataControllerManagerInterface::remove_controllers(self, Some(&occ));
                } else {
                    AutomataControllerManagerInterface::add_controllers(self, Some(&occ));
                }
                true
            }
            MSG_CM_VIEW_CHANGED => {
                self.handle_view_changed();
                true
            }
            MSG_CM_VIEW_UNLOCKED => {
                self.put_view_locked(false);
                self.handle_view_changed();
                true
            }
            MSG_CM_VIEW_LOCKED => {
                self.put_view_locked(true);
                true
            }
            MSG_CM_VIEW_SCROLLED => {
                if self.rd(|s| s.view_locked) {
                    return true;
                }
                let (cam, zoom) = view_utilities_camera_and_zoom();
                let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_squared(
                    &self.rd(|s| s.view_pos),
                    &cam,
                );
                if d > CONTROLLER_SCROLL_GRANULARITY_SQUARED[zoom] {
                    self.put_view_pos(cam);
                    self.handle_view_changed();
                }
                true
            }
            MSG_CM_SOURCE_DATA_CHANGED => {
                for k in self.controller_keys() {
                    for c in self.controllers_of(k) {
                        c.notify_source_data_changed();
                    }
                }
                true
            }
            MSG_CM_EFFECT_TRIGGERS => {
                let _ = msg.get_data(1);
                let _ = msg.get_data(2);
                for k in self.controller_keys() {
                    for c in self.controllers_of(k) {
                        c.check_effect_triggers();
                    }
                }
                true
            }
            MSG_CM_AUTOMATON => {
                // B0328: the port's callback message carries the sender's address in data 1, not
                // the object; crate::automata::callback_sender gives it back during the delivery.
                // Without it every removal reached the controllers as null (the automaton stayed
                // in the automaton list and the queues, and RemoveFromQueue(null) panicked).
                let a = msg_void_automaton(msg).or_else(|| {
                    crate::automata::callback_sender(
                        <av_iface::msg::AutomatonCallback as av_iface::msg::MessageId>::take(
                            av_iface::msg::AsMessage2::as_message2(&*msg),
                        )
                        .unwrap()
                        .automaton_ptr,
                    )
                });
                if msg.get_data(2) != AUTOMATON_REMOVED {
                    return true;
                }
                for k in self.controller_keys() {
                    for c in self.controllers_of(k) {
                        c.handle_remove_automaton(a.as_ref());
                    }
                }
                true
            }
            MSG_CM_ANIMATION_TICK => {
                let ticks = <av_iface::msg::AnimationTick as av_iface::msg::MessageId>::take(
                    av_iface::msg::AsMessage2::as_message2(msg),
                )
                .unwrap()
                .elapsed_ms;
                let dt = f32::from_bits(
                    <av_iface::msg::AnimationTick as av_iface::msg::MessageId>::take(
                        av_iface::msg::AsMessage2::as_message2(msg),
                    )
                    .unwrap()
                    .elapsed_s,
                );
                self.do_animation_tick_manager(ticks, dt);
                true
            }
            MSG_CM_NETWORK_OCCUPANT => {
                // Both the message's unknown-object and its data1 must be set. Those slots are only checked for being present, never queried, so any object counts, not only a network occupant.
                let m = framework::message2::receive::<msg::NetworkOccupantChanged>(&**msg).expect("type checked");
                let slot = msg.get_unknown().is_some();
                if slot && m.flag_set {
                    self.clear_queue_points();
                }
                true
            }
            MSG_CM_HOUR => {
                let mut t = self.rd(|s| s.time);
                t.hour += 1.0f32;
                self.put_time(t);
                for k in self.controller_keys() {
                    for c in self.controllers_of(k) {
                        let now = self.rd(|s| s.time);
                        let delta = controller_time_minus(now, self.rd(|s| s.time2));
                        c.check_time_of_day(&now, &delta);
                    }
                }
                true
            }
            MSG_CM_OCCUPANT_GROUP => {
                let id = msg.get_data(4).trunc::<u32>();
                let occ = msg_void_occupant(msg).expect("GetVoid1 null: the original dereferences it");
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if h.has_property(crate::automata::PROP_SKIP_AUTOMATA_TRACKING) {
                    return true;
                }
                let ss =
                    self.script_system.borrow().clone().expect("+0x68 script system (no null check in the original)");
                let Some(g) = ss.get_occupant_group_by_id(id) else { return true };
                let mut rnd = Random::new(0xffff_ffff);
                let chance = f64::from(g.include_probability.get());
                if chance >= rnd.random_double_uniform() {
                    let list = g.controllers.borrow().clone();
                    for t in list {
                        AutomataControllerManagerInterface::add_controller_from_template(
                            self,
                            Some(&occ),
                            Some(&t),
                            None,
                        );
                    }
                }
                true
            }
            MSG_CM_POST_CITY_INIT => {
                self.handle_post_city_init();
                true
            }
            _ => true,
        }
    }
}

impl Object for AutomataControllerManager {
    // Interface lookup. ID 0xca14c9fc (`AutomataControllerManagerInterface`) returns this, and ID 1 returns this as well. The serializable interface 0xe4fda3d4 returns the serializable side. The message target interface 0x452294aa returns the message-target subobject the manager subscribes with ([`AutomataControllerManager::target2`]).
    framework::interfaces! { AutomataControllerManager {
        dyn AutomataControllerManagerInterface,
        dyn Object,
        dyn Serializable,
        dyn framework::message2::MessageTarget2Interface => |o| o.target2(),
        struct AutomataControllerManager,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => AutomataControllerManager::add_ref(self),
            framework::refcount::Op::Release => AutomataControllerManager::release(self),
            framework::refcount::Op::Get => self.rd(|s| s.ref_count),
        }
    }
}

impl Serializable for AutomataControllerManager {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataControllerManager::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataControllerManager::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the manager's class identifier.
        return CLSID_AUTOMATA_CONTROLLER_MANAGER
    }
}

impl AutomataControllerManagerInterface for AutomataControllerManager {
    fn init(&self) -> bool {
        AutomataControllerManager::init(self)
    }
    fn shutdown(&self) -> bool {
        AutomataControllerManager::shutdown(self)
    }
    fn add_controller_from_template_name(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        string: &EngineString,
        vector: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::add_controller_from_template_name(self, occupant, string, vector)
    }
    fn add_controller_from_template(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        controller_template: Option<&Rc<tControllerTemplate>>,
        vector: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::add_controller_from_template(self, occupant, controller_template, vector)
    }
    fn remove_controller(&self, occupant: Option<&Rc<dyn OccupantInterface>>, string: &EngineString) -> bool {
        AutomataControllerManager::remove_controller(self, occupant, string)
    }
    fn remove_controller_instance(&self, automata_controller: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        AutomataControllerManager::remove_controller_instance(self, automata_controller)
    }
    fn add_controllers_from_occupant_group_by_name(
        &self,
        group_name: &EngineString,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        position: Option<&[f32; 3]>,
    ) -> bool {
        AutomataControllerManager::add_controllers_from_occupant_group_by_name(self, group_name, occupant, position)
    }
    fn add_controllers_from_occupant_group_by_id(
        &self,
        group_id: u32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        position: Option<&[f32; 3]>,
    ) -> bool {
        AutomataControllerManager::add_controllers_from_occupant_group_by_id(self, group_id, occupant, position)
    }
    fn remove_controllers_from_occupant_group_by_name(
        &self,
        group_name: &EngineString,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        AutomataControllerManager::remove_controllers_from_occupant_group_by_name(self, group_name, occupant)
    }
    fn remove_controllers_from_occupant_group_by_id(
        &self,
        group_id: u32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        AutomataControllerManager::remove_controllers_from_occupant_group_by_id(self, group_id, occupant)
    }
    fn add_controllers(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AutomataControllerManager::add_controllers(self, occupant)
    }
    fn remove_controllers(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AutomataControllerManager::remove_controllers(self, occupant)
    }
    fn move_controllers(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AutomataControllerManager::move_controllers(self, occupant)
    }
    fn move_controller(&self, automata_controller: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        AutomataControllerManager::move_controller(self, automata_controller)
    }
    fn get_controller_by_name(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        name: &EngineString,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::get_controller_by_name(self, occupant, name)
    }
    fn get_controller_by_template(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        controller_template: Option<&Rc<tControllerTemplate>>,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::get_controller_by_template(self, occupant, controller_template)
    }
    fn get_controller_by_position(
        &self,
        position: Vector3,
        name: &EngineString,
        tolerance: f32,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::get_controller_by_position(self, position, name, tolerance)
    }
    fn get_relevant_controllers_by_world_pos(
        &self,
        x: f32,
        z: f32,
        radius: u32,
        out_automata_controllers: &mut Vec<Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        AutomataControllerManager::get_relevant_controllers_by_world_pos(self, x, z, radius, out_automata_controllers)
    }
    fn release_controller_list(&self, out_automata_controllers: &mut Vec<Rc<dyn AutomataControllerInterface>>) {
        AutomataControllerManager::release_controller_list(self, out_automata_controllers);
    }
    fn get_composite_attraction_effect(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_position: &mut Vector3,
        out_effect: &mut f32,
        out_range: &mut f32,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        AutomataControllerManager::get_composite_attraction_effect(self, occupant, out_position, out_effect, out_range)
    }
    fn get_composite_attraction_commotion(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> f32 {
        AutomataControllerManager::get_composite_attraction_commotion(self, network_occupant)
    }
    fn get_controller_time(&self) -> tControllerTime {
        AutomataControllerManager::get_controller_time(self)
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataControllerManager::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataControllerManager::read(self, istream)
    }
    fn get_gzclsid(&self) -> i32 {
        CLSID_AUTOMATA_CONTROLLER_MANAGER.cast_signed()
    }
    /// The older message type carries only the type and data fields 1..3. It is forwarded to [`AutomataControllerManager::do_message_ref`] as a standard message with those fields and no void pointer. Messages that read the void pointer fail on a null one.
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        let m = message.expect("DoMessage without a message (the original does not test)");
        let r = framework::message2::StandardMessage::new();
        {
            use framework::message2::Message2 as _;
            r.set_type(m.get_type());
            r.set_data(1, m.get_data1());
            r.set_data(2, m.get_data2());
            r.set_data(3, m.get_data3());
        }
        let r: framework::message2::MessageRef = r;
        AutomataControllerManager::do_message_ref(self, &r)
    }
    fn do_message_2(&self, out_message: &mut Message) -> bool {
        AutomataControllerManager::do_message_2(self, out_message)
    }
}

/// A generator is a controller plus its generation state. Dropping it only tears down the controller base; the added fields drop with it.
pub struct AutomataGenerator {
    pub(crate) st: RefCell<GeneratorState>,
    pub base: AutomataController,
    /// The random number generator.
    pub rng: RefCell<Random>,
}

/// Plain-data state of [`AutomataGenerator`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct GeneratorState {
    /// Elapsed controller time. [`check_time_of_day`] adds to it.
    pub time: tControllerTime,
    /// A `tControllerTime`.
    pub time2: tControllerTime,
    /// Number of automata generated so far, checked by `is_expired`.
    pub generated: u32,
    /// Limit on how many lifetime automata may be created (0: no limit).
    pub lifetime_automata_count: u32,
    /// The automata group chosen.
    pub group: i32,
    pub group_generated_count: i32,
    pub group_capacity: i32,
}

impl AutomataGenerator {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&GeneratorState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `time` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_time(&self, v: tControllerTime) {
        self.st.borrow_mut().time = v;
    }
    /// Stores `time2` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_time2(&self, v: tControllerTime) {
        self.st.borrow_mut().time2 = v;
    }
    /// Stores `generated` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_generated(&self, v: u32) {
        self.st.borrow_mut().generated = v;
    }
    /// Stores `lifetime_automata_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lifetime_automata_count(&self, v: u32) {
        self.st.borrow_mut().lifetime_automata_count = v;
    }
    /// Stores `group` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_group(&self, v: i32) {
        self.st.borrow_mut().group = v;
    }
    /// Stores `group_generated_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_group_generated_count(&self, v: i32) {
        self.st.borrow_mut().group_generated_count = v;
    }
    /// Stores `group_capacity` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_group_capacity(&self, v: i32) {
        self.st.borrow_mut().group_capacity = v;
    }
}

impl AutomataGenerator {
    /// Starts with the base controller state zeroed, except the flags field, which is set to 2. The random generator is seeded from the wall-clock time XOR the process clock. The generation fields start zeroed.
    pub fn new() -> Rc<Self> {
        let rc = Self::zeroed(u32::MAX);
        rc.base.put_flags(2);
        rc
    }

    /// Every field zeroed and the RNG seeded with `seed`, not the original constructor (in no sheet
    /// of this round): for the tests and the code that needs one before that port.
    pub fn zeroed(seed: u32) -> Rc<Self> {
        let rc = Rc::new(Self {
            base: AutomataController::default(),
            rng: RefCell::new(Random::new(seed)),
            st: RefCell::new(GeneratorState {
                time: tControllerTime::default(),
                time2: tControllerTime::default(),
                generated: 0,
                lifetime_automata_count: 0,
                group: 0,
                group_generated_count: 0,
                group_capacity: 0,
            }),
        });
        rc.base.set_me(&(rc.clone() as Rc<dyn AutomataControllerInterface>));
        rc
    }

    /// Sets the lifetime automata count, the number of automata the generator may create over its life.
    pub fn set_lifetime_automata_count(&self, n: u32) {
        self.put_lifetime_automata_count(n);
    }

    /// Creates automata for one tick. The count depends on the template's mode: mode 0 is the template's scale times x, rounded, with 0 becoming 1. Mode 2 is the residential population times the scale. Mode 1 uses the school or hospital query for an occupant of the right type, else the occupancy of the lot under its first bounding cell. Other modes create nothing, as does a count of 0 in modes 1 and 2.
    /// At most 25 are created, and the city must have an automata controller manager. The source is the lot's facing point, or else the position. Certain flags instead take candidate cells from the networks within the radius; none means nothing is created.
    /// The cap is the generator's count when above 1, else the template's capacity (0 means no cap). On each try, while under the cap: from a candidate cell a random point is pulled onto the ring between the template's minimum and maximum radius around the bounding-box intersection. It must lie on a valid network tile, and its height comes from the road. Without cells, a random angle and distance place the point from the intersection (or the source), at terrain height inside city bounds.
    /// The group is chosen when none is set or its counter has reached the limit; no manager ends the loop. Each new automaton is counted, given the manager as its callback, and driven by the template's behaviour, or a default state. Reaching the lifetime count ends the loop.
    pub fn trigger_generator(&self, _t: &tControllerTime, x: f32) {
        let city = city();
        let tpl = self.base.template.borrow().clone().expect("tControllerTemplate (+0x20, read without a check)");
        let tp = template_of(&tpl);
        let g = tp.generator();
        let round = |v: f32| x86_add(v, 12582912.0).to_bits().wrapping_add(0xb4c0_0000);
        let n: u32 = match g.amount_kind {
            0 => {
                let r = round(x86_mul(x, g.amount));
                if r != 0 { r } else { 1 }
            }
            2 => {
                let rs = city.get_residential_simulator().expect("GetResidentialSimulator (not checked)");
                let r = round(x86_mul(rs.get_population().to_f32_lossy(), g.amount));
                if r == 0 {
                    return;
                }
                r
            }
            1 => {
                let occ = self.base.occupant.borrow().clone();
                let Some(occ) = occ else { return };
                if occ.get_type() != 0x2781_28a0 {
                    return;
                }
                let rs = city.get_residential_simulator();
                let rs = || rs.clone().expect("GetResidentialSimulator (not checked)");
                // The local the original builds: an empty string, with its other fields zeroed;
                // the rest of the stack slot is left as it was (zero here).
                let mut q = ResidentialSimulatorQueryData {
                    name: EngineString::from_str(""),
                    f20: 0,
                    property_a_28: 0,
                    property_b_2c: 0,
                    tract_quotient_30: 0,
                    tract_ceil_quotient_34: 0,
                    property_c_38: 0,
                    float_property_3c: 0.0,
                    budget_factor_40: 0.0,
                    budget_value_44: 0,
                    budget_factor_48: 0.0,
                    budget_value_4c: 0,
                };
                let r = if occ.is_occupant_group(0x1503) || occ.is_occupant_group(0x1504) {
                    rs().get_school_query_data(Some(&occ), &mut q);
                    round(x86_mul(q.property_c_38.to_f32_lossy(), g.amount))
                } else if occ.is_occupant_group(0x1507) {
                    rs().get_hospital_query_data(Some(&occ), &mut q);
                    round(x86_mul(q.property_c_38.to_f32_lossy(), g.amount))
                } else {
                    let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                    occ.get_bounding_city_cells(&mut rect);
                    let lm = ctx().lot_manager();
                    match lm.get_lot(rect.x1, rect.y1, false) {
                        None => 0,
                        Some(lot) => round(x86_mul(lot.get_occupancy(), g.amount)),
                    }
                };
                if r == 0 {
                    return;
                }
                r
            }
            _ => return,
        };
        let tries = n.min(25);
        let mut src = [0.0f32; 3];
        let mut p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let Some(mgr) = city.get_automata_controller_manager() else { return };
        if AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag(16)) {
            AutomataControllerInterface::get_lot_facing_point(self, &mut src);
        } else {
            AutomataControllerInterface::get_position(self, &mut src);
        }
        let center = [src[0], src[2]];
        let mut cells: Vec<GridPoint<i32>> = Vec::new();
        let net_flags = if AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag(0x80)) {
            0xc49
        } else if AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag(0x800)) {
            2
        } else {
            0
        };
        if net_flags != 0 {
            self.get_networks_in_radius(&mut cells, net_flags);
            if cells.is_empty() {
                return;
            }
        }
        let cap = {
            let c = self.rd(|s| s.group_capacity).cast_unsigned();
            if c > 1 {
                c
            } else if tp.capacity < 1 {
                u32::MAX
            } else {
                tp.capacity
            }
        };
        let me_ctl = self.base.me_ctl.borrow().as_ref().and_then(std::rc::Weak::upgrade);
        let callback = controller_manager_callback(&mgr);
        let mut i = 0u32;
        loop {
            if self.base.rd(|s| s.count) > cap {
                break;
            }
            let mut a: [f32; 2];
            let mut hit = [0.0f32; 2];
            let dist: f32;
            if cells.is_empty() {
                let (ang, r) = {
                    let mut rng = self.rng.borrow_mut();
                    let ang = rng.random_double_range_uniform(0.0, f64::from_bits(0x401921fb_60000000));
                    let r = rng.random_double_range_uniform(f64::from(tp.radius), f64::from(g.radius));
                    (ang, r)
                };
                let ang = ang.to_f32_lossy();
                a = [x86_add(center[0], 10000.0), x86_add(center[1], 0.0)];
                let pt = a;
                ::av_lib::geometry_utilities::GeometryUtilities::rotate_point_2d(&center, &pt, ang, &mut a);
                let dx = x86_sub(a[0], center[0]);
                let dz = x86_sub(a[1], center[1]);
                let ok = self.base.get_bounding_box_intersection(self, &center, &a, Some(&mut hit));
                let r = r.to_f32_lossy();
                let inv = x86_div(1.0, x86_sqrt(x86_add(x86_mul(dz, dz), x86_add(x86_mul(dx, dx), 0.0))));
                let ux = x86_mul(dx, inv);
                let uz = x86_mul(dz, inv);
                let uy = x86_mul(inv, 0.0);
                let b = if ok { [hit[0], src[1], hit[1]] } else { src };
                p.x = x86_add(x86_mul(ux, r), b[0]);
                p.y = x86_add(x86_mul(uy, r), b[1]);
                p.z = x86_add(x86_mul(uz, r), b[2]);
                dist = r;
                p.y =
                    if city.location_is_in_bounds(p.x, p.z) { ctx().terrain().get_altitude(p.x, p.z) } else { src[1] };
            } else {
                let (cx, cz, d1, d2) = {
                    let mut rng = self.rng.borrow_mut();
                    let k = rng.random_uint32_uniform(cells.len().trunc::<u32>()) as usize;
                    let (cx, cz) = (cells[k].x, cells[k].y);
                    let d1 = rng.random_double_uniform();
                    let d2 = rng.random_double_uniform();
                    (cx, cz, d1, d2)
                };
                p.x = (d1 * 16.0 + f64::from(cx.wrapping_shl(4))).to_f32_lossy();
                p.z = (d2 * 16.0 + f64::from(cz.wrapping_shl(4))).to_f32_lossy();
                a = [p.x, p.z];
                if self.base.get_bounding_box_intersection(self, &center, &a, Some(&mut hit)) {
                    let len = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_2d(&a, &hit);
                    let lim = if tp.radius > len {
                        Some(tp.radius)
                    } else if len > g.radius {
                        Some(g.radius)
                    } else {
                        None
                    };
                    if let Some(lim) = lim {
                        let dx = x86_sub(a[0], hit[0]);
                        let dz = x86_sub(a[1], hit[1]);
                        let inv = x86_div(1.0, x86_sqrt(x86_add(x86_mul(dz, dz), x86_mul(dx, dx))));
                        let nx = x86_mul(x86_mul(dx, inv), lim);
                        let nz = x86_mul(x86_mul(inv, dz), lim);
                        a = [nx, nz];
                        p.x = x86_add(nx, hit[0]);
                        p.z = x86_add(nz, hit[1]);
                    }
                }
                let net = city.get_traffic_network().expect("GetTrafficNetwork (not checked)");
                if !net.constrain_point_to_network_tile(&mut p, net_flags) {
                    i += 1;
                    if i < tries {
                        continue;
                    }
                    break;
                }
                let net = city.get_traffic_network().expect("GetTrafficNetwork (not checked)");
                let y = net.get_road_altitude(p.x, p.z);
                p.y = y;
                let ex = x86_sub(src[0], p.x);
                let ey = x86_sub(src[1], y);
                let ez = x86_sub(src[2], p.z);
                dist = x86_sqrt(x86_add(x86_mul(ez, ez), x86_add(x86_mul(ey, ey), x86_mul(ex, ex))));
            }
            let _ = a;
            if self.rd(|s| s.group) == 0
                || self.rd(|s| s.group_generated_count).cast_unsigned() >= self.rd(|s| s.group_capacity).cast_unsigned()
            {
                self.choose_automata_group();
            }
            let Some(am) = crate::automata::get_automata_manager_for_group(self.rd(|s| s.group).cast_unsigned()) else {
                break;
            };
            let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let created = am.create_automaton(
                self.rd(|s| s.group).cast_unsigned(),
                &p,
                0x0200_0002,
                &key,
                None,
                g.priority,
                None,
            );
            if let Some(auto) = created {
                self.base.automata.borrow_mut().push(Some(auto.clone()));
                self.base.put_count(self.base.rd(|s| s.count).wrapping_add(1));
                self.put_group_generated_count(self.rd(|s| s.group_generated_count).wrapping_add(1));
                auto.add_callback(Some(&callback));
                match AutomataControllerInterface::get_behavior_template(self, dist, &p) {
                    Some(bt) => {
                        auto.push_behavior(Some(&*bt), me_ctl.as_ref());
                    }
                    None => {
                        auto.push_state(0, me_ctl.as_ref(), -1.0, false, 0, 0, None);
                    }
                }
                let life = self.rd(|s| s.lifetime_automata_count);
                if life != 0 {
                    let v = self.rd(|s| s.generated).wrapping_add(1);
                    self.put_generated(v);
                    if v >= life {
                        break;
                    }
                }
            }
            i += 1;
            if i >= tries {
                break;
            }
        }
    }

    /// Chooses the automata group. With two or more groups in the template, one is picked at random, else the first (an empty list gives 0). Sets the chosen group, resets the counter, and sets the limit to a random value in the template's range.
    pub fn choose_automata_group(&self) {
        let t = self.base.template.borrow().clone().expect("tControllerTemplate (not checked)");
        let g = template_of(&t).generator();
        let groups = g.groups.borrow().clone();
        let n = groups.len().trunc::<u32>();
        let mut idx = 0usize;
        if n >= 2 {
            idx = self.rng.borrow_mut().random_uint32_uniform(n) as usize;
        }
        self.put_group(groups.get(idx).copied().unwrap_or(0).cast_signed());
        self.put_group_generated_count(0);
        let v = self.rng.borrow_mut().random_sint32_range_uniform(g.range_min, g.range_max);
        self.put_group_capacity(v);
    }

    /// Adds the second time's hours to the stored time, and its day to the stored day count.
    pub fn check_time_of_day(&self, _a: &tControllerTime, b: &tControllerTime) {
        let mut t = self.rd(|s| s.time);
        controller_time_add_assign(&mut t, b.hour);
        t.day_of_week = t.day_of_week.wrapping_add(b.day_of_week);
        self.put_time(t);
    }

    /// Collects the network cells within the radius. These are the occupant's bounding box in cells, grown by the template's outer radius, with the inner box (grown by the minimum radius, or empty) excluded. With the facing flag and an occupant, the lot's facing collapses one side of the ring onto the inner box. Each cell in the outer box, outside the inner box, whose traffic tile has a network occupant matching the flags is added.
    pub fn get_networks_in_radius(&self, out: &mut Vec<GridPoint<i32>>, flags: u32) {
        let city = ctx().city();
        let net = city.get_traffic_network();
        let facing = |occ: &Rc<dyn OccupantInterface>| -> Option<i32> {
            let lm = city.get_lot_manager()?;
            let lot = lm.get_occupant_lot(Some(occ))?;
            Some(lot.get_facing())
        };
        let tile = |x: i32, z: i32| -> Option<bool> {
            let net = net.as_ref().expect("cISC4TrafficNetworkMap (not checked)");
            let tile = net.safe_get_tile_info_at_cell(x, z)?;
            // Tile info is read straight, as the original does: the av_iface TileInfo is the
            // `TrafficTileInfo` trait (avenue's struct implements it), so no reader hook is needed.
            // The hook this replaced was never installed by production (B0283).
            let no = tile.network_occupant().expect("TileInfo +0x0 (not checked)");
            Some(no.has_any_network_flag(flags))
        };
        self.get_networks_in_radius_with(out, &facing, &tile);
    }

    /// The body of the above, with the city's part filled in. The facing comes from the lot manager and the occupant's lot, and is None without either. The tile is looked up at (x, z), and its network occupant is checked for the flags; None without a tile.
    pub fn get_networks_in_radius_with(
        &self,
        out: &mut Vec<GridPoint<i32>>,
        facing: &dyn Fn(&Rc<dyn OccupantInterface>) -> Option<i32>,
        tile: &dyn Fn(i32, i32) -> Option<bool>,
    ) {
        let t = self.base.template.borrow().clone().expect("tControllerTemplate (not checked)");
        let tp = template_of(&t);
        let mut mn = [0.0f32; 3];
        let mut mx = [0.0f32; 3];
        AutomataControllerInterface::get_occupant_bounding_box(self, &mut mn, &mut mx);
        let (min_x, min_z, max_x, max_z) = (mn[0], mn[2], mx[0], mx[2]);
        let radius = tp.radius;
        let f148 = tp.generator().radius;
        let mut x_lo = fast_floor((min_x - f148) * 0.0625f32);
        let mut z_lo = fast_floor((min_z - f148) * 0.0625f32);
        let mut x_hi = fast_floor((max_x + f148) * 0.0625f32);
        let mut z_hi = fast_floor((max_z + f148) * 0.0625f32);
        let inner_radius = if f148 == radius { 0.0f32 } else { radius };
        let mut inner_x_lo = fast_floor((min_x - inner_radius) * 0.0625f32);
        let mut inner_z_lo = fast_floor((min_z - inner_radius) * 0.0625f32);
        let mut inner_x_hi = fast_floor((max_x + inner_radius) * 0.0625f32);
        let mut inner_z_hi = fast_floor((inner_radius + max_z) * 0.0625f32);
        let occ = self.base.occupant.borrow().clone();
        if AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag::FLAG_16)
            && let Some(o) = occ.as_ref()
        {
            match facing(o) {
                Some(0) => {
                    z_hi = inner_z_lo;
                    inner_z_hi = inner_z_lo;
                }
                Some(1) => {
                    x_lo = inner_x_hi;
                    inner_x_lo = inner_x_hi;
                }
                Some(2) => {
                    z_lo = inner_z_hi;
                    inner_z_lo = inner_z_hi;
                }
                Some(3) => {
                    x_hi = inner_x_lo;
                    inner_x_hi = inner_x_lo;
                }
                _ => {}
            }
        }
        if z_lo > z_hi {
            return;
        }
        loop {
            if x_lo <= x_hi {
                let mut x = x_lo;
                loop {
                    if let Some(has) = tile(x, z_lo)
                        && has
                        && (z_lo >= inner_z_hi || z_lo <= inner_z_lo || x <= inner_x_lo || x >= inner_x_hi)
                    {
                        out.push(GridPoint { x: x, y: z_lo });
                    }
                    let more = x < x_hi;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = z_lo < z_hi;
            z_lo = z_lo.wrapping_add(1);
            if !more {
                break;
            }
        }
    }
}

impl Object for AutomataGenerator {
    // Delegates to the controller's interface. Answers the serializable, generic and controller interfaces. Reference counting is the controller's; final release runs when the count drops below two.
    framework::interfaces! { AutomataGenerator {
        dyn Serializable,
        dyn Object,
        dyn AutomataControllerInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count and returns it.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Decrements the reference count and returns it. Below two, final release runs and 0 is returned.
            framework::refcount::Op::Release => self.base.release(self),
            framework::refcount::Op::Get => self.base.rd(|s| s.ref_count),
        }
    }
}

impl Serializable for AutomataGenerator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataControllerInterface::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataControllerInterface::read(self, istream)
    }
    framework::gzclsid! {
        return CONTROLLER_TYPE_GENERATOR
    }
}

/// Bridge used as an automaton callback. Automata take a framework message target, so this bridge converts each message into one with the same type and data fields 1..3, and passes it to the manager's `do_message`. It holds the manager weakly, since automata do not own it. One is kept per manager so its pointer stays stable.
struct ControllerManagerCallback {
    mgr: Weak<dyn AutomataControllerManagerInterface>,
}

/// No face of its own (the manager's `target2` is only passed as the callback target); the
/// count is the Rc's.
impl Object for ControllerManagerCallback {}

impl av_iface::MessageTarget2Interface for ControllerManagerCallback {
    fn do_message(&mut self, msg: &dyn av_iface::Message2) -> bool {
        let Some(m) = self.mgr.upgrade() else { return true };
        let mut r = framework::message::StandardMessage::new(msg.get_type());
        framework::Message2::set_data1(&mut r, msg.get_data1());
        framework::Message2::set_data2(&mut r, msg.get_data2());
        framework::Message2::set_data3(&mut r, msg.get_data3());
        let r: Rc<dyn av_iface::Message2> = Rc::new(r);
        m.do_message(Some(&r))
    }
}

/// A manager (by address) and the message target the manager notifies.
type ManagerCallback = (usize, Weak<dyn AutomataControllerManagerInterface>, Rc<dyn av_iface::MessageTarget2Interface>);

thread_local! {
    /// The [`ControllerManagerCallback`] of each controller manager (by the manager's address).
    static MANAGER_CALLBACKS: RefCell<Vec<ManagerCallback>> = const { RefCell::new(Vec::new()) };
}

/// The callback target of `mgr` (`target2`): the same object for the same live manager.
fn controller_manager_callback(
    mgr: &Rc<dyn AutomataControllerManagerInterface>,
) -> Rc<dyn av_iface::MessageTarget2Interface> {
    let addr = Rc::as_ptr(mgr).cast::<()>() as usize;
    MANAGER_CALLBACKS.with(|c| {
        let mut c = c.borrow_mut();
        c.retain(|(_, w, _)| w.strong_count() > 0);
        if let Some((_, _, t)) =
            c.iter().find(|(a, w, _)| *a == addr && w.upgrade().is_some_and(|m| Rc::ptr_eq(&m, mgr)))
        {
            return t.clone();
        }
        let t: Rc<dyn av_iface::MessageTarget2Interface> =
            Rc::new(ControllerManagerCallback { mgr: Rc::downgrade(mgr) });
        c.push((addr, Rc::downgrade(mgr), t.clone()));
        t
    })
}

impl AutomataControllerInterface for AutomataGenerator {
    fn init(&self) -> bool {
        // Runs the base initialisation once and returns true.
        if self.base.rd(|s| s.initialized) {
            return true;
        }
        self.base.init(self);
        true
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the controller type identifier for generators.
    fn get_controller_type(&self) -> i32 {
        CONTROLLER_TYPE_GENERATOR.cast_signed()
    }
    framework::delegate! { to self.base;
        fn get_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
        fn get_template_name(&self) -> EngineString;
        fn get_template(&self) -> Option<Rc<tControllerTemplate>>;
    }
    /// Returns the template's radius, or 0 without a template.
    fn get_radius(&self) -> f32 {
        match self.base.template.borrow().as_ref() {
            Some(t) => template_of(t).generator().radius,
            None => 0.0,
        }
    }
    fn is_active(&self) -> bool {
        self.base.is_active(self)
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.base.get_position(self, out_position);
    }
    framework::delegate! { to self.base;
        fn check_flag(&self, controller_flag: AutomataControllerControllerFlag) -> bool;
        fn set_flag(&self, controller_flag: AutomataControllerControllerFlag, enabled: bool);
        fn set_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>);
    }
    /// Sets the template. Setting one clears the name and copies its lifetime and flags. For a generator template only, the lifetime automata count is taken from the template, and the group-count limit is set to a random value in its range.
    fn set_template(&self, controller_template: Option<&Rc<tControllerTemplate>>) {
        *self.base.template.borrow_mut() = controller_template.cloned();
        let Some(t) = controller_template else { return };
        *self.base.name.borrow_mut() = EngineString::from_str("");
        let tp = template_of(t);
        self.base.put_lifetime(f32::from_bits(tp.lifetime.to_bits()));
        self.base.put_flags(tp.flags);
        if tp.controller_type != CONTROLLER_TYPE_GENERATOR {
            return;
        }
        let g = tp.generator();
        self.put_lifetime_automata_count(g.lifetime_automata_count);
        let v = self.rng.borrow_mut().random_sint32_range_uniform(g.range_min, g.range_max);
        self.put_group_capacity(v);
    }
    /// Sets the automata groups, but only for a generator template. The template's group list is replaced with the given groups.
    fn set_automata_groups(&self, groups: &[u32]) {
        let Some(t) = self.base.template.borrow().clone() else { return };
        let tp = template_of(&t);
        if tp.controller_type != CONTROLLER_TYPE_GENERATOR {
            return;
        }
        let ext = tp.generator();
        if std::ptr::eq(ext.groups.as_ptr().cast_const().cast::<u8>(), groups.as_ptr().cast::<u8>()) {
            return;
        }
        let mut g = ext.groups.borrow_mut();
        g.clear();
        g.extend_from_slice(groups);
    }
    fn set_position(&self, position: &[f32; 3]) {
        self.base.set_position(position);
    }
    /// Deactivates the generator. When turning off an initialized generator with a generator template, and the flag for removing automata is set, every automaton is removed and released and the list is cleared. The active count is then set to the list size. Then the base deactivation runs.
    /// Entries are cloned out before each removal, so a removal that re-enters this controller does not conflict with a borrow. A null entry panics. Removing the current entry re-entrantly is not guarded; the walk simply continues.
    fn activate(&self, active: bool) {
        let gen_tpl =
            self.base.template.borrow().as_ref().is_some_and(|t| template_of(t).controller_type == 0x4a16_28c5);
        if self.base.rd(|s| s.initialized) && !active && gen_tpl {
            if self.check_flag(AutomataControllerControllerFlag(256)) {
                let mut i = 0;
                loop {
                    let a = {
                        let l = self.base.automata.borrow();
                        match l.get(i) {
                            Some(a) => a.clone(),
                            None => break,
                        }
                    };
                    let a = a.expect("cSC4AutomataGenerator::Activate: null automaton (the original calls through it)");
                    a.remove(false);
                    // Release: the list's reference goes right after the Remove, as the original.
                    let mine = self.base.automata.borrow_mut().get_mut(i).and_then(|e| match e {
                        Some(x) if same(x, &a) => e.take(),
                        _ => None,
                    });
                    drop(mine);
                    drop(a);
                    i += 1;
                }
                self.base.automata.borrow_mut().clear();
            }
            self.base.put_count(self.base.automata.borrow().len().trunc::<u32>());
        }
        self.base.activate_impl(self, active);
    }
    fn set_lifetime(&self, lifetime: f32) {
        self.base.set_lifetime(lifetime);
    }
    fn get_occupant_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.base.get_occupant_bounding_box(self, out_min, out_max);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.base.get_bounding_box(self, out_min, out_max);
    }
    fn get_lot_facing_point(&self, out_point: &mut [f32; 3]) {
        self.base.get_lot_facing_point(out_point);
    }
    fn is_point_within_radius(&self, point: &[f32; 3], out_distance: Option<&mut f32>) -> bool {
        self.base.is_point_within_radius(self, point, out_distance)
    }
    fn check_time_of_day(&self, start_time: &tControllerTime, delta_time: &tControllerTime) {
        AutomataGenerator::check_time_of_day(self, start_time, delta_time);
    }
    framework::delegate! { to self.base, hooks self;
        fn check_effect_triggers(&self);
        fn notify_source_data_changed(&self);
        fn handle_view_changed(&self) -> bool;
    }
    framework::delegate! { to self.base;
        /// The state tick handler is inherited from the base controller.
        fn handle_state_tick(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, ticks: u32, dt: f32) -> bool;
        fn handle_enter_state(&self, _a0: Option<&Rc<dyn AutomatonInterface>>, _a1: u32) -> bool;
        fn handle_exit_state(&self, _a0: Option<&Rc<dyn AutomatonInterface>>, _a1: u32) -> bool;
        fn handle_remove_automaton(&self, _a0: Option<&Rc<dyn AutomatonInterface>>) -> bool;
    }
    fn get_behavior_template(&self, dist: f32, point: &Vector3) -> Option<Rc<tBehaviorTemplate>> {
        self.base.get_behavior_template(self, dist, point)
    }
    framework::delegate! { to self.base;
        fn is_full(&self) -> bool;
        fn tract_rect(&self) -> &Cell<GridRect<u8>>;
    }
    /// Expired when a lifetime above 0 has elapsed by age. Otherwise, when a lifetime automata count is set, expired once the generated count reaches it.
    fn is_expired(&self) -> bool {
        let lt = self.base.rd(|s| s.lifetime);
        if lt > 0.0f32 && self.base.rd(|s| s.age) >= lt {
            return true;
        }
        let n = self.rd(|s| s.lifetime_automata_count);
        if n == 0 {
            return false;
        }
        self.rd(|s| s.generated) >= n
    }
    /// Always ready to expire.
    fn ready_to_expire(&self) -> bool {
        true
    }
    /// Tickable when flag bit 1 is set.
    fn is_tickable(&self) -> bool {
        self.base.is_tickable(self)
    }
    fn do_animation_tick(&self, dt: f32, ticks: u32, delta: &tControllerTime) {
        self.do_animation_tick_impl(dt, ticks, delta);
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    /// Returns the generator's class identifier.
    fn get_gzclsid(&self) -> i32 {
        CONTROLLER_TYPE_GENERATOR.cast_signed()
    }
    /// Shuts the generator down. The Rc frees the memory.
    fn final_release(&self) {
        self.base.final_release(self);
    }
}

/// `mulss`/`addss`/`subss` with x86's default NaN (0xffc00000) for an invalid operation of two
/// non-NaN operands (0 * inf, inf - inf); `AArch64` would give 0x7fc00000.
fn x86_mul(a: f32, b: f32) -> f32 {
    let r = a * b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}
fn x86_add(a: f32, b: f32) -> f32 {
    let r = a + b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}
fn x86_sub(a: f32, b: f32) -> f32 {
    let r = a - b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}
fn x86_div(a: f32, b: f32) -> f32 {
    let r = a / b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}
fn x86_sqrt(a: f32) -> f32 {
    if a < 0.0 { f32::from_bits(0xffc00000) } else { a.sqrt() }
}

/// `SendControllerMessage` type of every removal (0xea298d50).
pub const MSG_CONTROLLER_REMOVED: u32 = <av_iface::msg::AutomataControllerRemoved as av_iface::msg::MessageId>::ID;
/// Hours per rate step for the generator's animation tick: minute, hour, day, week.
pub const GENERATOR_RATE_SCALES: [u32; 4] = [0x3c888889, 0x3f800000, 0x41c00000, 0x43280000];

/// This exists only in Avenue: the interface lookup that hands out the concrete
/// `AutomataAttractor`, in place of the original's cast after checking the controller type
/// == 0x6a1628ba. It does not exist in the binary.
pub const IID_PORT_AUTOMATA_ATTRACTOR: u32 = 0xffff_0c10;
/// This exists only in Avenue: the interface lookup that hands out the concrete
/// `AutomataControllerManager`, in place of the original's static cast of the city's
/// automata controller manager getter. It does not exist in the binary.
pub const IID_PORT_AUTOMATA_CONTROLLER_MANAGER: u32 = 0xffff_0c11;

impl framework::object::InterfaceId for AutomataAttractor {
    const IID: u32 = IID_PORT_AUTOMATA_ATTRACTOR;
}
framework::role_slot!(AutomataAttractor);
impl framework::object::InterfaceId for AutomataControllerManager {
    const IID: u32 = IID_PORT_AUTOMATA_CONTROLLER_MANAGER;
}
framework::role_slot!(AutomataControllerManager);

/// The attractor behind a controller (the original casts after `GetControllerType()` == 0x6a1628ba).
fn as_attractor(c: &Rc<dyn AutomataControllerInterface>) -> Option<Rc<AutomataAttractor>> {
    AutomataAttractor::concrete(c)
}

/// The concrete manager behind `SL::spCity->GetAutomataControllerManager()` (the controller calls
/// its non-virtual `GetControllerQInfo`).
fn concrete_manager(m: &Rc<dyn AutomataControllerManagerInterface>) -> Rc<AutomataControllerManager> {
    CONTROLLER_MANAGERS.with(|s| s.get(m)).expect("the controller manager is not one this crate created")
}

thread_local! {
    /// The controller managers this crate created, kept typed next to the interface the city publishes.
    static CONTROLLER_MANAGERS: av_iface::concrete_slot::ConcreteSlot<AutomataControllerManager> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

fn city() -> Rc<dyn CityInterface> {
    ctx().city()
}

impl AutomataControllerManager {
    /// Initializes once. Initializes the grid, and obtains the 24-hour clock and the script system from the city if they are not already set. Subscribes to the city notifications, registers the manager as a tickable object with the automata tick manager, and, when the game reports the cheat option, registers the 'controllers' cheat.
    pub fn init(&self) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        self.grid.borrow_mut().init();
        let city = city();
        if self.clock.borrow().is_none() {
            let c = city.get24_hour_clock();
            *self.clock.borrow_mut() = c;
        }
        if self.script_system.borrow().is_none() {
            let s = city.get_automata_script_system();
            *self.script_system.borrow_mut() = s;
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.target2();
            CONTROLLER_MS2_NOTIFICATIONS.add(&*ms2, &t);
        }
        if let Some(atm) = Self::atm() {
            atm.add_tickable_object(Some(&self.target2()), 0xc0);
        }
        if let Some(ccm) = ctx().try_ccm()
            && ctx().sc4().get_debug_functionality_enabled()
        {
            ccm.register_cheat_code(CHEAT_CONTROLLERS.0, CHEAT_CONTROLLERS.1);
            ccm.add_notification(&self.target1(), 0);
        }
        self.put_initialized(true);
        true
    }

    /// The `target2` subobject as a message target (made once).
    fn target2(&self) -> framework::message2::TargetRef {
        self.target2.borrow_mut().get_or_insert_with(|| Rc::new(ControllerTarget2(self.me.clone()))).clone()
    }

    /// The `target1` subobject as a message target (made once).
    fn target1(&self) -> Rc<dyn av_win::rz::MessageTarget> {
        self.target1.borrow_mut().get_or_insert_with(|| Rc::new(ControllerTarget1(self.me.clone()))).clone()
    }

    /// `SL::ATM()`: the AnimationTickManagerInterface service (0x86ad10ec, 0x86ad10ed).
    fn atm() -> Option<Rc<dyn av_iface::AnimationTickManagerInterface>> {
        av_iface::services::ctx().try_animation_tick_manager()
    }

    /// Undoes what init set up. Removes the cheat and notifications, releases the script system and clock, and clears the controller queue info and controllers. Marks the manager uninitialized and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        if let Some(ccm) = ctx().try_ccm() {
            ccm.unregister_cheat_code(CHEAT_CONTROLLERS.0);
            ccm.remove_notification(&self.target1(), 0);
        }
        if let Some(atm) = Self::atm() {
            atm.remove_tickable_object(Some(&self.target2()), 0xc0);
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.target2();
            CONTROLLER_MS2_NOTIFICATIONS.remove(&*ms2, &t);
        }
        *self.script_system.borrow_mut() = None;
        *self.clock.borrow_mut() = None;
        self.clear_controller_q_info();
        self.clear_controllers();
        self.put_initialized(false);
        true
    }

    /// Shuts down, then frees the manager.
    pub fn final_release(&self) {
        self.shutdown();
    }

    /// The removal every Remove* does: SendControllerMessage(0xea298d50, c) (static use), the grid's
    /// `RemoveController`, Shutdown and Release (the list's reference drops).
    fn retire(&self, c: &Rc<dyn AutomataControllerInterface>) {
        self.send_controller_message(MSG_CONTROLLER_REMOVED, Some(c));
        self.grid.borrow_mut().remove_controller(c);
        c.shutdown();
    }

    /// The entry of the occupant: Clear, Release of the occupant, erase.
    fn erase_q_info(&self, k: usize) -> bool {
        let found = self.qinfo.borrow_mut().get_mut(&k).map(|v| (v.occupant.take(), std::mem::take(&mut v.info)));
        let Some((occ, mut info)) = found else { return false };
        info.clear();
        drop(occ);
        self.qinfo.borrow_mut().remove(&k);
        true
    }

    /// Removes the given controller from the first occupant list holding it, matched by identity. That occupant's entry stays even when it becomes empty. A null controller gives false.
    pub fn remove_controller_instance(&self, c: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        let Some(c) = c else { return false };
        for k in self.controller_keys() {
            let hit = {
                let mut m = self.controllers_mut();
                let v = m.get_mut(&k).expect("node");
                v.controllers.iter().position(|x| same(x, c)).map(|i| v.controllers.remove(i))
            };
            if let Some(x) = hit {
                self.retire(&x);
                return true;
            }
        }
        false
    }

    /// Removes the occupant's controllers whose template name matches, retiring each one. When none remain, the occupant's entry is erased and released, then its secondary entry is cleared, released and erased. Always returns false.
    pub fn remove_controller(&self, occ: Option<&Rc<dyn OccupantInterface>>, name: &EngineString) -> bool {
        let k = occupant_key(occ);
        let list = match self.controllers.borrow().get(&k) {
            None => return false,
            Some(v) => v.controllers.clone(),
        };
        for c in &list {
            if c.get_template_name().as_str() == name.as_str() {
                {
                    let mut m = self.controllers_mut();
                    let v = m.get_mut(&k).expect("node");
                    if let Some(i) = v.controllers.iter().position(|x| same(x, c)) {
                        v.controllers.remove(i);
                    }
                }
                self.retire(c);
            }
        }
        if !self.controllers.borrow().get(&k).expect("node").controllers.is_empty() {
            return false;
        }
        let e = self.controllers_mut().remove(&k);
        drop(e);
        self.erase_q_info(k);
        false
    }

    /// Removes the controllers of an occupant that belong to the given occupant group. Controllers with no group are all retired; otherwise only those whose template is in the group's template list are retired, and each one is unlinked. When none remain, the occupant's two bookkeeping entries are cleared or released and the occupant is released. Returns whether any controller was removed.
    pub fn remove_controllers_from_occupant_group(
        &self,
        g: Option<&Rc<OccupantGroupTemplate>>,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let k = occupant_key(occ);
        let list = match self.controllers.borrow().get(&k) {
            None => return false,
            Some(v) => v.controllers.clone(),
        };
        let mut removed = false;
        for c in &list {
            let hit = match g {
                None => true,
                Some(g) => {
                    let t = c.get_template();
                    g.controllers.borrow().iter().any(|x| t.as_ref().is_some_and(|t| same(x, t)))
                }
            };
            if hit {
                self.retire(c);
                let mut m = self.controllers_mut();
                let v = m.get_mut(&k).expect("node");
                if let Some(i) = v.controllers.iter().position(|x| same(x, c)) {
                    v.controllers.remove(i);
                }
                removed = true;
            }
        }
        if !self.controllers.borrow().get(&k).expect("node").controllers.is_empty() {
            return removed;
        }
        self.erase_q_info(k);
        let e = self.controllers_mut().remove(&k);
        drop(e);
        removed
    }

    /// Returns nothing for a null occupant or when the manager is off. Otherwise the vector is zeroed, then each active, not-full attractor on the occupant's tract is considered if the occupant is within its radius and it passes the automata filter. Its strength is computed from the distance. The template lookup is made but unused. The direction from the occupant to the controller's point (lot-facing point if flag 16 is set, else its position) is normalised using the (x, z) length, and the direction times the strength is added to the vector. The strongest |strength| sets the distance, strength and result.
    pub fn get_composite_attraction_effect(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        out: &mut Vector3,
        dist: &mut f32,
        strength: &mut f32,
    ) -> Option<Rc<dyn AutomataControllerInterface>> {
        let occ = occ?;
        if !self.rd(|s| s.enabled) {
            return None;
        }
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        *out = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let tract: Vec<Rc<dyn AutomataControllerInterface>> = self.grid.borrow().get_tract(pos[0], pos[2]).clone();
        let time = self.rd(|s| s.time);
        let mut best = 0.0f32;
        let mut res = None;
        for c in &tract {
            if !c.is_active() || c.is_full() || c.get_controller_type() != CONTROLLER_TYPE_ATTRACTOR.cast_signed() {
                continue;
            }
            let mut d = 0.0f32;
            if !c.is_point_within_radius(&pos, Some(&mut d)) {
                continue;
            }
            let a = as_attractor(c).expect("cSC4AutomataAttractor");
            if !a.test_automata_filter(Some(occ)) {
                continue;
            }
            let s = a.get_current_strength(&time, d);
            let _ = c.get_template();
            let mut p = [0f32; 3];
            if c.check_flag(AutomataControllerControllerFlag(16)) {
                c.get_lot_facing_point(&mut p);
            } else {
                c.get_position(&mut p);
            }
            let dx = x86_sub(p[0], pos[0]);
            let dz = x86_sub(p[2], pos[2]);
            let inv = x86_div(1.0, x86_sqrt(x86_add(x86_add(x86_mul(dx, dx), 0.0), x86_mul(dz, dz))));
            let nx = x86_mul(dx, inv);
            let nz = x86_mul(dz, inv);
            let ny = x86_mul(inv, 0.0);
            out.x = x86_add(x86_mul(nx, s), out.x);
            out.y = x86_add(x86_mul(ny, s), out.y);
            out.z = x86_add(x86_mul(nz, s), out.z);
            let m = if s < 0.0 { -s } else { s };
            if m > best {
                *strength = s;
                *dist = d;
                best = m;
                res = Some(c.clone());
            }
        }
        res
    }

    /// Returns 0 for a null occupant or when the manager is off. Otherwise sums the absolute strength of each active attractor on the occupant's tract that is within radius of the occupant's position, taken at height zero.
    pub fn get_composite_attraction_commotion(&self, n: Option<&Rc<dyn NetworkOccupantInterface>>) -> f32 {
        let Some(n) = n else { return 0.0 };
        if !self.rd(|s| s.enabled) {
            return 0.0;
        }
        let mut pos = [0f32; 3];
        n.as_occupant().expect("AsOccupant (not checked)").get_position(&mut pos);
        pos[1] = 0.0;
        let tract: Vec<Rc<dyn AutomataControllerInterface>> = self.grid.borrow().get_tract(pos[0], pos[2]).clone();
        let time = self.rd(|s| s.time);
        let mut total = 0.0f32;
        for c in &tract {
            if !c.is_active() || c.get_controller_type() != CONTROLLER_TYPE_ATTRACTOR.cast_signed() {
                continue;
            }
            let mut d = 0.0f32;
            if !c.is_point_within_radius(&pos, Some(&mut d)) {
                continue;
            }
            let s = as_attractor(c).expect("cSC4AutomataAttractor").get_current_strength(&time, d);
            total = x86_add(total, if s < 0.0 { -s } else { s });
        }
        total
    }
}

impl AutomataController {
    /// This controller as an `Rc` (the original passes `this`): set by the derived constructors.
    pub fn me_rc(&self) -> Option<Rc<dyn AutomataControllerInterface>> {
        self.me_ctl.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    /// Records the derived object for `me_rc`.
    pub fn set_me(&self, me: &Rc<dyn AutomataControllerInterface>) {
        *self.me_ctl.borrow_mut() = Some(Rc::downgrade(me));
    }

    /// Initialises the controller once. Clears its internal field and takes the city's script system. With flag 32 set, the position is the centre of the occupant's lot bounding rectangle in metres, where each cell is 16 m and the extent includes the last cell. Its height is the terrain altitude when the location is in bounds, else the occupant's height (0 without an occupant). Without a lot, the occupant's position is used. Then activates the controller, checks effect triggers and plays the sound effect. Returns true.
    pub fn init(&self, this: &dyn AutomataControllerInterface) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        self.put_initialized(true);
        self.tract_rect.set(GridRect::<u8>::default());
        let city = city();
        let ss = city.get_automata_script_system();
        *self.script_system.borrow_mut() = ss;
        if this.check_flag(AutomataControllerControllerFlag(32)) {
            let occ = self.occupant.borrow().clone();
            let lot = match (city.get_lot_manager(), occ.as_ref()) {
                (Some(lm), Some(o)) => lm.get_occupant_lot(Some(o)),
                _ => None,
            };
            match (lot, occ.as_ref()) {
                (Some(lot), _) => {
                    let mut r = GridRect::<i32>::default();
                    lot.get_bounding_rect(&mut r);
                    let w = (((r.x2 - r.x1) << 4) + 16).to_f32_lossy();
                    let h = (((r.y2 - r.y1) << 4) + 16).to_f32_lossy();
                    let x = x86_add((r.x1 << 4).to_f32_lossy(), x86_mul(w, 0.5));
                    let z0 = (r.y1 << 4).to_f32_lossy();
                    let z = x86_add(x86_mul(h, 0.5), z0);
                    let mut p = self.rd(|s| s.position);
                    p[0] = x;
                    p[2] = z;
                    p[1] = if city.location_is_in_bounds(x, z) {
                        ctx().terrain().get_altitude(x, z)
                    } else {
                        match occ.as_ref() {
                            None => 0.0,
                            Some(o) => {
                                let mut q = [0f32; 3];
                                o.get_position(&mut q);
                                q[1]
                            }
                        }
                    };
                    self.put_position(p);
                }
                (None, Some(o)) => {
                    let mut p = self.rd(|s| s.position);
                    o.get_position(&mut p);
                    self.put_position(p);
                }
                (None, None) => {}
            }
        }
        self.activate(this, true);
        self.check_effect_triggers(this);
        self.play_sfx(this, true);
        true
    }

    /// Changes the active state only if the controller is initialised and the state actually changes. Sets flag 1 to the new state. When turning on, asks the manager to move this controller, plays the sound effect, refreshes view visibility and resets a stored value to zero. The animating flag (1024) is cleared, and set again when turning on with a template whose animation length is above zero.
    pub fn activate_impl(&self, this: &dyn AutomataControllerInterface, on: bool) {
        if !self.rd(|s| s.initialized) {
            return;
        }
        if this.check_flag(AutomataControllerControllerFlag(1)) == on {
            return;
        }
        this.set_flag(AutomataControllerControllerFlag(1), on);
        let mgr = city().get_automata_controller_manager();
        if on {
            mgr.expect("GetAutomataControllerManager (not checked)").move_controller(self.me_rc().as_ref());
        }
        self.play_sfx(this, on);
        self.handle_view_changed(this);
        self.put_anim_time(0.0);
        this.set_flag(AutomataControllerControllerFlag(1024), false);
        if on
            && let Some(t) = self.template.borrow().as_ref()
            && template_of(t).anim_length > 0.0
        {
            this.set_flag(AutomataControllerControllerFlag(1024), true);
        }
    }

    /// Returns the first behavior of the template whose radius is at least x. A queue behavior (state 4) also requires the occupant's queue point to be found and to lie within that behavior's radius of p, measured as an (x, z) distance. Returns a copy of the behavior.
    pub fn get_behavior_template(
        &self,
        _this: &dyn AutomataControllerInterface,
        x: f32,
        p: &Vector3,
    ) -> Option<Rc<tBehaviorTemplate>> {
        let t = self.template.borrow().clone().expect("tControllerTemplate (not checked)");
        let occ = self.occupant.borrow().clone();
        for b in &template_of(&t).behavior_templates {
            let r = f32::from_bits((b.qword_0 >> 32) as u32);
            if !(r >= x) {
                continue;
            }
            // The table's own template (see tControllerTemplate::f68): the original returns a
            // pointer into the vector, and the automaton's state keeps it.
            if b.qword_0.trunc::<u32>() != 4 {
                return Some(b.clone());
            }
            let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
            let cm = concrete_manager(&m);
            let mut info = cm.get_controller_q_info(occ.as_ref(), true).expect("tControllerQInfo");
            info.init_queue_point(occ.as_ref().expect("InitQueuePoint(null)"));
            if info.point_found != 0 {
                let dx = x86_sub(p.x, info.point[0]);
                let dz = x86_sub(p.z, info.point[2]);
                let d = x86_sqrt(x86_add(x86_add(x86_mul(dx, dx), 0.0), x86_mul(dz, dz)));
                if !(d > r) {
                    return Some(b.clone());
                }
            }
        }
        None
    }

    /// Handles only state 4 (the queue); any other state returns false. Looks up the occupant's queue info and initialises its queue point. If there is no queue point, the automaton is removed without notifying and the result is true. Otherwise the destination is the queue point when there is no leader. With a leader, it is the leader's destination plus the queue direction times the larger of the automaton's radius and 1.0 (a NaN radius gives 1.0). Its height is the road altitude at (x, z) from the traffic network. Sets the destination and returns false. The time step is not used.
    /// The queue point and direction are copied out after the queue entry is initialised, because the table must not stay borrowed across calls (`GetLeader`, `GetDestination`, `GetRadius`) that can re-enter the manager.
    pub fn handle_state_tick(&self, a: Option<&Rc<dyn AutomatonInterface>>, state: u32, _dt: f32) -> bool {
        if state != 4 {
            return false;
        }
        let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
        let occ = self.occupant.borrow().clone();
        let (found, point, dir) = {
            let cm = concrete_manager(&m);
            let mut info = cm.get_controller_q_info(occ.as_ref(), true).expect("tControllerQInfo");
            info.init_queue_point(occ.as_ref().expect("InitQueuePoint(null)"));
            (info.point_found != 0, info.point, info.dir)
        };
        let a = a.expect("cISC4Automaton (not checked in the original)");
        if !found {
            a.remove(false);
            return true;
        }
        let mut pos = [0f32; 3];
        match a.get_leader() {
            None => pos = point,
            Some(leader) => {
                leader.get_destination(&mut pos);
                let r = leader.get_radius();
                // maxss xmm0, [1.0f]: the memory operand unless xmm0 is greater (NaN gives 1.0).
                let r = if r > 1.0 { r } else { 1.0 };
                pos[0] = x86_add(x86_mul(dir[0], r), pos[0]);
                pos[1] = x86_add(x86_mul(dir[1], r), pos[1]);
                pos[2] = x86_add(x86_mul(r, dir[2]), pos[2]);
            }
        }
        let net = city().get_traffic_network().expect("GetTrafficNetwork (not checked in the original)");
        pos[1] = net.get_road_altitude(pos[0], pos[2]);
        a.set_destination(&pos);
        false
    }

    /// Entering state 4 (the queue) adds the automaton to the occupant's queue. Returns false.
    pub fn handle_enter_state(&self, a: Option<&Rc<dyn AutomatonInterface>>, state: u32) -> bool {
        if state != 4 {
            return false;
        }
        let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
        let occ = self.occupant.borrow().clone();
        let cm = concrete_manager(&m);
        if let Some(mut info) = cm.get_controller_q_info(occ.as_ref(), true) {
            info.add_to_queue(a.expect("AddToQueue(null)"));
        }
        false
    }

    /// Exiting state 4 (the queue) removes the automaton from the occupant's queue. Returns false.
    pub fn handle_exit_state(&self, a: Option<&Rc<dyn AutomatonInterface>>, state: u32) -> bool {
        if state != 4 {
            return false;
        }
        let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
        let occ = self.occupant.borrow().clone();
        let cm = concrete_manager(&m);
        if let Some(mut info) = cm.get_controller_q_info(occ.as_ref(), false) {
            // A null automaton has no queue entry, so there is nothing to remove.
            if let Some(a) = a {
                info.remove_from_queue(a);
            }
        }
        false
    }

    /// Removes the automaton from the occupant's queue, then from this controller's own list, removing only the first match, which is released, unlinked and subtracted from the count. Returns true.
    pub fn handle_remove_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
        let occ = self.occupant.borrow().clone();
        let cm = concrete_manager(&m);
        if let Some(mut info) = cm.get_controller_q_info(occ.as_ref(), false) {
            // A null automaton has no queue entry, so there is nothing to remove.
            if let Some(a) = a {
                info.remove_from_queue(a);
            }
        }
        let mut l = self.automata.borrow_mut();
        let i = l.iter().position(|x| match (x, a) {
            (Some(x), Some(a)) => same(x, a),
            (None, None) => true,
            _ => false,
        });
        if let Some(i) = i {
            let e = l.remove(i);
            drop(l);
            drop(e);
            self.put_count(self.rd(|s| s.count).wrapping_sub(1));
        }
        true
    }

    /// Updates whether the controller is visible from the camera. Needs the view utilities and terrain services; without them returns true. Flag 512 forces visibility. Otherwise the bounding box corners are checked against the view frustum, using the terrain altitude when the location is in bounds (else the position's height). The points tried in order are the position, the min corner, (max.x, min.y, min.z), the max corner and (min.x, max.y, max.z). Sets flag 4 to the visibility result and returns true.
    /// Within the manager's update loop the services come from its [`ViewChangedEnv`], fetched once per loop. Otherwise they are fetched here.
    pub fn handle_view_changed(&self, this: &dyn AutomataControllerInterface) -> bool {
        let env = VIEW_CHANGED_ENV.with(|e| e.borrow().clone());
        let env = if let Some(env) = env {
            env
        } else {
            let Some(terrain) = ctx().try_terrain() else { return true };
            Rc::new(ViewChangedEnv { terrain: Some(terrain), vu: ctx().view_utility_statics(), city: city() })
        };
        self.handle_view_changed_in(this, &env)
    }

    /// Runs the view-change check with the services already supplied in [`ViewChangedEnv`].
    fn handle_view_changed_in(&self, this: &dyn AutomataControllerInterface, env: &ViewChangedEnv) -> bool {
        let Some(ter) = env.terrain.as_ref() else { return true };
        let vu = &env.vu;
        let visible = if this.check_flag(AutomataControllerControllerFlag(512)) {
            true
        } else {
            let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
            self.get_bounding_box(this, &mut mn, &mut mx);
            let mut p = [0f32; 3];
            self.get_position(this, &mut p);
            let city = &env.city;
            mn[1] = if city.location_is_in_bounds(mn[0], mn[2]) { ter.get_altitude(mn[0], mn[2]) } else { p[1] };
            mx[1] = if city.location_is_in_bounds(mx[0], mx[2]) { ter.get_altitude(mx[0], mx[2]) } else { p[1] };
            let mut q = [0f32; 3];
            self.get_position(this, &mut q);
            vu.is_point_in_view_frustum(&q)
                || vu.is_point_in_view_frustum(&mn)
                || vu.is_point_in_view_frustum(&[mx[0], mn[1], mn[2]])
                || vu.is_point_in_view_frustum(&mx)
                || vu.is_point_in_view_frustum(&[mn[0], mx[1], mx[2]])
        };
        this.set_flag(AutomataControllerControllerFlag(4), visible);
        true
    }

    /// Returns true if the point lies inside the occupant's bounding box grown by the controller's radius. With flag 4096 set, a point more than 5 above terrain is rejected too. If a distance output is requested, it is the (x, z) length from the point to where the segment from the controller's point (lot-facing point if flag 16 is set, else its position) crosses the box edge. Without a crossing, it is the length to the controller's point itself.
    pub fn is_point_within_radius(
        &self,
        this: &dyn AutomataControllerInterface,
        p: &[f32; 3],
        dist: Option<&mut f32>,
    ) -> bool {
        let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
        self.get_occupant_bounding_box(this, &mut mn, &mut mx);
        let r = this.get_radius();
        if !(p[0] >= x86_sub(mn[0], r))
            || !(p[2] >= x86_sub(mn[2], r))
            || !(x86_add(mx[0], r) >= p[0])
            || !(x86_add(r, mx[2]) >= p[2])
        {
            return false;
        }
        if this.check_flag(AutomataControllerControllerFlag(4096)) {
            let alt = ctx().terrain().get_altitude(p[0], p[2]);
            if p[1] > x86_add(alt, 5.0) {
                return false;
            }
        }
        let Some(dist) = dist else { return true };
        let mut q = [0f32; 3];
        if this.check_flag(AutomataControllerControllerFlag(16)) {
            this.get_lot_facing_point(&mut q);
        } else {
            this.get_position(&mut q);
        }
        let a = [q[0], q[2]];
        let b = [p[0], p[2]];
        let mut hit = [0f32; 2];
        let from = if self.get_bounding_box_intersection(this, &a, &b, Some(&mut hit)) { hit } else { a };
        *dist = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_2d(&from, &b);
        true
    }

    /// Creates a template for an attractor or generator type, with the type, name, radius 0, every day (-1), and a time curve of (0, 1) and (24, 1). Any other type gives no template; the diagnostic message is built and discarded.
    pub fn create_template_instance(name: &EngineString, ty: u32) -> Option<ControllerTemplate> {
        let mut t = match ty {
            CONTROLLER_TYPE_ATTRACTOR => ControllerTemplate::new_attractor(),
            CONTROLLER_TYPE_GENERATOR => ControllerTemplate::new_generator(),
            _ => return None,
        };
        t.class_id = ty;
        t.name.copy_from(name);
        t.controller_type = ty;
        t.radius = 0.0;
        t.day_mask = 0xffff_ffff;
        let pts = [GridPoint { x: 0.0f32, y: 1.0f32 }, GridPoint { x: 24.0, y: 1.0 }];
        t.time_curve.set_response_curve_data(&pts);
        Some(t)
    }
}

impl AutomataAttractor {
    /// Writes the base data, then a version of 1, the curve, and returns true unless the stream reports an error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        self.base.write(s);
        s.set_uint16(1);
        write_response_curve(s, &self.distance_curve.borrow());
        !s.get_error()
    }

    /// Reads the base data, then the version (unused), then the curve, and returns true unless the stream reports an error.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.base.read(s);
        let mut v = 0u16;
        s.get_uint16(&mut v);
        read_response_curve(s, &mut self.distance_curve.borrow_mut());
        !s.get_error()
    }
}

impl AutomataGenerator {
    /// If initialised, runs the base shutdown. Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if !self.base.rd(|s| s.initialized) {
            return true;
        }
        self.base.shutdown(self);
        true
    }

    /// Writes version 4, the base data, then two time fields (hours as a float and day as a signed 16-bit value), then two 32-bit unsigned values.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        self.base.write(s);
        let (a, b) = (self.rd(|s| s.time), self.rd(|s| s.time2));
        s.set_float32(a.hour);
        s.set_sint16(a.day_of_week.cast_signed());
        s.set_float32(b.hour);
        s.set_sint16(b.day_of_week.cast_signed());
        s.set_uint32(self.rd(|s| s.group).cast_unsigned());
        s.set_uint32(self.rd(|s| s.group_generated_count).cast_unsigned());
        !s.get_error()
    }

    /// A version other than 4 fails. Otherwise reads the base data, then the fields in the same order as the write. The version starts at 0 here, so a failed read is rejected.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v != 4 {
            return false;
        }
        self.base.read(s);
        let (mut a, mut b) = (self.rd(|s| s.time), self.rd(|s| s.time2));
        let mut d = a.day_of_week.cast_signed();
        s.get_float32(&mut a.hour);
        s.get_sint16(&mut d);
        a.day_of_week = d.cast_unsigned();
        let mut d2 = b.day_of_week.cast_signed();
        s.get_float32(&mut b.hour);
        s.get_sint16(&mut d2);
        b.day_of_week = d2.cast_unsigned();
        self.put_time(a);
        self.put_time2(b);
        let (mut g, mut c) =
            (self.rd(|s| s.group).cast_unsigned(), self.rd(|s| s.group_generated_count).cast_unsigned());
        s.get_uint32(&mut g);
        s.get_uint32(&mut c);
        self.put_group(g.cast_signed());
        self.put_group_generated_count(c.cast_signed());
        !s.get_error()
    }

    /// Runs the base tick. Stops early when the generator has expired, is animating (flag 1024), is not visible (flag 4), or its layer 7 is hidden. Adds dt to the elapsed time in hours and to the day count. If the elapsed time is still before the end time, nothing more happens. Otherwise, if under capacity (the instance limit when above 1, else the template's limit, where 0 means no limit) and on a day in the template's mask, the time curve at the manager's hour gives r. If |r| > 0 and the template's random chance is at least a uniform draw (drawn before the test), it triggers the generator with the time and r. Then sets the next end time to 0 plus scale / rate, where scale comes from a table indexed by `rate_scale` and is 0 past index 3, and resets the elapsed time to 0.
    pub fn do_animation_tick_impl(&self, ms: f32, ticks: u32, dt: &tControllerTime) {
        self.base.do_animation_tick(self, ms, ticks, dt);
        if AutomataControllerInterface::is_expired(self)
            || AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag(1024))
            || !AutomataControllerInterface::check_flag(self, AutomataControllerControllerFlag(4))
            || !crate::traffic_automata::TrafficAutomataManager::is_layer_visible(7)
        {
            return;
        }
        let mut t = self.rd(|s| s.time);
        t.add_assign(dt.hour);
        let day = (t.day_of_week.cast_signed()).wrapping_add(dt.day_of_week.cast_signed());
        t.day_of_week = day.cast_unsigned();
        self.put_time(t);
        let t2 = self.rd(|s| s.time2);
        if day < t2.day_of_week.cast_signed() || (day == t2.day_of_week.cast_signed() && t2.hour > t.hour) {
            return;
        }
        let tpl = self.base.template.borrow().clone();
        let mut cap = match &tpl {
            None => u32::MAX,
            Some(_) => self.rd(|s| s.group_capacity).cast_unsigned(),
        };
        if cap <= 1 {
            let c = template_of(tpl.as_ref().expect("template")).capacity;
            cap = if c < 1 { u32::MAX } else { c };
        }
        let tpl = tpl.expect("tControllerTemplate (read without a check)");
        let tt = template_of(&tpl);
        if self.base.rd(|s| s.count) < cap {
            let m = city().get_automata_controller_manager().expect("GetAutomataControllerManager");
            let now = m.get_controller_time();
            if (tt.day_mask >> (u32::from(now.day_of_week) & 31)) & 1 != 0 {
                let r = curve_output(&tt.time_curve, now.hour);
                let u = self.rng.borrow_mut().random_double_uniform();
                let a = if r < 0.0 { -r } else { r };
                if a > 0.0 && tt.generator().random_chance >= u.to_f32_lossy() {
                    self.trigger_generator(&now, r);
                }
            }
        }
        let g = tt.generator();
        let step = if g.rate_scale <= 3 {
            x86_div(f32::from_bits(GENERATOR_RATE_SCALES[g.rate_scale as usize]), g.rate)
        } else {
            0.0
        };
        let mut t2 = tControllerTime { hour: 0.0, day_of_week: 0 };
        t2.add_assign(step);
        self.put_time2(t2);
        self.put_time(tControllerTime { hour: 0.0, day_of_week: 0 });
    }
}

#[cfg(test)]
mod tests_attractor;

#[cfg(test)]
mod tests_corrupt_counts;

#[cfg(test)]
mod tests_walk_list;

#[cfg(test)]
mod tests_trigger_generator;

#[cfg(test)]
mod tests_bounding_box_radius;

#[cfg(test)]
mod tests_template_parts;

#[cfg(test)]
mod tests_gzcom_create_controller {
    use super::*;
    use crate::automata_com_director::{AutomataCOMDirector, CLSID_AUTOMATA_ATTRACTOR, CLSID_AUTOMATA_GENERATOR};

    /// Controller instances come from the framework's COM registry: attractor and generator classes are created by class ID, and an unknown class yields none. No hook is installed. Previously only a test hook existed and was never set in the game, so the first city with automata scripts loaded panicked.
    #[test]
    fn create_instance_reaches_the_automata_director_through_gzcom() {
        let fw = av_base::framework::Framework::new();
        assert!(gzcom_create_controller(CLSID_AUTOMATA_ATTRACTOR).is_none(), "no class registered yet");
        {
            let mut com = fw.com();
            let root = com.root_director_mut();
            root.add_class_rc(CLSID_AUTOMATA_ATTRACTOR, AutomataCOMDirector::create_automata_attractor);
            root.add_class_rc(CLSID_AUTOMATA_GENERATOR, AutomataCOMDirector::create_automata_generator);
        }
        let a = gzcom_create_controller(CLSID_AUTOMATA_ATTRACTOR).expect("attractor");
        assert_eq!(a.get_controller_type().cast_unsigned(), CONTROLLER_TYPE_ATTRACTOR);
        let g = gzcom_create_controller(CLSID_AUTOMATA_GENERATOR).expect("generator");
        assert_eq!(g.get_controller_type().cast_unsigned(), CONTROLLER_TYPE_GENERATOR);
        assert!(gzcom_create_controller(0x1234_5678).is_none(), "unknown class: CreateInstance false");
        drop(fw);
    }
}

#[cfg(test)]
mod tests_networks_in_radius;

#[cfg(test)]
mod tests_behavior_template_identity;

#[cfg(test)]
mod tests_null_automaton;

#[cfg(test)]
mod tests_view_changed;

#[cfg(test)]
mod tests_creation_order;

#[cfg(test)]
mod tests_giant_tract_grid;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<ControllerState>();
        ok::<ControllerManagerState>();
        ok::<GeneratorState>();
    };

    #[test]
    fn controller_accessor_round_trip() {
        let c = AutomataController::default();
        c.put_ref_count(c.rd(|s| s.ref_count) + 2);
        c.put_position([1.0, 2.0, 3.0]);
        assert_eq!(c.rd(|s| s.ref_count), 2);
        assert_eq!(c.rd(|s| s.position), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn generator_accessor_round_trip() {
        let g = AutomataGenerator::new();
        g.put_group(3);
        g.put_group_capacity(g.rd(|s| s.group) + 1);
        assert_eq!(g.rd(|s| s.group_capacity), 4);
    }

    #[test]
    fn manager_accessor_round_trip() {
        let m = AutomataControllerManager::new();
        m.put_enabled(false);
        assert!(!m.rd(|s| s.enabled));
        m.put_pending_ticks(2);
        assert_eq!(m.rd(|s| s.pending_ticks), 2);
    }
}
