//! Power line tool. The poles of a drag are chosen by `determine_pole_positions` (one `PoleInfo` per pole, with the line cells between two poles kept in `line_infos`) and made real by `place_poles`. This module implements the placement half. The `NetworkToolInterface` overrides (Init, Shutdown, `GetCostOfSolution`, ...) are handled separately.
//! Occupants are held as `Rc`s, and `add_ref`/`release` are called at the same points as the reference, so each occupant's own reference count stays the same. A release that is intentionally omitted stays omitted.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;

use crate::network_placement_utils::get_0_to_3_direction;
use crate::network_tool::NetworkTool;
use crate::power_line_occupant::{PowerLineOccupant, PowerPoleOccupant, TLineInfo};

/// Cursor id of the power line tool.
pub const CURSOR_ID: u32 = 0xa16f_1463;
/// Base id of the directional cursors.
pub const DIRECTIONAL_CURSOR_BASE: u32 = 0x69e1_3770;
/// Network type of power lines, passed to the base tool constructor.
pub const NETWORK_TYPE_POWER_LINE: u32 = 5;
/// IID of the power pole occupant interface, used to find pole occupants.
pub const IID_POWER_POLE: u32 = 0xa8c8_6142;
/// IID of the power line occupant interface, used to find power line occupants in a cell.
pub const IID_POWER_LINE: u32 = 0xc98f_3b24;
/// Occupant type of network occupants, used when checking whether a cell can take a pole.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// Occupant type that blocks a pole with 2 (`CellIsOKForPlacement`: 662775968).
pub const OCCUPANT_TYPE_BLOCKING: u32 = 0x2781_28a0;
/// Failure reason recorded by `determine_pole_positions`.
pub const FAILURE_ZONED_2: u32 = 0xf000_0012;
pub const FAILURE_ZONED_3: u32 = 0xf000_0013;

/// The exemplar instance for a direction mask.
pub fn power_pole_for_directions_flag(mask: u32) -> u32 {
    THREAD_STATE.with(|tls| tls.s_power_pole_for_directions_flag.borrow().get(mask as usize).copied().unwrap_or(0))
}

/// Sets an entry of sPowerPoleForDirectionsFlag.
pub fn set_power_pole_for_directions_flag(mask: u32, id: u32) {
    THREAD_STATE.with(|tls| {
        if let Some(slot) = tls.s_power_pole_for_directions_flag.borrow_mut().get_mut(mask as usize) {
            *slot = id;
        }
    });
}

/// Connection to another pole: that pole's index in the pole vector, and the index of the line cells between them (-1 when there are none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub pole: i32,
    pub lines: i32,
}

/// Intersection of a drag with a power line: the two poles of the crossed line (connected poles, reference-counted with `add_ref`) and two flags (`0x0101` when built).
#[derive(Clone, Default)]
pub struct IntersectionInfo {
    pub a: Option<Rc<dyn PowerPoleOccupantInterface>>,
    pub b: Option<Rc<dyn PowerPoleOccupantInterface>>,
    pub keep_a: u8,
    pub keep_b: u8,
}

impl IntersectionInfo {
    /// `memset(&info, 0, 16); info.flags = 0x0101` (the reset `DeterminePolePositions` repeats).
    pub fn reset() -> Self {
        Self { a: None, b: None, keep_a: 1, keep_b: 1 }
    }
}

/// A planned pole of a drag (0x50 bytes).
#[derive(Default)]
pub struct PoleInfo {
    /// Its position in the pole vector.
    pub index: i32,
    /// The cell.
    pub x: u32,
    pub z: u32,
    /// The dragged cell it stands on.
    pub cell: i32,
    /// The power pole occupant, an `PowerPoleOccupant`.
    pub pole: Option<Rc<PowerPoleOccupant>>,
    /// Whether the occupant is new (1) or was found in the cell (0).
    pub created: u8,
    /// The direction mask of its connections.
    pub directions: u8,
    /// A list of `ConnectionInfo`.
    pub connections: Vec<ConnectionInfo>,
    /// An `IntersectionInfo`.
    pub intersection: IntersectionInfo,
}

/// Line cell as planned by `determine_pole_positions`: the cell, the line occupant (null until `place_poles` creates it), and whether this is the primary cell. The crate's [`TLineInfo`] holds a non-null line; `place_poles` converts when it hands the vector to the pole occupant's `add_connection`.
#[derive(Clone)]
pub struct LineInfo {
    pub x: u32,
    pub z: u32,
    pub line: Option<Rc<PowerLineOccupant>>,
    pub primary: u8,
}

/// Plain-data part of the power line tool: init flag, drag counters, cost and geometry configuration, and the cell groups the placing step joins. It holds no handles, so it is `Send + Sync`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerLineToolState {
    /// 1 once `init` has run.
    pub inited: u8,
    /// The line cells of the drag.
    pub line_cell_count: i32,
    /// The number of poles.
    pub pole_count: i32,
    /// Groups of dragged cells whose poles the placing step joins.
    pub cell_groups: Vec<Vec<i32>>,
    /// The pole spacing in steps.
    pub pole_spacing: u32,
    /// The height of the wire over the pole position.
    pub wire_height: f32,
    /// The cost of one pole.
    pub pole_cost: u32,
    /// The cost of one line cell, as `f32` bits.
    pub line_cell_cost_bits: u32,
}

/// The power line tool: the network tool base (`NetworkTool`) and the members that follow it.
pub struct PowerLineTool {
    /// Self handle: `me_rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The network tool, an `NetworkTool`.
    pub base: NetworkTool,
    /// A list of `PoleInfo`.
    pub poles: RefCell<Vec<PoleInfo>>,
    /// Line cells between poles, one vector per pole.
    pub line_infos: RefCell<Vec<Vec<LineInfo>>>,
    /// The plain-data counters, configuration and cell groups.
    pub st: RefCell<PowerLineToolState>,
    /// A list of `PowerPoleOccupant`: the poles for the new preview.
    pub new_preview_poles: RefCell<Vec<Rc<PowerPoleOccupant>>>,
    /// A list of `PowerPoleOccupant`: the existing poles used by the preview.
    pub old_preview_poles: RefCell<Vec<Rc<PowerPoleOccupant>>>,
    /// A list of `IntersectionInfo` that is only appended to.
    pub preview_intersections: RefCell<Vec<IntersectionInfo>>,
}

fn same_obj<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
}

// Callers compare `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn same_opt<A: ?Sized>(a: &Option<Rc<A>>, b: &Option<Rc<A>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_obj(a, b),
        _ => false,
    }
}

/// The original casts the PowerPoleOccupantInterface* to PowerPoleOccupant*; the port asks the
/// class's concrete face (its class IID 0x09c05c6a).
fn concrete_pole(p: &Rc<dyn PowerPoleOccupantInterface>) -> Rc<PowerPoleOccupant> {
    PowerPoleOccupant::concrete(p).expect("cISC4PowerPoleOccupant is a cSC4PowerPoleOccupant")
}

/// Two distinct elements of a slice, mutably.
fn two_mut<T>(v: &mut [T], i: usize, j: usize) -> (&mut T, &mut T) {
    assert_ne!(i, j);
    if i < j {
        let (a, b) = v.split_at_mut(j);
        (&mut a[i], &mut b[0])
    } else {
        let (a, b) = v.split_at_mut(i);
        (&mut b[0], &mut a[j])
    }
}

/// The hooks that the base network tool's own code calls through this tool: `do_network_specific_placement`, which `place_network` calls first and returns on when it yields true, so the base's tunnel, bridge and solve passes never run for a power line; and `clear_cell_previews`, which `place_all_segments` calls. The rest are the base's [`NetworkToolHooks`] defaults. The other overrides (Init, Shutdown, `update_on_zone_change`, `get_cost_of_solution`, ...) are reached through the tool's own `NetworkToolInterface` implementation.
pub struct PowerLineToolHooks {
    tool: Weak<PowerLineTool>,
}

impl crate::network_tool::NetworkToolHooks for PowerLineToolHooks {
    fn do_network_specific_placement(&self, tool: &NetworkTool, a: bool, b: bool) -> bool {
        match self.tool.upgrade() {
            Some(t) => t.do_network_specific_placement(a, b),
            None => tool.do_network_specific_placement(a, b),
        }
    }
    fn clear_cell_previews(&self, tool: &NetworkTool) {
        match self.tool.upgrade() {
            Some(t) => t.clear_cell_previews(),
            None => tool.clear_cell_previews(),
        }
    }
}

impl PowerLineTool {
    /// Creates the tool for power lines (network type 5). The base network tool is built for that type, and the tool is its own COM identity. The pole and line vectors, the three lists and the cell groups start empty, and the counters start at zero.
    pub fn new() -> Rc<Self> {
        let base = NetworkTool::new(NETWORK_TYPE_POWER_LINE);
        let rc = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base,
            poles: RefCell::new(Vec::new()),
            line_infos: RefCell::new(Vec::new()),
            st: RefCell::new(PowerLineToolState::default()),
            new_preview_poles: RefCell::new(Vec::new()),
            old_preview_poles: RefCell::new(Vec::new()),
            preview_intersections: RefCell::new(Vec::new()),
        });
        rc.base.set_com_identity(&rc);
        // The vtable store of the constructor (`_ZTV17PowerLineTool`): the base's bodies reach
        // the overridden slots through `this`.
        rc.base.set_hooks(Rc::new(PowerLineToolHooks { tool: Rc::downgrade(&rc) }));
        rc
    }

    /// The `Rc` of this tool.
    pub fn me_rc(&self) -> Option<Rc<Self>> {
        self.me.upgrade()
    }

    /// Cursor id of the power line tool.
    pub fn cursor_id(&self) -> u32 {
        CURSOR_ID
    }

    /// Base id of the directional cursors.
    pub fn directional_cursor_base(&self) -> u32 {
        DIRECTIONAL_CURSOR_BASE
    }

    /// Connects two poles with `lines` line cells. Each pole gets a connection to the other, and both direction masks get the same bit, `1 << Get0To3Direction(a, b)` (not the opposite bit for `b`).
    pub fn add_connection(a: &mut PoleInfo, b: &mut PoleInfo, lines: i32) {
        a.connections.push(ConnectionInfo { pole: b.index, lines });
        b.connections.push(ConnectionInfo { pole: a.index, lines });
        let d = get_0_to_3_direction(a.x, a.z, b.x, b.z);
        let bit = 1u32.wrapping_shl(d);
        a.directions = (u32::from(a.directions) | bit).trunc::<u8>();
        b.directions = (u32::from(b.directions) | bit).trunc::<u8>();
    }

    /// Stores exemplar `b` at index `a` of the direction table. An index past the table's 16 entries is ignored.
    pub fn add_power_pole_info(a: &EngineString, b: &EngineString) {
        let i = convert_to_uint_ptr_a(a.as_str());
        let v = convert_to_uint_ptr_a(b.as_str());
        set_power_pole_for_directions_flag(i, v);
    }

    /// Places the pole at the centre of the cell, using the cell width. Its height is the water level over water. Otherwise it is the highest of the four cell corner altitudes (starting from the most negative float), plus 0.5.
    pub fn compute_pole_position(&self, x: i32, z: i32, out: &mut [f32; 3]) {
        let t = self.base.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terrain)");
        let w = t.cell_width();
        let half = 0.5f32 * w;
        out[0] = x.to_f32_lossy() * w + half;
        out[2] = z.to_f32_lossy() * w + half;
        let y = if t.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) {
            t.get_water_level_xz(out[0], out[2])
        } else {
            let mut c = [0f32; 4];
            t.get_cell_corner_altitudes(x.cast_unsigned(), z.cast_unsigned(), &mut c);
            let mut m = -f32::MAX;
            for v in c {
                m = if v > m { v } else { m };
            }
            m
        };
        out[1] = y + 0.5f32;
    }

    /// The cell's occupants (`GetOccupantsByStandardCityCells`, slot 41, no filter, all types).
    fn occupants_in_cell(om: &dyn OccupantManagerInterface, x: i32, z: i32) -> Vec<Rc<dyn OccupantInterface>> {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let p = [x, z];
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&p), Some(&p), None, u32::MAX);
        list
    }

    /// Static. Looks at the cell's occupants and returns the last pole whose position falls in the cell. The other occupants are released, and so is each occupant of the list. Returns `None` when the cell has no pole.
    pub fn find_pole_occupant(x: i32, z: i32) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
        let om = ctx().occupant_manager();
        let list = Self::occupants_in_cell(&*om, x, z);
        let mut found = None;
        for occ in &list {
            if let Some(pole) = occ.as_power_pole_occupant() {
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let (mut cx, mut cz) = (0i32, 0i32);
                om.position_to_standard_city_cell(pos[0], pos[2], &mut cx, &mut cz);
                if cx == x && cz == z {
                    found = Some(pole);
                }
            }
        }
        found
    }

    /// Gives the pole of the cell the exemplar of its mask or-ed with the pole's own mask. The pole is set as the default exemplar and created with 0. If the cell has no pole, a new pole occupant is created (taking an `add_ref`, created with 1) and initialised with the exemplar of the info's mask. The mask is stored, then the position is set by `compute_pole_position`, and the preview flag is set to `!building`.
    pub fn create_power_pole(&self, info: &mut PoleInfo) {
        let dirs = u32::from(info.directions);
        let mut mask = dirs;
        let found = Self::find_pole_occupant(info.x.cast_signed(), info.z.cast_signed());
        if let Some(found) = found.as_ref() {
            let pole = concrete_pole(found);
            info.pole = Some(pole.clone());
            mask |= pole.st.borrow().night_model_flag_100.cast_unsigned();
            if let Some(ex) = self.base.get_occupant_exemplar(power_pole_for_directions_flag(mask & 0xF), 0) {
                pole.set_default_exemplar(Some(&ex));
                info.created = 0;
                framework::refcount::release(ex.as_ref()); // Releases the reference that `create_power_pole` took.
            }
        } else {
            let pole = PowerPoleOccupant::new();
            info.pole = Some(pole.clone());
            info.created = 1;
            if let Some(ex) = self.base.get_occupant_exemplar(power_pole_for_directions_flag(dirs), 0) {
                pole.init_with(Some(&ex), dirs.cast_signed());
                framework::refcount::release(ex.as_ref()); // Releases the reference that `create_power_pole` took.
            }
        }
        let pole = info.pole.clone().expect("+0x10 pole");
        pole.st.borrow_mut().night_model_flag_100 = mask.cast_signed();
        let mut pos = [0f32; 3];
        self.compute_pole_position(info.x.cast_signed(), info.z.cast_signed(), &mut pos);
        OccupantInterface::set_position(&*pole, &pos);
        PowerPoleOccupantInterface::set_preview(&*pole, self.base.building() == 0);
    }

    /// Appends the pole of dragged cell `cell`. Its index is the current count, it has no occupant, its mask is 0, and the intersection is copied. With `connect`, it is joined to the previous pole through the line cells `lines`.
    pub fn place_pole(&self, cell: i32, connect: bool, lines: i32, isect: &IntersectionInfo) {
        let c = self.base.dragged_cells.borrow()[cell.wrap::<usize>()];
        let mut poles = self.poles.borrow_mut();
        let index = poles.len().trunc::<i32>();
        poles.push(PoleInfo {
            index,
            x: c.x,
            z: c.y,
            cell,
            pole: None,
            created: 0,
            directions: 0,
            connections: Vec::new(),
            intersection: isect.clone(),
        });
        if connect && index != 0 {
            let (a, b) = two_mut(&mut poles, index.wrap::<usize>() - 1, index.wrap::<usize>());
            Self::add_connection(a, b, lines);
        }
    }

    /// Returns the last power line among the cell's occupants, found by its interface id.
    pub fn cell_is_occupied_by_power_line(&self, x: u32, z: u32) -> Option<Rc<dyn PowerLineOccupantInterface>> {
        let om = ctx().occupant_manager();
        let list = Self::occupants_in_cell(&*om, x.cast_signed(), z.cast_signed());
        list.iter().rev().find_map(|occ| occ.as_power_line_occupant())
    }

    /// True when a pole info has the same two poles and flags as `isect`.
    pub fn intersection_is_in_list(&self, isect: &IntersectionInfo) -> bool {
        self.poles.borrow().iter().any(|p| {
            same_opt(&p.intersection.a, &isect.a)
                && same_opt(&p.intersection.b, &isect.b)
                && p.intersection.keep_a == isect.keep_a
                && p.intersection.keep_b == isect.keep_b
        })
    }

    /// Releases the intersection poles of every pole info, then empties the vector. The pole occupants are not released here.
    pub fn release_pole_infos(&self) {
        let mut poles = self.poles.borrow_mut();
        for p in poles.iter_mut() {
            drop(p.intersection.a.take());
            drop(p.intersection.b.take());
        }
        poles.clear();
    }

    /// Within the straight steps, returns the step's first cell. Otherwise, on a diagonal (|dx| == |dz|) through anchor point `anchor`, returns the first cell of the step, or -1. If `anchor` is out of range, (0, 0) is used instead of reading past the end of the anchor vector.
    pub fn get_primary_cell(&self, step: i32, anchor: i32) -> i32 {
        let st = self.base.dragged_steps.borrow()[step.wrap::<usize>()];
        let first = st.first.cast_signed();
        let last = st.last.cast_signed();
        let straight = self.base.straight_step_count();
        if straight != 0 && straight > step {
            return first;
        }
        if first > last {
            return -1;
        }
        let a = self.base.anchor_points.borrow().get(anchor.wrap::<usize>()).copied().unwrap_or_default();
        let cells = self.base.dragged_cells.borrow();
        let mut c = first;
        loop {
            let cell = cells[c.wrap::<usize>()];
            let dx = (a.x.cast_signed()).wrapping_sub(cell.x.cast_signed());
            let dz = (a.y.cast_signed()).wrapping_sub(cell.y.cast_signed());
            let adx = if dx > 0 { dx } else { dx.wrapping_neg() };
            let adz = if dz > 0 { dz } else { dz.wrapping_neg() };
            if adx == adz {
                return c;
            }
            c += 1;
            if c > last {
                return -1;
            }
        }
    }

    /// True when a pole info shares the pole's x or its z coordinate.
    pub fn pole_is_in_list(&self, pole: Option<&Rc<dyn PowerPoleOccupantInterface>>) -> bool {
        let Some(pole) = pole else { return false };
        let (mut x, mut z) = (0i32, 0i32);
        pole.get_cell(&mut x, &mut z);
        self.poles.borrow().iter().any(|p| p.x == x.cast_unsigned() || p.z == z.cast_unsigned())
    }

    /// Returns 1 when the cell is zoned (zone type neither 0 nor 15) and the second zone lookup does not return 14. That lookup uses z for both coordinates. Otherwise, the cell's occupants are checked: a network occupant (of the network occupant type) without IID 0x4a10afc2 gives 3, and an occupant of type 0x278128a0 gives 2 (the last such occupant wins). If neither applies, it returns 2 when the cell has a lot, else 0.
    pub fn cell_is_ok_for_placement(&self, x: i32, z: i32) -> i32 {
        let zm = ctx().zone_manager();
        if zm.get_zone_type(x, z) != 0 && zm.get_zone_type(x, z) != 15 && zm.get_zone_type(z, z) != 14 {
            return 1;
        }
        let om = self.base.occupant_manager.borrow().clone().expect("+0x88 cISC4OccupantManager");
        let list = Self::occupants_in_cell(&*om, x, z);
        let mut r = 0;
        for occ in &list {
            let t = occ.get_type();
            if t == OCCUPANT_TYPE_NETWORK {
                if occ.as_underground_occupant().is_none() {
                    r = 3;
                }
            } else if t == OCCUPANT_TYPE_BLOCKING {
                r = 2;
            }
        }
        if r != 0 {
            return r;
        }
        let lm = ctx().lot_manager();
        if lm.get_lot(x, z, false).is_some() { 2 } else { 0 }
    }

    /// The renderer's PickTerrain(float const*, float const*, float*, bool, bool) (`SL::spRenderer`,
    /// slot 60).
    fn pick_terrain(origin: &[f32; 3], dir: &[f32; 3], hit: &mut [f32; 3]) -> bool {
        let r = ctx().renderer();
        r.pick_terrain(origin, dir, hit, false, false)
    }

    /// Walks the dragged cells of the valid steps and decides where poles go (`place_pole`). It keeps the cells between two poles as line infos, one vector per pole. A pole goes on an anchor point (in order), on the last cell of the drag, or on the primary cell of a step (`get_primary_cell`) once enough steps have passed since the last pole. It also goes on an existing pole at a primary cell, where the wire from the last pole would hit the terrain (`pick_terrain`), and before a blocked cell (`cell_is_ok_for_placement` returns 1). Crossing a power line keeps its two poles as the intersection of the next pole. Sets two result fields and `valid_step_count` (the step after the last pole).
    pub fn determine_pole_positions(&self) {
        let b = &self.base;
        // -0x80: the position of the last pole (wire height); -0xb0: the line cells.
        let mut prev = [0f32; 3];
        let mut lines: Vec<LineInfo> = Vec::new();
        let anchor_count = b.anchor_points.borrow().len().trunc::<i32>();
        self.st.borrow_mut().line_cell_count = 0;
        // -0x100: the flags of the first one are left uninitialized by the original (0 here;
        // they only matter next to non-null poles, which always come with 0x0101).
        let mut isect = IntersectionInfo::default();
        self.release_pole_infos();
        self.line_infos.borrow_mut().clear();
        let straight = b.straight_step_count();
        let valid = b.valid_step_count();
        // -0xdc: the first cell of the step after the straight ones on the first anchor's row or
        // column (its first cell when there is no anchor).
        let mut first_cell: i32 = -1;
        if straight > 0 && straight < valid {
            let st = b.dragged_steps.borrow()[straight.wrap::<usize>()];
            let mut i = i64::from(st.first.cast_signed());
            if (i.trunc::<u32>()) <= st.last {
                let anchors = b.anchor_points.borrow();
                let cells = b.dragged_cells.borrow();
                loop {
                    if anchors.is_empty() {
                        first_cell = i.trunc::<i32>();
                        break;
                    }
                    let c = cells[i.wrap::<usize>()];
                    if c.x == anchors[0].x || c.y == anchors[0].y {
                        first_cell = i.trunc::<i32>();
                        break;
                    }
                    i += 1;
                    if st.last < i.trunc::<u32>() {
                        break;
                    }
                }
            }
        }

        let result_step: i32 = if valid > 0 {
            let mut anchor_idx: i32 = 0; // -0x68 the next anchor point
            let mut candidate: i32 = -1; // -0x38 the candidate cell
            let mut do_place: u8 = 0; // -0x2c low byte: place here
            let mut last_pole_step: i32 = -1; // -0x64 the step of the last pole
            let mut pole_placed: u8 = 0; // -0x44 a pole was placed (connect the next one)
            let mut poles_since_reset: i32 = 0; // -0x48 poles since the last reset
            let mut last_step: i32 = 0; // -0x30
            let mut s: i64 = 0;
            loop {
                let st = b.dragged_steps.borrow()[s.wrap::<usize>()];
                let first = st.first.cast_signed();
                let last = st.last.cast_signed();
                let primary_cell = self.get_primary_cell(s.trunc::<i32>(), anchor_idx);
                if first <= last {
                    let mut j: i64 = 0;
                    loop {
                        let i = (first.cast_unsigned()).wrapping_add(j.trunc::<u32>());
                        let c = b.dragged_cells.borrow()[(i64::from(first) + j).wrap::<usize>()];
                        let (x, z) = (c.x, c.y);
                        let ok = self.cell_is_ok_for_placement(x.cast_signed(), z.cast_signed());
                        let is_primary = (first.cast_unsigned())
                            .wrapping_sub(primary_cell.cast_unsigned())
                            .wrapping_add(j.trunc::<u32>())
                            == 0;
                        let mut is_anchor = i == first_cell.cast_unsigned();
                        let mut r8: u8 = if is_anchor { 1 } else { do_place };
                        if is_anchor {
                            first_cell = -1;
                        }
                        if anchor_idx < anchor_count {
                            let a = b.anchor_points.borrow()[anchor_idx.wrap::<usize>()];
                            let at_end = (last.wrapping_sub(first)).cast_unsigned() == j.trunc::<u32>()
                                && s.cast_unsigned()
                                    == u64::from((b.valid_step_count().wrapping_sub(1)).cast_unsigned());
                            if (a.x == x && a.y == z) || at_end {
                                anchor_idx += 1;
                                is_anchor = true;
                                r8 = 1;
                            }
                        }
                        if is_primary
                            && (pole_placed & 1) != 0
                            && last_pole_step >= 0
                            && (s.trunc::<u32>()).wrapping_sub(last_pole_step.cast_unsigned())
                                >= self.st.borrow().pole_spacing
                        {
                            is_anchor = true;
                            r8 = 1;
                        }
                        // The cell's branch continues either at a pole at this index, or at a line cell (with the flag to keep).
                        let mut place_here = false;
                        let mut line_cell: Option<u8> = None;
                        if ok == 1 {
                            if poles_since_reset == 1 && candidate == -1 {
                                let mut poles = self.poles.borrow_mut();
                                do_place = 1;
                                pole_placed = 0;
                                if let Some(lp) = poles.last()
                                    && lp.connections.is_empty()
                                {
                                    // Popped without releasing its intersection.
                                    poles.pop();
                                }
                                candidate = -1;
                                poles_since_reset = 0;
                            } else {
                                let old17 = pole_placed;
                                pole_placed = 0;
                                do_place = 1;
                                if old17 & 1 != 0 && candidate > 0 {
                                    let n = self.line_infos.borrow().len().trunc::<i32>();
                                    self.place_pole(candidate, true, n, &isect);
                                    self.line_infos.borrow_mut().push(lines.clone());
                                    lines.clear();
                                    isect = IntersectionInfo::reset();
                                    pole_placed = 0;
                                    candidate = -1;
                                    last_pole_step = s.trunc::<i32>();
                                    poles_since_reset = 0;
                                }
                            }
                        } else if ok == 0 {
                            do_place = r8;
                            b.store_failure_reason(0);
                            let mut d: u8;
                            if Self::find_pole_occupant(x.cast_signed(), z.cast_signed()).is_some() {
                                if is_primary {
                                    place_here = true;
                                }
                                // Not primary: the original keeps the reference (no Release).
                                d = r8;
                            } else {
                                if let Some(line) = self.cell_is_occupied_by_power_line(x, z) {
                                    let (mut pa, mut pb) = (None, None);
                                    let mut flag = false;
                                    line.get_connected_poles(&mut pa, &mut pb, &mut flag);
                                    isect = IntersectionInfo { a: pa.clone(), b: pb.clone(), keep_a: 1, keep_b: 1 };
                                    let (mut ax, mut az, mut bx, mut bz) = (0i32, 0i32, 0i32, 0i32);
                                    // A line whose end poles are missing (orphaned) has no intersection.
                                    let both_poles = if let (Some(pa_), Some(pb_)) = (pa.as_ref(), pb.as_ref()) {
                                        pa_.get_cell(&mut ax, &mut az);
                                        pb_.get_cell(&mut bx, &mut bz);
                                        true
                                    } else {
                                        false
                                    };
                                    let (dx, dz) = if ax >= bx {
                                        (bx.wrapping_sub(ax), bz.wrapping_sub(az))
                                    } else {
                                        (ax.wrapping_sub(bx), az.wrapping_sub(bz))
                                    };
                                    let sx = if dx == 0 { 0 } else { dx.wrapping_div(dx.wrapping_abs()) };
                                    let sz = if dz == 0 { 0 } else { dz.wrapping_div(dz.wrapping_abs()) };
                                    let keep;
                                    if !both_poles || s >= i64::from(b.straight_step_count()) || (sx != 0 && sz != 0) {
                                        keep = false;
                                    } else if self.intersection_is_in_list(&isect) || self.pole_is_in_list(pa.as_ref())
                                    {
                                        do_place = 1;
                                        if is_anchor {
                                            keep = true;
                                        } else {
                                            do_place = 0;
                                            keep = false;
                                        }
                                    } else {
                                        let in_b = self.pole_is_in_list(pb.as_ref());
                                        do_place = 1;
                                        if in_b && !is_anchor {
                                            do_place = 0;
                                            keep = false;
                                        } else {
                                            keep = true;
                                        }
                                    }
                                    if !keep {
                                        let _ = &pa;
                                        let _ = &pb;
                                        isect = IntersectionInfo::reset();
                                    }
                                }
                                d = do_place;
                                let valid_now = b.valid_step_count();
                                if is_primary && (d & 1) == 0 && valid_now > 0 {
                                    let end = b.dragged_steps.borrow()[(valid_now - 1).wrap::<usize>()].last;
                                    if (primary_cell.cast_unsigned()) < end && !self.poles.borrow().is_empty() {
                                        let mut pos = [0f32; 3];
                                        let next = b.dragged_cells.borrow()[(i64::from(first) + j + 1).wrap::<usize>()];
                                        self.compute_pole_position(
                                            next.x.cast_signed(),
                                            next.y.cast_signed(),
                                            &mut pos,
                                        );
                                        pos[1] += self.st.borrow().wire_height;
                                        let dx = pos[0] - prev[0];
                                        let dy = pos[1] - prev[1];
                                        let dz = pos[2] - prev[2];
                                        let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
                                        // Coincident points have no direction to test.
                                        let inv = if len > 0.0 { 1.0f32 / len } else { 0.0 };
                                        let dir = [dx * inv, dy * inv, inv * dz];
                                        let mut hit = [0f32; 3];
                                        if len > 0.0 && Self::pick_terrain(&prev, &dir, &mut hit) {
                                            let hx = hit[0] - prev[0];
                                            let hz = hit[2] - prev[2];
                                            let hy = hit[1] - prev[1];
                                            let dist = (hz * hz + (hy * hy + hx * hx)).sqrt();
                                            if len >= dist {
                                                d = 1;
                                            }
                                        }
                                    }
                                }
                            }
                            if !place_here {
                                if d & 1 != 0 {
                                    place_here = true;
                                } else {
                                    candidate = i.cast_signed();
                                    last_step = s.trunc::<i32>();
                                    line_cell = Some(0);
                                }
                            }
                        } else {
                            let cond = (pole_placed & 1) == 0 || last_pole_step < 0;
                            if cond && !is_anchor {
                                line_cell = Some(r8);
                            } else {
                                let mut to_acd8 = true;
                                if ok == 3 {
                                    b.store_failure_reason(FAILURE_ZONED_3);
                                    to_acd8 = is_anchor;
                                } else if ok == 2 {
                                    b.store_failure_reason(FAILURE_ZONED_2);
                                } else {
                                    to_acd8 = is_anchor;
                                }
                                if to_acd8 {
                                    do_place = r8;
                                    if poles_since_reset == 1 && candidate == -1 {
                                        poles_since_reset = 0;
                                        let mut poles = self.poles.borrow_mut();
                                        let empty_last = poles.last().is_some_and(|p| p.connections.is_empty());
                                        if empty_last {
                                            let lp = poles.last_mut().expect("last pole");
                                            let _ = &lp.intersection.a;
                                            let _ = &lp.intersection.b;
                                            poles.pop();
                                        }
                                    }
                                    candidate = -1;
                                } else {
                                    line_cell = Some(r8);
                                }
                            }
                        }
                        if let Some(f) = line_cell {
                            do_place = f;
                            let valid_now = b.valid_step_count();
                            let end = if valid_now > 0 {
                                b.dragged_steps.borrow()[(valid_now - 1).wrap::<usize>()].last
                            } else {
                                0
                            };
                            if end > i {
                                lines.push(LineInfo { x, z, line: None, primary: u8::from(is_primary) });
                                self.st.borrow_mut().line_cell_count += 1;
                            }
                        }
                        if place_here {
                            let n = self.line_infos.borrow().len().trunc::<i32>();
                            self.place_pole(i.cast_signed(), (pole_placed & 1) != 0, n, &isect);
                            self.line_infos.borrow_mut().push(lines.clone());
                            lines.clear();
                            isect = IntersectionInfo::reset();
                            self.compute_pole_position(x.cast_signed(), z.cast_signed(), &mut prev);
                            poles_since_reset += 1;
                            prev[1] += self.st.borrow().wire_height;
                            pole_placed = 1;
                            candidate = -1;
                            do_place = 0;
                            last_pole_step = s.trunc::<i32>();
                            last_step = s.trunc::<i32>();
                        }
                        if i64::from(first) + j >= i64::from(last) {
                            break;
                        }
                        j += 1;
                    }
                }
                s += 1;
                if s >= i64::from(b.valid_step_count()) {
                    break;
                }
            }
            if poles_since_reset == 1 {
                let mut poles = self.poles.borrow_mut();
                let empty_last = poles.last().is_some_and(|p| p.connections.is_empty());
                if empty_last {
                    let lp = poles.last_mut().expect("last pole");
                    let _ = &lp.intersection.a;
                    let _ = &lp.intersection.b;
                    poles.pop();
                }
            }
            last_step
        } else {
            0
        };
        b.store_valid_step_count(result_step + 1);
        {
            let v = self.poles.borrow().len().trunc::<i32>();
            self.st.borrow_mut().pole_count = v;
        }
    }

    /// Draws a network line between two points. This tool does not override the base's version.
    pub fn draw_network_line(&self, p1: &mut GridPoint<u32>, p2: &mut GridPoint<u32>, b: bool, t: u32) -> bool {
        self.base.hooks().draw_network_line(&self.base, p1, p2, b, t)
    }

    /// The line infos of a connection as the crate's `TLineInfo` (all lines made by then).
    fn t_line_infos(v: &[LineInfo]) -> Vec<TLineInfo> {
        v.iter()
            .map(|li| TLineInfo {
                f0: [li.x, li.z],
                line: li.line.clone().expect("line occupant made by PlacePoles"),
                f10: [u32::from(li.primary), 0],
            })
            .collect()
    }

    /// Joins the poles of each cell group, one cell apart, with `add_connection` and no lines. Each pair is joined twice, as is kept here. Then empties the groups and makes the occupants with `create_power_pole`. For each pole, the two poles of a crossed line stop drawing (preview) or lose their wire (building). The flagged ones are kept to be joined to this pole at the end. In preview both stay in the kept list, otherwise they are released. When building, each connection not yet on the occupant creates the missing line occupants and joins both poles (the lines go to the pole of the lower cell). Then the lines of connections with an index above 0 are released. A new pole is inserted into the occupants. In preview it is highlighted (`set_highlight(3, false)`) and kept in a list, either the new-pole list or the other one. When building, all power line occupants are inserted. Then the pole is released. Last, the kept intersections are joined (preview). With `redo`, the drag is redrawn between them and placed again.
    pub fn place_poles(&self, redo: bool) {
        let building = self.base.building() != 0;
        // l184: the (crossed pole, new pole) pairs to join at the end.
        let mut pairs: Vec<(Rc<dyn PowerPoleOccupantInterface>, Rc<PowerPoleOccupant>)> = Vec::new();
        {
            let groups = self.st.borrow().cell_groups.clone();
            for group in &groups {
                let mut idx: Vec<i32> = Vec::new();
                {
                    let poles = self.poles.borrow();
                    for &cell in group {
                        for (k, p) in poles.iter().enumerate() {
                            if (building || p.pole.is_none()) && p.cell == cell {
                                idx.push(k.trunc::<i32>());
                                break;
                            }
                        }
                    }
                }
                let cnt = idx.len();
                for a in 0..cnt {
                    for bi in 0..cnt {
                        let mut poles = self.poles.borrow_mut();
                        let (pa, pb) = (idx[a].wrap::<usize>(), idx[bi].wrap::<usize>());
                        let dx = (poles[pa].x.to_f32_lossy() - poles[pb].x.to_f32_lossy()).abs();
                        let dz = (poles[pa].z.to_f32_lossy() - poles[pb].z.to_f32_lossy()).abs();
                        if dz + dx == 1.0f32 {
                            let (p, q) = two_mut(&mut poles, pa, pb);
                            Self::add_connection(p, q, -1);
                        }
                    }
                }
            }
        }
        self.st.borrow_mut().cell_groups.clear();
        let n = self.poles.borrow().len();
        for k in 0..n {
            let mut info = std::mem::take(&mut self.poles.borrow_mut()[k]);
            self.create_power_pole(&mut info);
            self.poles.borrow_mut()[k] = info;
        }
        for k in 0..n {
            let (a, bp, f10, f11, me) = {
                let p = &self.poles.borrow()[k];
                (
                    p.intersection.a.clone(),
                    p.intersection.b.clone(),
                    p.intersection.keep_a,
                    p.intersection.keep_b,
                    p.pole.clone().expect("+0x10 pole"),
                )
            };
            let (mut ax, mut az, mut bx, mut bz) = (-1i32, -1i32, -1i32, -1i32);
            if let Some(a) = &a {
                a.get_cell(&mut ax, &mut az);
            }
            if let Some(b) = &bp {
                b.get_cell(&mut bx, &mut bz);
            }
            if let Some(a) = &a {
                if let Some(b) = &bp {
                    let (ca, cb) = (concrete_pole(a), concrete_pole(b));
                    if building {
                        ca.remove_connection(Some(&cb), false);
                    } else {
                        ca.draw_connection(&cb, false);
                    }
                }
                if f10 != 0 {
                    pairs.push((a.clone(), me.clone()));
                }
            }
            if let Some(b) = &bp {
                if let Some(a) = &a {
                    let (ca, cb) = (concrete_pole(a), concrete_pole(b));
                    if building {
                        cb.remove_connection(Some(&ca), false);
                    } else {
                        cb.draw_connection(&ca, false);
                    }
                }
                if f11 != 0 {
                    pairs.push((b.clone(), me.clone()));
                }
            }
            if !building && a.is_some() && bp.is_some() {
                self.preview_intersections.borrow_mut().push(IntersectionInfo {
                    a: a.clone(),
                    b: bp.clone(),
                    keep_a: f10,
                    keep_b: f11,
                });
            } else {
                let _ = &a;
                let _ = &bp;
            }
            {
                let mut poles = self.poles.borrow_mut();
                poles[k].intersection.a = None;
                poles[k].intersection.b = None;
            }
            let ncon = PowerPoleOccupantInterface::get_number_of_connections(&*me);
            let conns = self.poles.borrow()[k].connections.clone();
            'conn: for conn in &conns {
                let other = self.poles.borrow()[conn.pole.wrap::<usize>()].pole.clone();
                for c in 0..ncon.max(0) {
                    let o = PowerPoleOccupantInterface::get_connection_occupant(&*me, c);
                    let same = match (&o, &other) {
                        (Some(o), Some(p)) => same_obj(o, p),
                        (None, None) => true,
                        _ => false,
                    };
                    if same {
                        continue 'conn;
                    }
                }
                if !building {
                    continue;
                }
                let other = other.expect("+0x10 pole");
                let (mut mine, mut theirs): (Option<Vec<TLineInfo>>, Option<Vec<TLineInfo>>) = (None, None);
                if conn.lines >= 0 {
                    let (tx, tz) = {
                        let p = &self.poles.borrow()[k];
                        (p.x, p.z)
                    };
                    let (ox, oz) = {
                        let p = &self.poles.borrow()[conn.pole.wrap::<usize>()];
                        (p.x, p.z)
                    };
                    let this_first = tz < oz || (tz == oz && tx < ox);
                    let count = self.line_infos.borrow()[conn.lines.wrap::<usize>()].len();
                    for li in 0..count {
                        let (lx, lz, flag, missing) = {
                            let l = &self.line_infos.borrow()[conn.lines.wrap::<usize>()][li];
                            (l.x, l.z, l.primary, l.line.is_none())
                        };
                        if !missing {
                            continue;
                        }
                        let line = PowerLineOccupant::new();
                        OccupantInterface::init(&*line);
                        PowerLineOccupantInterface::set_preview(&*line, !building);
                        let me_dyn: Rc<dyn PowerPoleOccupantInterface> = me.clone();
                        let other_dyn: Rc<dyn PowerPoleOccupantInterface> = other.clone();
                        if this_first {
                            line.set_connected_poles(Some(&me_dyn), Some(&other_dyn), flag != 0);
                        } else {
                            line.set_connected_poles(Some(&other_dyn), Some(&me_dyn), flag != 0);
                        }
                        let mut pos = [0f32; 3];
                        self.compute_pole_position(lx.cast_signed(), lz.cast_signed(), &mut pos);
                        OccupantInterface::set_position(&*line, &pos);
                        self.line_infos.borrow_mut()[conn.lines.wrap::<usize>()][li].line = Some(line);
                    }
                    let v = Self::t_line_infos(&self.line_infos.borrow()[conn.lines.wrap::<usize>()]);
                    if this_first {
                        mine = Some(v);
                    } else {
                        theirs = Some(v);
                    }
                }
                me.add_connection(Some(&other), mine.as_deref());
                other.add_connection(Some(&me), theirs.as_deref());
            }
        }
        if building {
            for k in 0..n {
                let conns = self.poles.borrow()[k].connections.clone();
                for conn in &conns {
                    if conn.lines > 0 {
                        let mut li = self.line_infos.borrow_mut();
                        for l in &mut li[conn.lines.wrap::<usize>()] {
                            drop(l.line.take());
                        }
                    }
                }
            }
        }
        for k in 0..n {
            let (pole, created) = {
                let p = &self.poles.borrow()[k];
                (p.pole.clone().expect("+0x10 pole"), p.created)
            };
            if created != 0 {
                let om = self.base.occupant_manager.borrow().clone().expect("+0x88 cISC4OccupantManager");
                let occ: Rc<dyn OccupantInterface> = pole.clone();
                om.insert_occupant(Some(&occ), 0);
            }
            if building {
                PowerPoleOccupantInterface::insert_all_power_line_occupants(&*pole);
            } else {
                OccupantInterface::set_highlight(&*pole, 3, false);
                if created == 0 {
                    self.old_preview_poles.borrow_mut().push(pole.clone());
                } else {
                    self.new_preview_poles.borrow_mut().push(pole.clone());
                }
            }
            self.poles.borrow_mut()[k].pole = None;
        }
        for (a, bp) in pairs {
            let (mut ax, mut az, mut bx, mut bz) = (-1i32, -1i32, -1i32, -1i32);
            a.get_cell(&mut ax, &mut az);
            PowerPoleOccupantInterface::get_cell(&*bp, &mut bx, &mut bz);
            if !building {
                let ca = concrete_pole(&a);
                ca.add_connection(Some(&bp), None);
                bp.add_connection(Some(&ca), None);
            } else if redo {
                self.release_pole_infos();
                self.line_infos.borrow_mut().clear();
                let mut p1 = GridPoint { x: ax.cast_unsigned(), y: az.cast_unsigned() };
                let mut p2 = GridPoint { x: bx.cast_unsigned(), y: bz.cast_unsigned() };
                self.draw_network_line(&mut p1, &mut p2, false, self.base.network_type());
                self.base.store_valid_step_count(self.base.total_step_count());
                self.determine_pole_positions();
                self.place_poles(false);
            }
        }
    }

    /// From cell `start` towards `end` (by `step`), the first cell outside `rect` that is OK for a pole gets one. Its mask points towards `to` when given. It is inserted when new, then released. With `to`, the drag is redrawn from it to `to` and placed (`determine_pole_positions`, then `place_poles(true)`). The local pole info is zeroed here, so no member is left uninitialised.
    #[allow(clippy::too_many_arguments)]
    pub fn find_new_pole_position(
        &self,
        rect: GridRect<i32>,
        start: i32,
        end: i32,
        step: i32,
        cells: &[GridPoint<u32>],
        _from: Option<&Rc<dyn PowerPoleOccupantInterface>>,
        to: Option<&Rc<dyn PowerPoleOccupantInterface>>,
    ) {
        let mut left = start.wrapping_sub(end);
        let mut idx = i64::from(start);
        while left != 0 && idx >= 0 && (idx as usize) < cells.len() {
            let c = cells[idx as usize];
            let (x, z) = (c.x, c.y);
            if (x < rect.x1.cast_unsigned()
                || x > rect.x2.cast_unsigned()
                || z < rect.y1.cast_unsigned()
                || z > rect.y2.cast_unsigned())
                && self.cell_is_ok_for_placement(x.cast_signed(), z.cast_signed()) == 0
            {
                let mut info = PoleInfo { x, z, ..Default::default() };
                info.directions = match to {
                    None => 0,
                    Some(to) => {
                        let (mut tx, mut tz) = (0i32, 0i32);
                        to.get_cell(&mut tx, &mut tz);
                        (1u32.wrapping_shl(get_0_to_3_direction(x, z, tx.cast_unsigned(), tz.cast_unsigned())))
                            .trunc::<u8>()
                    }
                };
                self.create_power_pole(&mut info);
                let pole = info.pole.clone().expect("+0x10 pole");
                if info.created != 0 {
                    let om = self.base.occupant_manager.borrow().clone().expect("+0x88 cISC4OccupantManager");
                    let occ: Rc<dyn OccupantInterface> = pole.clone();
                    om.insert_occupant(Some(&occ), 0);
                }
                if let Some(to) = to {
                    let (mut tx, mut tz) = (0i32, 0i32);
                    to.get_cell(&mut tx, &mut tz);
                    let mut p1 = GridPoint { x: info.x, y: info.z };
                    let mut p2 = GridPoint { x: tx.cast_unsigned(), y: tz.cast_unsigned() };
                    {
                        let mut a = self.base.anchor_points.borrow_mut();
                        a.clear();
                        a.push(p1);
                        a.push(p2);
                    }
                    self.draw_network_line(&mut p1, &mut p2, false, self.base.network_type());
                    self.base.store_valid_step_count(self.base.total_step_count());
                    self.determine_pole_positions();
                    self.place_poles(true);
                }
                return;
            }
            idx += i64::from(step);
            left = left.wrapping_add(step);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02b: the NetworkToolInterface overrides of PowerLineTool.

/// The ini resource that holds the power pole infos (same key as the network rules), section "`PowerPoles`".
pub const POWER_POLES_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x8a59_93b9 };
pub const POWER_POLES_SECTION: &str = "PowerPoles";
/// Key of the power line tool exemplar, read when it is initialised.
pub const POWER_LINE_TOOL_EXEMPLAR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc911_e35b };
/// IID cISCResExemplar (the `GetResource` of Init).
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;
/// The properties Init reads: pole spacing (`pole_spacing`), wire height (`wire_height`),
/// cost per pole and cost per line cell.
pub const PROP_POLE_SPACING: u32 = 0x098b_25c8;
pub const PROP_WIRE_HEIGHT: u32 = 0x098b_27d0;
pub const PROP_POLE_COST: u32 = 0x4a5f_5953;
pub const PROP_LINE_CELL_COST: u32 = 0x0a5f_596b;
/// Failure reasons set by the reserved-tile check for `CellIsOKForPlacement` results 1, 2 and 3.
pub const FAILURE_RESERVED_1: u32 = 0xf000_0011;
/// Terrain highlight colors: valid cells without a pole, and invalid cells.
pub const HILIGHT_VALID: u32 = 0x8000_00ff;
pub const HILIGHT_INVALID: u32 = 0x80ff_0000;
/// The string loaded as the failure reason for a cell that is zoned.
pub const ZONED_REASON_STRING: (u32, u32) = (0x2a59_2fd1, 0x8aad_d2b5);

thread_local! {
    /// Whether the one-time static initialisation has run.
    static INITED: Cell<bool> = const { Cell::new(false) };
}

pub fn power_line_tool_sb_inited() -> bool {
    INITED.with(std::cell::Cell::get)
}

pub fn set_power_line_tool_sb_inited(v: bool) {
    INITED.with(|c| c.set(v));
}

use framework::x86::cvttss2si64;

impl PowerLineTool {
    /// Does nothing unless `flag` is 0. Otherwise marks the tool as building and sorts the occupants of the rect (all types, no filter):
    /// A pole whose position falls in the rect: for each connection with 2+ wire cells, finds a new pole position walking from the end away from this pole towards the connected occupant (forward when the first cell belongs to the pole, otherwise backward). The pole is kept in the poles list. A pole outside the rect is released.
    /// A line: its two poles are referenced. The line is kept unless a line already kept shares a pole with it (pointer comparison, null equal to null).
    /// Every occupant in the list is released.
    /// Then, for each kept line with both poles set and neither in the poles list: the wire cells between them. With 2+ cells, the first one matching the line's cell removes the connections both ways, then new pole positions are found walking forward to the second pole and backward to the first. The backward walk also ends at the vector's end and relies on finding a cell before leaving it. The poles and line are released.
    /// Finally, each kept pole breaks all connections at its destination, has its occupant removed, and is released.
    /// The `from` argument is never set by the caller, so None is passed; the callee does not read it.
    pub fn update_on_zone_change(&self, rect: GridRect<i32>, zone_changed: u32) {
        if zone_changed == 0 {
            return;
        }
        self.base.store_building(1);
        let om = ctx().occupant_manager();
        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let p1 = [rect.x1, rect.y1];
        let p2 = [rect.x2, rect.y2];
        om.get_occupants_by_standard_city_cells_filter(&mut occs, Some(&p1), Some(&p2), None, u32::MAX);
        // A list of power pole occupants, and a list of power line occupants.
        let mut poles: Vec<Rc<dyn PowerPoleOccupantInterface>> = Vec::new();
        let mut lines: Vec<Rc<dyn PowerLineOccupantInterface>> = Vec::new();
        for occ in &occs {
            if let Some(pole) = occ.as_power_pole_occupant() {
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let (mut cx, mut cz) = (0i32, 0i32);
                om.position_to_standard_city_cell(pos[0], pos[2], &mut cx, &mut cz);
                if cx >= rect.x1 && cx <= rect.x2 && cz >= rect.y1 && cz <= rect.y2 {
                    let n = pole.get_number_of_connections();
                    for i in 0..n.max(0) {
                        let mut cells: Vec<GridPoint<u32>> = Vec::new();
                        pole.get_wire_cells(i, &mut cells);
                        let len = (cells.len() as u64).trunc::<i32>();
                        if len >= 2 {
                            let (start, end, step) =
                                if cells[0].x == cx.cast_unsigned() && cells[0].y == cz.cast_unsigned() {
                                    (1, len, 1)
                                } else {
                                    (len - 1, 0, -1)
                                };
                            let to = pole.get_connection_occupant(i);
                            self.find_new_pole_position(rect, start, end, step, &cells, None, to.as_ref());
                        }
                    }
                    poles.push(pole);
                }
            } else if let Some(line) = occ.as_power_line_occupant() {
                let (mut a, mut b, mut flag2) = (None, None, false);
                line.get_connected_poles(&mut a, &mut b, &mut flag2);
                let dup = lines.iter().any(|kept| {
                    let (mut c, mut d, mut f) = (None, None, false);
                    kept.get_connected_poles(&mut c, &mut d, &mut f);
                    let _ = c.as_ref();
                    let _ = d.as_ref();
                    same_opt(&a, &c) || same_opt(&b, &c) || same_opt(&a, &d) || same_opt(&b, &d)
                });
                if dup {
                } else {
                    lines.push(line);
                }
                let _ = a.as_ref();
                let _ = b.as_ref();
            }
        }

        for line in &lines {
            let (mut a, mut b, mut f) = (None, None, false);
            line.get_connected_poles(&mut a, &mut b, &mut f);
            if let (Some(pa), Some(pb)) = (a.as_ref(), b.as_ref()) {
                let in_rect = poles.iter().any(|p| same_obj(pa, p) || same_obj(pb, p));
                if !in_rect {
                    let ca = concrete_pole(pa);
                    let cb = concrete_pole(pb);
                    let mut cells: Vec<GridPoint<u32>> = Vec::new();
                    ca.get_wire_cells_to(&cb, &mut cells);
                    let len = cells.len() as u64;
                    if len.trunc::<i32>() >= 2 {
                        let (mut lx, mut lz) = (0u32, 0u32);
                        line.get_cell(&mut lx, &mut lz);
                        let n = len.trunc::<i32>();
                        for i in 0..len.cast_signed() {
                            let c = cells[i.wrap::<usize>()];
                            if c.x == lx && c.y == lz {
                                ca.remove_connection(Some(&cb), false);
                                cb.remove_connection(Some(&ca), false);
                                self.find_new_pole_position(rect, i.trunc::<i32>(), n, 1, &cells, None, Some(pb));
                                self.find_new_pole_position(rect, i.trunc::<i32>(), n, -1, &cells, None, Some(pa));
                                break;
                            }
                        }
                    }
                }
            }
            let _ = a.as_ref();
            let _ = b.as_ref();
        }

        for pole in &poles {
            pole.break_all_connections_at_destination(true);
            let occ: Rc<dyn OccupantInterface> = concrete_pole(pole);
            om.remove_occupant(Some(&occ), true, 0);
        }
        crate::extension_hooks::notify_network_changed(&power_lines_changed(rect));
    }

    /// Runs the reserved-tile check over the first `count` dragged steps via `check_for_reserved_tiles_by`. The previous result for the first cell is 1, since the slot is called virtually and so is never 0.
    pub fn check_for_reserved_tiles(&self, count: &mut i32) {
        self.check_for_reserved_tiles_by(count, 1, |x, z| self.cell_is_ok_for_placement(x, z));
    }

    /// Steps 0..count until one stops the loop, each from `first` to `last` (unsigned; a step with first > last is skipped). The result `r` starts at count-1:
    /// Result 0 sets r to the step. Result 1 sets the failure reason to 0xf0000011. Result 2 sets it to 0xf0000012, sets r to step-1 and stops. Result 3 sets it to 0xf0000013; on the last step, if the previous cell's result was 0, r is set to step-1 and the loop stops. Other values do nothing.
    /// `count` becomes r + 1.
    pub fn check_for_reserved_tiles_by(&self, count: &mut i32, prev0: i32, mut ok: impl FnMut(i32, i32) -> i32) {
        let n = *count;
        let mut r = n.wrapping_sub(1);
        let mut prev = prev0;
        if n > 0 {
            let mut going = true;
            let mut i: i64 = 0;
            loop {
                if going {
                    let (first, last) = {
                        let s = &self.base.dragged_steps.borrow()[i.wrap::<usize>()];
                        (s.first, s.last)
                    };
                    if first <= last {
                        let mut c = first;
                        loop {
                            let cell = self.base.dragged_cells.borrow()[c.cast_signed().wrap::<usize>()];
                            let res = ok(cell.x.cast_signed(), cell.y.cast_signed());
                            match res {
                                0 => r = i.trunc::<i32>(),
                                1 => self.base.store_failure_reason(FAILURE_RESERVED_1),
                                2 => {
                                    self.base.store_failure_reason(FAILURE_ZONED_2);
                                    going = false;
                                    r = (i.trunc::<i32>()).wrapping_sub(1);
                                }
                                3 => {
                                    self.base.store_failure_reason(FAILURE_ZONED_3);
                                    if i == i64::from((*count).wrapping_sub(1).cast_unsigned()) && prev == 0 {
                                        r = (i.trunc::<i32>()).wrapping_sub(1);
                                        going = false;
                                    }
                                }
                                _ => {}
                            }
                            prev = res;
                            if !going {
                                break;
                            }
                            let last = self.base.dragged_steps.borrow()[i.wrap::<usize>()].last;
                            c = c.wrapping_add(1);
                            if last < c {
                                break;
                            }
                        }
                    }
                }
                i += 1;
                if i >= i64::from(*count) {
                    break;
                }
                if !going {
                    break;
                }
            }
        }
        *count = r.wrapping_add(1);
    }

    /// Highlights the preview cells of steps from `from` onward via `set_terrain_hilight_by`, adding each cell as an untextured selection.
    pub fn set_terrain_hilight(&self, from: i32) {
        let preview = self.base.preview.borrow().clone();
        self.set_terrain_hilight_by(from, |pt, color, offset, flat| {
            preview
                .as_ref()
                .expect("cSC4NetworkTool+0x430 (preview)")
                .borrow_mut()
                .add_untextured_selection(pt, color, None, offset, flat);
        });
    }

    /// Cells of steps from `from` up to the stop index that are not under a pole get the valid color 0x800000ff. A cell counts as under a pole when its x and z match a pole's, checked in order.
    /// Then every cell of the later steps gets the invalid color 0x80ff0000. Cell counters are unsigned and compared against `last`.
    pub fn set_terrain_hilight_by(&self, from: i32, mut add: impl FnMut(&GridPoint<i32>, u32, f32, bool)) {
        let mut a = from;
        while a < self.base.valid_step_count() {
            let (first, _) = self.step_bounds(a);
            let mut c = i64::from(first.cast_signed());
            if first <= self.step_bounds(a).1 {
                loop {
                    let cell = self.base.dragged_cells.borrow()[c.wrap::<usize>()];
                    let under_pole = self.poles.borrow().iter().any(|p| p.x == cell.x && p.z == cell.y);
                    if !under_pole {
                        add(&GridPoint { x: cell.x.cast_signed(), y: cell.y.cast_signed() }, HILIGHT_VALID, 0.0, false);
                    }
                    c += 1;
                    if (u64::from(self.step_bounds(a).1)) < (u64::from(c.trunc::<u32>())) {
                        break;
                    }
                }
            }
            a += 1;
        }
        let mut s = self.base.valid_step_count();
        if s >= self.base.total_step_count() {
            return;
        }
        loop {
            let (first, _) = self.step_bounds(s);
            let mut c = first;
            if c <= self.step_bounds(s).1 {
                loop {
                    let cell = self.base.dragged_cells.borrow()[c.cast_signed().wrap::<usize>()];
                    add(&GridPoint { x: cell.x.cast_signed(), y: cell.y.cast_signed() }, HILIGHT_INVALID, 0.0, false);
                    c = c.wrapping_add(1);
                    if self.step_bounds(s).1 < c {
                        break;
                    }
                }
            }
            s += 1;
            if s >= self.base.total_step_count() {
                break;
            }
        }
    }

    fn step_bounds(&self, i: i32) -> (u32, u32) {
        let s = &self.base.dragged_steps.borrow()[i.wrap::<usize>()];
        (s.first, s.last)
    }

    /// Resets the placement state: clears the pole info and line vectors, sets the step end to the stop index, and with 2+ steps determines pole positions and places poles. With no pole, the end is 0.
    /// With `neighbors`, when all steps are valid, there are 2+ anchor points and there is no failure reason, attempts neighbour connections and, if that succeeds while building, places them.
    /// When not building, sets the terrain highlight from step 0. Clears the pole info again. Always returns true.
    pub fn do_network_specific_placement(&self, a: bool, neighbors: bool) -> bool {
        self.st.borrow_mut().line_cell_count = 0;
        self.st.borrow_mut().pole_count = 0;
        self.release_pole_infos();
        self.line_infos.borrow_mut().clear();
        let b = &self.base;
        b.store_valid_step_count(b.total_step_count());
        if b.total_step_count() >= 2 {
            self.determine_pole_positions();
            self.place_poles(true);
        }
        if self.poles.borrow().is_empty() {
            b.store_valid_step_count(0);
        }
        if neighbors
            && b.valid_step_count() >= b.total_step_count()
            && b.anchor_points.borrow().len() >= 2
            && b.failure_reason() == 0
            && self.base_attempt_neighbor_connections(a, b.network_type())
            && b.building() != 0
        {
            self.base_place_neighbor_connections();
        }
        if b.building() == 0 {
            self.set_terrain_hilight(0);
        }
        self.release_pole_infos();
        true
    }

    /// The base network tool's neighbour-connection attempt, called directly rather than through the overridable hook.
    fn base_attempt_neighbor_connections(&self, a: bool, t: u32) -> bool {
        self.base.hooks().attempt_neighbor_connections(&self.base, a, t)
    }

    /// The base network tool's placement of neighbour connections, called directly rather than through the overridable hook.
    fn base_place_neighbor_connections(&self) {
        self.base.hooks().place_neighbor_connections(&self.base);
    }

    /// Reads the power pole table from the resource ini file and adds each entry in the `PowerPoles` section. The file is released afterwards.
    pub fn read_power_pole_infos() {
        if let Some(file) = ::av_lib::utility::get_resource_file(&POWER_POLES_RES_KEY, false) {
            let ini = ini_from_file(&file);
            ini.enum_entries(POWER_POLES_SECTION, |a, b| {
                Self::add_power_pole_info(&EngineString::from_str(a), &EngineString::from_str(b));
            });
        }
    }

    /// One-time static initialisation: initialises the base network tool's statics and reads the power pole info. Always true.
    pub fn static_init() -> bool {
        if power_line_tool_sb_inited() {
            return true;
        }
        set_power_line_tool_sb_inited(true);
        NetworkTool::static_init();
        Self::read_power_pole_infos();
        true
    }

    /// One-time initialisation: runs static init if needed, then the base init, then sets the defaults 20 and 7.0 for two tuning fields.
    /// Reads four properties from the power-line exemplar, each only if present. Empties the pole and line lists without releasing the intersection poles. Always true.
    pub fn init(&self) -> bool {
        if self.st.borrow().inited != 0 {
            return true;
        }
        if !power_line_tool_sb_inited() {
            Self::static_init();
        }
        self.st.borrow_mut().inited = 1;
        self.base_init();
        self.st.borrow_mut().pole_spacing = 20;
        self.st.borrow_mut().wire_height = f32::from_bits(0x40e0_0000);
        {
            if let Some(ex) =
                av_iface::sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &POWER_LINE_TOOL_EXEMPLAR_KEY)
            {
                // Property holder of the exemplar; the original game does not test it for null.
                let h = ex.as_isc_property_holder().expect("cISCResExemplar property holder");
                let h: &dyn PropertyHolderInterface = &*h;
                let mut v = self.st.borrow().pole_spacing;
                prop_u32(h, PROP_POLE_SPACING, &mut v);
                self.st.borrow_mut().pole_spacing = v;
                let mut f = self.st.borrow().wire_height;
                prop_f32(h, PROP_WIRE_HEIGHT, &mut f);
                self.st.borrow_mut().wire_height = f;
                let mut v = self.st.borrow().pole_cost;
                prop_u32(h, PROP_POLE_COST, &mut v);
                self.st.borrow_mut().pole_cost = v;
                let mut f = f32::from_bits(self.st.borrow().line_cell_cost_bits);
                prop_f32(h, PROP_LINE_CELL_COST, &mut f);
                self.st.borrow_mut().line_cell_cost_bits = f.to_bits();
            }
        }
        self.poles.borrow_mut().clear();
        self.line_infos.borrow_mut().clear();
        true
    }

    /// Uses the base network tool's init. This tool does not override the network-specific reload hook, so the base hooks apply.
    fn base_init(&self) -> bool {
        self.base.init()
    }

    /// Clears previews. New preview poles get highlight off and, when a flag is set, have their occupant removed and are released. Existing poles get highlight off, preview off and are released.
    /// For each intersection, draws a connection from the first pole to the second, releases it, then draws the second pole to itself and releases it.
    /// The three lists are emptied, then the base's clear runs.
    pub fn clear_cell_previews(&self) {
        let om = self.base.occupant_manager.borrow().clone();
        let list = std::mem::take(&mut *self.new_preview_poles.borrow_mut());
        for pole in &list {
            OccupantInterface::set_highlight(&**pole, 0, false);
            if let Some(om) = om.as_ref() {
                let occ: Rc<dyn OccupantInterface> = pole.clone();
                om.remove_occupant(Some(&occ), true, 0);
            }
        }
        let list = std::mem::take(&mut *self.old_preview_poles.borrow_mut());
        for pole in &list {
            OccupantInterface::set_highlight(&**pole, 0, false);
            PowerPoleOccupantInterface::set_preview(&**pole, false);
        }
        let mut list = std::mem::take(&mut *self.preview_intersections.borrow_mut());
        for info in &mut list {
            if let Some(a) = info.a.take() {
                if let Some(b) = info.b.as_ref().map(concrete_pole) {
                    concrete_pole(&a).draw_connection(&b, true);
                }
            }
            if let Some(b) = info.b.take() {
                let cb = concrete_pole(&b);
                cb.draw_connection(&cb, true);
            }
        }
        self.base.clear_cell_previews();
    }

    /// Shuts down only if initialised: clears the init flag and runs the base shutdown. Otherwise returns true.
    pub fn shutdown(&self) -> bool {
        if self.st.borrow().inited == 0 {
            return true;
        }
        self.st.borrow_mut().inited = 0;
        self.base.shutdown()
    }

    /// Cost of the solution: with 2+ poles, the pole count times a per-pole cost, plus the line cell count times a per-cell cost, truncated to an integer. Otherwise 0.
    pub fn get_cost_of_solution(&self) -> u32 {
        let poles = self.st.borrow().pole_count.cast_unsigned();
        if poles < 2 {
            return 0;
        }
        let a = poles.wrapping_mul(self.st.borrow().pole_cost);
        let f = (i64::from(self.st.borrow().line_cell_count.cast_unsigned())).to_f32_lossy()
            * f32::from_bits(self.st.borrow().line_cell_cost_bits);
        (cvttss2si64(f).trunc::<u32>()).wrapping_add(a)
    }

    /// For a non-zero reason, defers to the base implementation. Otherwise, with anchor points, and when the zone type of the last anchor is above 0, loads the zoned-cell failure string into `s`.
    pub fn get_failure_reason_string(&self, reason: i32, s: &mut EngineString) {
        if reason != 0 {
            self.base_get_failure_reason_string(reason, s);
            return;
        }
        let last = match self.base.anchor_points.borrow().last() {
            Some(p) => *p,
            None => return,
        };
        let zm = ctx().zone_manager();
        if zm.get_zone_type(last.x.cast_signed(), last.y.cast_signed()) > 0 {
            ::av_lib::sl_string::load_string(s, ZONED_REASON_STRING.0, ZONED_REASON_STRING.1, None);
        }
    }

    /// The base network tool's failure string, reached as a direct tail call.
    fn base_get_failure_reason_string(&self, reason: i32, s: &mut EngineString) {
        self.base.get_failure_reason_string_by(reason, s);
    }

    /// Interface entry point that reports the failure string for the tool's current failure reason.
    pub fn get_failure_reason_string_iface(&self, out: &mut EngineString) {
        let mut tmp = EngineString::new();
        self.get_failure_reason_string(self.base.failure_reason().cast_signed(), &mut tmp);
        *out = tmp;
    }
}

/// Drops the members in order: intersection, pole and line lists, then the rest. The lists are cleared without releasing their entries. The base is dropped after this body, while the containers are empty.
impl Drop for PowerLineTool {
    fn drop(&mut self) {
        self.st.get_mut().cell_groups.clear();
        self.preview_intersections.get_mut().clear();
        self.old_preview_poles.get_mut().clear();
        self.new_preview_poles.get_mut().clear();
        self.line_infos.get_mut().clear();
        self.poles.get_mut().clear();
    }
}

/// Builds an ini from the file, which is typed as an `FileInterface`.
fn ini_from_file(file: &Rc<dyn framework::file::FileInterface>) -> framework::ini::IniFile {
    framework::ini::IniFile::from_gz_file(file)
}

use av_iface::get_property_value as prop_u32;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_f32;
use framework::cast::*;

/// Parses a string as an unsigned integer. A `0x` prefix or a hex letter selects base 16, otherwise base 10. The caller keeps the result as an index or value.
fn convert_to_uint_ptr_a(s: &str) -> u32 {
    av_win::controls::grid::script::convert_to_uint_ptr_a(s.as_bytes()).trunc::<u32>()
}

// The interface lookup comes from the base network tool, applied to this tool.
crate::network_tool::network_tool_unknown!(PowerLineTool, |o| &o.base);

/// The `NetworkToolInterface` implementation: this tool's own Init, Shutdown, `UpdateOnZoneChange`, `ClearCellPreviews`, `GetCostOfSolution`, cursor id and directional cursor base. The failure-string slot forwards to this tool's failure-string method. The rest come from the base.
impl NetworkToolInterface for PowerLineTool {
    fn self_tool(&self) -> Option<Rc<dyn NetworkToolInterface>> {
        crate::network_tool::NetworkToolClass::tool_base(self).com_this()
    }
    fn init(&self) -> bool {
        PowerLineTool::init(self)
    }
    fn shutdown(&self) -> bool {
        PowerLineTool::shutdown(self)
    }
    fn reset(&self) {
        NetworkToolInterface::reset(&self.base);
    }
    fn get_ui_tool(&self) -> Option<Rc<dyn NetworkToolUIInterface>> {
        NetworkToolInterface::get_ui_tool(&self.base)
    }
    fn place_network_occupants(
        &self,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        flags: u32,
        next_tool: Option<&Rc<dyn NetworkToolInterface>>,
        build: bool,
        tool_id: i32,
    ) -> i32 {
        NetworkToolInterface::place_network_occupants(
            &self.base, start_x, start_y, end_x, end_y, flags, next_tool, build, tool_id,
        )
    }
    fn place_network_occupant_by_id(
        &self,
        x: i32,
        y: i32,
        occupant_id: u32,
        preview: bool,
        network_kind: NetworkManager_eNetworkType,
    ) {
        NetworkToolInterface::place_network_occupant_by_id(&self.base, x, y, occupant_id, preview, network_kind);
    }
    fn occupant_exists(&self, x: i32, y: i32, occupant_id: u32, out_exists_info: &mut u32) -> bool {
        NetworkToolInterface::occupant_exists(&self.base, x, y, occupant_id, out_exists_info)
    }
    fn update_on_zone_change(&self, rect: GridRect<i32>, zone_id: u32) {
        PowerLineTool::update_on_zone_change(self, rect, zone_id);
    }
    fn force_reload(&self) {
        NetworkToolInterface::force_reload(&self.base);
    }
    fn set_trace_final(&self, trace_final: bool) {
        NetworkToolInterface::set_trace_final(&self.base, trace_final);
    }
    fn clear_failure_reason(&self) {
        NetworkToolInterface::clear_failure_reason(&self.base);
    }
    fn get_failure_state(&self) -> bool {
        NetworkToolInterface::get_failure_state(&self.base)
    }
    fn get_failure_reason_string(&self, out_string: &mut EngineString) {
        self.get_failure_reason_string_iface(out_string);
    }
    fn clear_cell_previews(&self) {
        PowerLineTool::clear_cell_previews(self);
    }
    fn clear_occupant_highlights(&self) {
        NetworkToolInterface::clear_occupant_highlights(&self.base);
    }
    fn draw_network_line(
        &self,
        out_start: &mut GridPoint<u32>,
        out_end: &mut GridPoint<u32>,
        build: bool,
        network_type: NetworkManager_eNetworkType,
    ) -> bool {
        PowerLineTool::draw_network_line(self, out_start, out_end, build, network_type.0)
    }
    fn place_all_segments(
        &self,
        build: bool,
        preview_enabled: bool,
        made_any: bool,
        network_type: NetworkManager_eNetworkType,
    ) {
        NetworkToolInterface::place_all_segments(&self.base, build, preview_enabled, made_any, network_type);
    }
    fn get_cost_of_solution(&self) -> u32 {
        PowerLineTool::get_cost_of_solution(self)
    }
    fn enable_preview_update(&self, preview_update: bool) {
        NetworkToolInterface::enable_preview_update(&self.base, preview_update);
    }
    fn set_anchor_points(&self, anchor_points: &[GridPoint<u32>]) {
        NetworkToolInterface::set_anchor_points(&self.base, anchor_points);
    }
    fn get_dragged_cells(&self, out_points: &mut Vec<GridPoint<u32>>) {
        NetworkToolInterface::get_dragged_cells(&self.base, out_points);
    }
    fn set_valid_step_count(&self, valid_step_count: i32) {
        NetworkToolInterface::set_valid_step_count(&self.base, valid_step_count);
    }
    fn get_valid_step_count(&self) -> i32 {
        NetworkToolInterface::get_valid_step_count(&self.base)
    }
    fn get_straight_step_count(&self) -> i32 {
        NetworkToolInterface::get_straight_step_count(&self.base)
    }
    fn get_total_step_count(&self) -> i32 {
        NetworkToolInterface::get_total_step_count(&self.base)
    }
    fn is_regular_step(&self, regular_step: i32) -> bool {
        NetworkToolInterface::is_regular_step(&self.base, regular_step)
    }
    fn get_last_valid_point(&self, out_point: &mut GridPoint<u32>) {
        NetworkToolInterface::get_last_valid_point(&self.base, out_point);
    }
    fn get_possible_bridges(&self, out_bridges: &mut Vec<i32>) -> bool {
        NetworkToolInterface::get_possible_bridges(&self.base, out_bridges)
    }
    fn get_preferred_bridge(&self) -> i32 {
        NetworkToolInterface::get_preferred_bridge(&self.base)
    }
    fn set_preferred_bridge(&self, preferred_bridge: i32) {
        NetworkToolInterface::set_preferred_bridge(&self.base, preferred_bridge);
    }
    fn get_bridge_altitude_override(&self) -> f32 {
        NetworkToolInterface::get_bridge_altitude_override(&self.base)
    }
    fn set_bridge_altitude_override(&self, altitude_override: f32) {
        NetworkToolInterface::set_bridge_altitude_override(&self.base, altitude_override);
    }
    fn get_bridge_name(&self, out_name: &mut EngineString, bridge_id: i32) {
        NetworkToolInterface::get_bridge_name(&self.base, out_name, bridge_id);
    }
    fn get_major_bridge(&self) -> i32 {
        NetworkToolInterface::get_major_bridge(&self.base)
    }
    fn get_major_bridge_altitude(&self, out_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_altitude(&self.base, out_altitude)
    }
    fn get_major_bridge_reference_altitude(&self, out_reference_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_reference_altitude(&self.base, out_reference_altitude)
    }
    fn is_major_bridge_land_bridge(&self) -> bool {
        NetworkToolInterface::is_major_bridge_land_bridge(&self.base)
    }
    fn get_bridge_bitmap_key(&self, bridge_id: i32, out_group: &mut u32, out_instance: &mut u32) -> bool {
        NetworkToolInterface::get_bridge_bitmap_key(&self.base, bridge_id, out_group, out_instance)
    }
    fn get_possible_neighbor_connection(&self, out_connection_info: &mut NetworkTool_NeighborConnectionInfo) -> bool {
        NetworkToolInterface::get_possible_neighbor_connection(&self.base, out_connection_info)
    }
    fn view_input_control_id(&self) -> i32 {
        NetworkToolInterface::view_input_control_id(&self.base)
    }
    fn cursor_id(&self) -> i32 {
        PowerLineTool::cursor_id(self).cast_signed()
    }
    fn directional_cursor_base(&self) -> i32 {
        PowerLineTool::directional_cursor_base(self).cast_signed()
    }
    fn pen_width(&self, out_width: &mut i32, out_height: &mut i32) {
        NetworkToolInterface::pen_width(&self.base, out_width, out_height);
    }
    fn stop_pick_at_water(&self) -> bool {
        NetworkToolInterface::stop_pick_at_water(&self.base)
    }
    fn get_tool_view_id(&self) -> i32 {
        NetworkToolInterface::get_tool_view_id(&self.base)
    }
    fn get_placement_params(&self, out_params: &mut NetworkToolPlacementParams) {
        NetworkToolInterface::get_placement_params(&self.base, out_params);
    }
    fn query_user_for_potential_intersections(&self) {
        NetworkToolInterface::query_user_for_potential_intersections(&self.base);
    }
    fn destroy_occupants_and_resolve(&self, occupants: &[Rc<dyn NetworkOccupantInterface>]) {
        NetworkToolInterface::destroy_occupants_and_resolve(&self.base, occupants);
    }
}

/// `DoMessage` comes from the base network tool, which registers the message target in Init.
impl framework::message2::MessageTarget2Interface for PowerLineTool {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.base.do_message_2(msg)
    }
}

/// The notice a zone change in `rect` gives once its power lines were rebuilt: the power lines of the rect changed.
fn power_lines_changed(rect: GridRect<i32>) -> crate::extension_hooks::NetworkChange {
    crate::extension_hooks::NetworkChange {
        x1: rect.x1,
        z1: rect.y1,
        x2: rect.x2,
        z2: rect.y2,
        kinds: crate::extension_hooks::POWER_LINE_KIND,
    }
}

/// The poles of `poles` that have no connection to another pole.
#[cfg(test)]
fn orphan_poles(poles: &[Rc<dyn PowerPoleOccupantInterface>]) -> Vec<Rc<dyn PowerPoleOccupantInterface>> {
    poles.iter().filter(|p| p.get_number_of_connections() <= 0).cloned().collect()
}

#[cfg(test)]
mod tests_orphan_poles;
#[cfg(test)]
mod tests_tool_hooks;

#[cfg(test)]
mod tests_bounds {
    use super::*;

    #[test]
    fn direction_table_access_is_bounds_checked() {
        set_power_pole_for_directions_flag(3, 0xabc);
        assert_eq!(power_pole_for_directions_flag(3), 0xabc);
        set_power_pole_for_directions_flag(1000, 1);
        assert_eq!(power_pole_for_directions_flag(1000), 0);
        assert_eq!(power_pole_for_directions_flag(u32::MAX), 0);
    }

    #[test]
    fn add_power_pole_info_ignores_out_of_range_index() {
        PowerLineTool::add_power_pole_info(&EngineString::from_str("99"), &EngineString::from_str("7"));
        assert_eq!(power_pole_for_directions_flag(99), 0);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn power_line_tool_state_is_send_sync() {
        assert_send_sync::<PowerLineToolState>();
    }

    /// A fresh tool has the all-zero default state and `get_cost_of_solution` is 0 below two poles.
    #[test]
    fn fresh_tool_state_is_default() {
        let t = PowerLineTool::new();
        assert_eq!(*t.st.borrow(), PowerLineToolState::default());
        t.st.borrow_mut().pole_count = 1;
        t.st.borrow_mut().pole_cost = 100;
        assert_eq!(t.get_cost_of_solution(), 0);
    }

    /// With two poles the cost is `poles * pole_cost + trunc(cells * cell_cost)`.
    #[test]
    fn cost_of_solution_uses_state() {
        let t = PowerLineTool::new();
        {
            let mut st = t.st.borrow_mut();
            st.pole_count = 3;
            st.pole_cost = 10;
            st.line_cell_count = 4;
            st.line_cell_cost_bits = 2.5f32.to_bits();
        }
        assert_eq!(t.get_cost_of_solution(), 30 + 10);
    }
}
