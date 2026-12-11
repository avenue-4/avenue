//! The zoning tool: the drag (`OnMouse*` handlers, implemented in another module), highlighting of lots and `PlaceZone` on the zone manager.
//! Inherent methods replace the interface slots. The message target is passed in as `target` because `DoMessage` lives in another module. The MS2 and sound service pointers are `dyn Any`: MS2 is downcast in `building_occupant.rs`, and the sound service is kept as `dyn Any`. The test-cell list is a slice, in the same order.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ::av_lib::view_input_control::{LocalGridHelper, ViewInputControl};
use av_iface::sl;
use av_iface::*;
use framework::libcxx::ByAddress;
use framework::message2::{MessageServer2Interface, TargetRef};

/// The constructor stores the control ID.
pub const ZONE_CONTROL_ID: u32 = 0xa766c101;
/// Cursor IDs for each zone type, indexed by zone type.
pub const ZONE_CURSOR_ID: [u32; 16] = [
    0x42e434f7, 0x62e4352b, 0x016c4e26, 0x02e43524, 0x82e4350c, 0xa16c4e2a, 0xc2e43505, 0x42e43517, 0xc16c4e30,
    0x22e43512, 0x02e43524, 0x42e434ff, 0x62e43531, 0x02e43524, 0x02e4351e, 0x02e43524,
];
/// Message that Init subscribes to and Shutdown unsubscribes from.
pub const ZONE_NOTIFICATION: u32 = <msg::ZoneNotification as MessageId>::ID;
/// ID of the cursor text (`ClearCursorText` in Shutdown/OnMouseExit).
pub const ZONE_CURSOR_TEXT_ID: u32 = 0xa9c87cf4;
/// Group ID of the strings used for failure reasons 1 to 5 in `get_failure_reason_string`.
pub const FAILURE_REASON_GROUP: u32 = 0x0a419226;
pub const FAILURE_REASON_IDS: [u32; 5] = [0x6a711976, 0x6a711a47, 0xaa711a4e, 0x8a711a54, 0x6a711a59];

/// Message ID of the animation tick, which `do_message` adds to the timer field.
pub const ZONE_TICK_MESSAGE: u32 = <msg::AnimationTick as MessageId>::ID;
/// Bitmask of the zone types that have a sound: types 0 to 9 and 14.
pub const ZONE_SOUND_MASK: u64 = 0x43ff;
/// Drag sound ID for each zone type.
pub const ZONE_DRAG_SOUND: [u32; 16] = [
    0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab, 0x0a5c32ab,
    0x0a5c32ab, 0, 0, 0, 0, 0x0a5c32ab, 0,
];
/// Drag error sound ID for each zone type.
pub const ZONE_DRAG_ERROR_SOUND: [u32; 16] = [
    0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86, 0x495a6d86,
    0x495a6d86, 0, 0, 0, 0, 0x495a6d86, 0,
];
/// Click sound ID for each zone type.
pub const ZONE_CLICK_SOUND: [u32; 16] = [
    0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b, 0xca5c328b,
    0xca5c328b, 0, 0, 0, 0, 0xca5c328b, 0,
];
/// Plop sound ID for each zone type.
pub const ZONE_PLOP_SOUND: [u32; 16] = [
    0x8a5ec5b8, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d, 0x8a5c329d,
    0x8a5c329d, 0, 0, 0, 0, 0x8a5c329d, 0,
];
/// Text ID of the lot-count string shown on the cursor.
pub const LOT_COUNT_TEXT_ID: u32 = 0xca711a5e;
/// Tick mask the drag subscribes to on the animation tick manager.
pub const ZONE_TICK_MASK: u32 = 0xc0;

/// Returns the animation tick manager. No null check is made.
fn atm() -> Rc<dyn AnimationTickManagerInterface> {
    (::av_lib::sl_accessor::atm_typed().expect("SL::ATM")) as _
}

fn zone_developer() -> Rc<dyn ZoneDeveloperInterface> {
    ctx().zone_developer()
}

use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Creates a region with the given bounds, backed by a bit grid of width `x2 + 1 - x1` and height `y2 + 1 - y1`, with every bit set to `fill`.
/// Each column is stored as `(h >> 5) + (h & 31 != 0)` words, which is ceil(h / 32).
fn new_region(bounds: GridRect<i32>, fill: bool) -> CellRegion<i32> {
    let w = 1u32.wrapping_sub(bounds.x1.cast_unsigned()).wrapping_add(bounds.x2.cast_unsigned());
    let h = 1u32.wrapping_sub(bounds.y1.cast_unsigned()).wrapping_add(bounds.y2.cast_unsigned());
    let words = (h >> 5) + u32::from(h & 31 != 0);
    let v = if fill { u32::MAX } else { 0 };
    CellRegion {
        bounds,
        unused_10: 0,
        width: w,
        height: h,
        row_word_count: words,
        rows: (0..w).map(|_| vec![v; words as usize]).collect(),
    }
}

/// Tests whether the cell (x, y) is set. The coordinates are relative to the region's bounds.
fn region_has(r: &CellRegion<i32>, x: i32, y: i32) -> bool {
    r.is_cell_set(x.wrapping_sub(r.bounds.x1).cast_unsigned(), y.wrapping_sub(r.bounds.y1).cast_unsigned())
}

/// Formats one integer into a format string. `%d`, `%i` and `%u` are replaced by `n`, and `%%` becomes `%`.
/// Only a single integer argument is supported. The lot-count text uses only one `%d`, so no general formatting is implemented.
fn sprintf_int(fmt: &str, n: i32) -> String {
    let mut out = String::new();
    let mut used = false;
    let mut it = fmt.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('%') => {
                it.next();
                out.push('%');
            }
            Some('d' | 'i') if !used => {
                it.next();
                used = true;
                out.push_str(&n.to_string());
            }
            Some('u') if !used => {
                it.next();
                used = true;
                out.push_str(&(n.cast_unsigned()).to_string());
            }
            _ => out.push('%'),
        }
    }
    out
}

/// `SL::spMS2` as MessageServer2Interface (the same downcast as `building_occupant.rs`).
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// 32-bit `abs` of `TestCell` (`v > 0 ? v : -v`, with x86's `-INT_MIN`).
fn iabs(v: i32) -> i32 {
    if v > 0 { v } else { v.wrapping_neg() }
}

/// Plain-data state of the zone tool; holds no COM handles so it stays `Send + Sync`.
pub struct ZoneState {
    /// The previous state of the automatic cell cursor update, saved before
    /// `SetAutomaticCellCursorUpdateStatus(false)` is called in `OnMouseDownL`; `OnMouseUpL`
    /// restores it.
    pub prev_auto_cell_cursor_update: bool,
    /// The zone type being placed (`ZoneType`).
    pub zone_type: u32,
    /// Whether a drag is in progress.
    pub dragging: bool,
    /// x1/y1 = cell of the click, x2/y2 = current cell of the drag.
    pub last_region: GridRect<i32>,
    /// Milliseconds accumulated standing still on the same cell.
    pub still_time_ms: f32,
    /// The normalized rectangle of the drag (`ComputeAndMarkSelectedArea`).
    pub sel: GridRect<i32>,
    /// The cell width, from the terrain service's `CellWidth()`.
    pub cell_width: f32,
    /// The text currently shown next to the cursor.
    pub cursor_text: EngineString,
}

impl ZoneState {
    fn new(zone_type: u32) -> Self {
        ZoneState {
            prev_auto_cell_cursor_update: false,
            zone_type,
            dragging: false,
            last_region: GridRect::default(),
            still_time_ms: 0.0,
            sel: GridRect::default(),
            cell_width: 0.0,
            cursor_text: EngineString::new(),
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ZoneState>();
};

/// cSC4ViewInputControlZone (sizeof 0xf8).
pub struct ViewInputControlZone {
    /// The base input control, which holds the fields before `prev_auto_cell_cursor_update`.
    pub base: ViewInputControl,
    /// The message target of this control.
    pub target: RefCell<Option<TargetRef>>,
    /// The terrain view, fetched from the terrain service with `GetView()`, with a reference added.
    pub terrain_view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// The zone manager, held with a reference added.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// The lot manager, held with a reference added.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The sound system, held with a reference added.
    pub ss: RefCell<Option<Rc<dyn sl::SndSysInterface>>>,
    /// Plain-data state (`Send + Sync`), see [`ZoneState`].
    pub st: RefCell<ZoneState>,
    /// The `CellRegion<i32>` of the flood fill (`DoCursorUpdate`), or null.
    pub flood: RefCell<Option<CellRegion<i32>>>,
    /// A set of the highlighted lots, each held as a reference-counted pointer.
    pub highlighted: RefCell<BTreeSet<ByAddress<Rc<dyn LotInterface>>>>,
    /// The helper type `LocalGridHelper`.
    pub grid: LocalGridHelper,
    /// The effect named `local_tile_outline`.
    pub outline: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
}

impl ViewInputControlZone {
    /// Constructs the control for the given zone type. It initializes the base, clears the state, stores the type, creates the grid helper, sets the control ID, and sets the cursor to `ZONE_CURSOR_ID[type]`. The index is not bounds-checked.
    pub fn new(zone_type: ZoneManager_ZoneType) -> Self {
        let s = Self {
            base: ViewInputControl::new(),
            target: RefCell::new(None),
            terrain_view: RefCell::new(None),
            zone_manager: RefCell::new(None),
            lot_manager: RefCell::new(None),
            ss: RefCell::new(None),
            st: RefCell::new(ZoneState::new(zone_type.0)),
            flood: RefCell::new(None),
            highlighted: RefCell::new(BTreeSet::new()),
            grid: LocalGridHelper::new(),
            outline: RefCell::new(None),
        };
        s.base.id.set(ZONE_CONTROL_ID);
        s.base.cursor_id.set(ZONE_CURSOR_ID[zone_type.0 as usize]);
        s
    }

    /// Drops the effect without clearing its slot, then the grid helper, the lot set, the string and the base.
    pub fn drop_d2(&self) {
        let e = self.outline.borrow_mut().take();
        drop(e);
        self.highlighted.borrow_mut().clear();
        self.st.borrow_mut().cursor_text = EngineString::new();
    }

    fn view3d(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original does not test)")
    }

    /// Initializes the control. It runs the base init without storing an ID, sets the cell width from the terrain, and takes a reference to the view.
    /// It creates the grid helper and fetches the zone and lot managers if they are still missing. It subscribes to message `0x277a9364` on the MS2 service, creates the `local_tile_outline` effect if it is missing, and takes a reference to the sound service if one exists.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        if let Some(t) = ctx().try_terrain() {
            self.st.borrow_mut().cell_width = t.cell_width();
            *self.terrain_view.borrow_mut() = t.get_view();
        }
        self.grid.init();
        if self.zone_manager.borrow().is_none() {
            *self.zone_manager.borrow_mut() = ctx().try_zone_manager();
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        }
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone();
            if let Some(t) = t {
                ms2.subscribe::<msg::ZoneNotification>(&t);
            }
        }
        if self.outline.borrow().is_none() {
            let em = ctx().effects_manager();
            let mut e = None;
            em.create_visual_effect_by_name("local_tile_outline", &mut e);
            *self.outline.borrow_mut() = e;
        }
        if let Some(ss) = ctx().try_ss() {
            *self.ss.borrow_mut() = Some(ss);
        }
        true
    }

    /// Shuts the control down. It ends input, clears the cursor text (ID `0xa9c87cf4`) and the cost indicator, and removes the notification.
    /// It releases the four held references, shuts down the grid helper, and stops the effect if it has started. Then it runs the base shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        // Calls this class's override of `end_input`.
        self.end_input();
        let v = self.view3d();
        v.clear_cursor_text(ZONE_CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone();
            if let Some(t) = t {
                ms2.unsubscribe::<msg::ZoneNotification>(&t);
            }
        }
        let o = self.ss.borrow_mut().take();
        drop(o);
        let o = self.lot_manager.borrow_mut().take();
        drop(o);
        let o = self.zone_manager.borrow_mut().take();
        drop(o);
        let o = self.terrain_view.borrow_mut().take();
        drop(o);
        self.grid.shutdown();
        let e = self.outline.borrow().clone();
        if let Some(e) = e {
            if e.is_started() {
                e.stop(VisualEffectTransitionType(0));
            }
            let o = self.outline.borrow_mut().take();
            drop(o);
        }
        self.base.shutdown();
        true
    }

    /// Sets the failure reason string. 0 clears the output. 1 to 5 copy the string `{FAILURE_REASON_GROUP, FAILURE_REASON_IDS[n-1]}`. Other values leave the output untouched.
    pub fn get_failure_reason_string(&self, reason: i32, out: &mut EngineString) {
        match reason {
            0 => *out = EngineString::new(),
            1..=5 => {
                let s = crate::app_statics::sl_string_load(
                    FAILURE_REASON_GROUP,
                    FAILURE_REASON_IDS[reason.wrap::<usize>() - 1],
                    true,
                )
                .unwrap_or_default();
                *out = EngineString::from_str(&s);
            }
            _ => {}
        }
    }

    /// Clears all highlights. It clears the highlight on each lot's building occupant and empties the set.
    /// Then it calls the zone developer's `HighlightParcels` with an empty 1x1 region, this zone type, and null for the rest.
    pub fn clear_highlights(&self) {
        let lots: Vec<_> = self.highlighted.borrow().iter().map(|l| l.0.clone()).collect();
        for lot in &lots {
            if let Some(b) = lot.get_building() {
                b.as_occupant().set_highlight(0, false);
            }
        }
        self.highlighted.borrow_mut().clear();
        // An empty 1x1 region with zero bounds, used to clear highlights.
        let region = CellRegion::<i32> {
            bounds: GridRect::default(),
            unused_10: 0,
            width: 1,
            height: 1,
            row_word_count: 1,
            rows: vec![vec![0]],
        };
        let zd = ctx().zone_developer();
        zd.highlight_parcels(&region, ZoneManager_ZoneType(self.st.borrow().zone_type), None, None);
    }

    /// Places the zone through the zone manager. In a tutorial with a current task, if the region is valid (`x1 >= 0`) and differs from the requested one (or `a4` is set), it fires tutorial event 1 and returns 0.
    /// With `a4`, it stores the region in the control. Then it calls the zone manager's `PlaceZone` with the region, the type, flags 1, 0 and 1, `a5`, whether the type is non-zero, `a6`, `a7` and 0.
    pub fn place_zone(
        &self,
        zone_type: ZoneManager_ZoneType,
        region: &mut CellRegion<i32>,
        store_region: bool,
        is_cost_check: bool,
        cost: Option<&mut i64>,
        count: Option<&mut i32>,
    ) -> i32 {
        if let Some(ts) = ctx().try_tutorial_system()
            && ts.is_tutorial()
            && let Some(task) = ts.get_current_task()
        {
            let r = task.get_region();
            if r.x1 >= 0 && (store_region || r != region.bounds) {
                ts.on_tutorial_event(TutorialSystem_eTutorialEvent(1));
                return 0;
            }
        }
        if store_region {
            self.st.borrow_mut().last_region = region.bounds;
        }
        let zm = self.zone_manager.borrow().clone().expect("+0x50 zone manager (the original does not test)");
        i32::from(zm.place_zone(
            region,
            zone_type.0.cast_signed(),
            true,
            false,
            true,
            is_cost_check,
            self.st.borrow().zone_type != 0,
            cost,
            count,
            None,
        ))
    }

    /// Handles the mouse leaving the view. It releases mouse capture and stops the effect if it has started. It hides the grid helper, erases the string, and clears the cursor text and cost indicator on the 3D view.
    pub fn on_mouse_exit(&self) -> bool {
        self.base.release_capture();
        let e = self.outline.borrow().clone();
        if let Some(e) = e
            && e.is_started()
        {
            e.stop(VisualEffectTransitionType(0));
        }
        self.grid.show_effect(false);
        self.st.borrow_mut().cursor_text = EngineString::new();
        let v = self.view3d();
        v.clear_cursor_text(ZONE_CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        true
    }

    /// Checks whether a cell can take part in the selection. It reads the cell's zone type.
    /// For undo (type 0), types of 16 or more, and types outside the mask `0x9801` (0, 11, 12, 15), pass. Otherwise the cell must not be in the list and must be within `r` of the origin on both axes.
    /// For other types, the cell must have no zone, must not be in the list, must be within `r` of the origin, and `CanCreateLot(x, y, 1, 1, 1, 0, 0)` must return 8.
    pub fn test_cell(&self, cell: &GridPoint<i32>, origin: &GridPoint<i32>, r: i32, list: &[GridPoint<i32>]) -> bool {
        let zm = self.zone_manager.borrow().clone().expect("+0x50 zone manager (the original does not test)");
        let zt = zm.get_zone_type(cell.x, cell.y).cast_unsigned();
        let in_list = list.iter().any(|p| p.x == cell.x && p.y == cell.y);
        let near = iabs(origin.x.wrapping_sub(cell.x)) < r && iabs(origin.y.wrapping_sub(cell.y)) < r;
        if self.st.borrow().zone_type == 0 {
            if zt >= 16 || (0x9801u32 >> zt) & 1 == 0 {
                return !in_list && near;
            }
            return false;
        }
        if zt != 0 || in_list || !near {
            return false;
        }
        let lm = self.lot_manager.borrow().clone().expect("+0x58 lot manager (the original does not test)");
        lm.can_create_lot(cell.x, cell.y, 1, 1, true, false, None) == 8
    }

    /// Plays the zone type's sound through the sound service. It plays only when the service exists and the type is in the mask `0x43ff`, with the bit taken modulo 64.
    fn play_zone_sound(&self, table: &[u32; 16]) {
        let ss = self.ss.borrow().clone();
        let Some(ss) = ss else { return };
        let t = self.st.borrow().zone_type;
        if (ZONE_SOUND_MASK >> (t & 63)) & 1 == 0 {
            return;
        }
        ss.post_event_data(1, table[t as usize], 0, 0, 0);
    }

    /// Sets the zone developer options: `set_options(m & 4, !(m & 1), m & 2)`, the start of
    /// `OnKey`*/`OnMouse`*.
    fn set_developer_options(&self, m: u32) {
        zone_developer().set_options(m & 4 != 0, m & 1 == 0, m & 2 != 0);
    }

    fn terrain_view(&self) -> Rc<dyn TerrainViewInterface> {
        self.terrain_view.borrow().clone().expect("+0x48 cISTETerrainView (the original does not test)")
    }

    /// Flood-fills the zone cells reachable from `p`. The start cell is accepted if `test_cell(p, p, 8, list)` passes.
    /// The list grows as it is walked. Each node tries its neighbours in order: y-1 (if y > 0), y+1 (if y < `CellCountZ - 1`), x-1 (if x > 0), and x+1 (if x < `CellCountX - 1`). A neighbour is added if `test_cell(neighbor, p, 8, list)` passes.
    /// Returns `None` for an empty list. Otherwise returns a region with the cells' bounding rectangle, starting at `p`, with one bit per cell.
    pub fn flood_fill_region(&self, p: &GridPoint<i32>) -> Option<CellRegion<i32>> {
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let mut list: Vec<GridPoint<i32>> = Vec::new();
        if self.test_cell(p, p, 8, &list) {
            list.push(*p);
        }
        let (mut x1, mut y1, mut x2, mut y2) = (p.x, p.y, p.x, p.y);
        let mut i = 0;
        while i < list.len() {
            let n = list[i];
            x1 = x1.min(n.x);
            x2 = x2.max(n.x);
            y1 = y1.min(n.y);
            y2 = y2.max(n.y);
            let try_cell = |c: GridPoint<i32>, list: &mut Vec<GridPoint<i32>>| {
                if self.test_cell(&c, p, 8, list) {
                    list.push(c);
                }
            };
            if n.y > 0 {
                try_cell(GridPoint { x: n.x, y: n.y - 1 }, &mut list);
            }
            if n.y < cz.wrapping_sub(1) {
                try_cell(GridPoint { x: n.x, y: n.y + 1 }, &mut list);
            }
            if n.x > 0 {
                try_cell(GridPoint { x: n.x - 1, y: n.y }, &mut list);
            }
            if n.x < cx.wrapping_sub(1) {
                try_cell(GridPoint { x: n.x + 1, y: n.y }, &mut list);
            }
            i += 1;
        }
        if list.is_empty() {
            return None;
        }
        let mut r = new_region(GridRect { x1, y1, x2, y2 }, false);
        for n in &list {
            let dx = n.x.wrapping_sub(x1).cast_unsigned();
            let dy = n.y.wrapping_sub(y1).cast_unsigned();
            r.rows[dx as usize][(dy >> 5) as usize] |= 1 << (dy & 31);
        }
        Some(r)
    }

    /// Computes the selected area and marks it. It normalizes the two drag corners into the region and clears the highlights.
    /// It calls the zone manager's `PlaceZone` as a test, using the drag region (or the full rectangle) and collecting the cost and reason. Lots in the set are checked: with a building, it sets highlight 5 and counts them; without one, it sets the flag if the building type is non-zero.
    /// If placement failed, it plays the error sound and marks the selection with the error flag. It shows the reason text on the cursor if it changed. For undo with reason 1, it shows the cost indicator; otherwise it clears the cost indicator.
    /// If placement passed, it uses the zone's drag colour, plays the drag sound, gets the zone texture, and clears current selections. It shows the cost and the lot-count text (`%d`) with `counted + (flag && counted == 0)`, or clears the text.
    /// It then marks the area. Undo marks cell by cell, from the rectangle or the region's bits. Type 14 uses the region's bits from `PlaceZone`. Other types use `HighlightParcels`. Returns the `PlaceZone` result.
    pub fn compute_and_mark_selected_area(&self) -> bool {
        let r = self.st.borrow().last_region;
        let sel = GridRect {
            x1: if r.x1 <= r.x2 { r.x1 } else { r.x2 },
            y1: if r.y1 <= r.y2 { r.y1 } else { r.y2 },
            x2: if r.x1 < r.x2 { r.x2 } else { r.x1 },
            y2: if r.y1 < r.y2 { r.y2 } else { r.y1 },
        };
        self.st.borrow_mut().sel = sel;
        self.clear_highlights();
        let mut cost: i64 = 0;
        let mut reason: i32 = 0;
        let mut local = new_region(sel, true);
        let mut flood = self.flood.borrow_mut();
        let has_flood = flood.is_some();
        let region: &mut CellRegion<i32> = match flood.as_mut() {
            Some(f) => f,
            None => &mut local,
        };
        let zt = self.st.borrow().zone_type;
        let zm = self.zone_manager.borrow().clone().expect("+0x50 zone manager (the original does not test)");
        let ok = {
            let mut set = self.highlighted.borrow_mut();
            zm.place_zone(
                region,
                zt.cast_signed(),
                false,
                false,
                true,
                has_flood,
                zt != 0,
                Some(&mut cost),
                Some(&mut reason),
                Some(&mut set),
            )
        };
        let lots: Vec<_> = self.highlighted.borrow().iter().map(|l| l.0.clone()).collect();
        let mut counted: i32 = 0;
        let mut flag = false;
        for lot in &lots {
            match lot.get_building() {
                Some(b) => {
                    b.as_occupant().set_highlight(5, false);
                    counted += 1;
                }
                None => {
                    if lot.get_building_type(false) != 0 {
                        flag = true;
                    }
                }
            }
        }
        let tv = self.terrain_view();
        let v = self.view3d();
        if !ok {
            self.play_zone_sound(&ZONE_DRAG_ERROR_SOUND);
            let mut s = self.st.borrow().sel;
            tv.mark_selected_rect(&mut s, TerrainHilightColorType(0), true);
            self.st.borrow_mut().sel = s;
            let mut msg = EngineString::new();
            self.get_failure_reason_string(reason, &mut msg);
            if self.st.borrow().cursor_text.as_str() != msg.as_str() {
                self.st.borrow_mut().cursor_text = EngineString::from_str(msg.as_str());
                let shown = EngineString::from_str(self.st.borrow().cursor_text.as_str());
                v.set_cursor_text(ZONE_CURSOR_TEXT_ID, 0, None, Some(&shown), View3DWin_CursorTextIcon(1));
            }
            if zt == 0 && reason == 1 {
                v.set_cost_indicator_with_cost(cost.trunc::<u32>(), 0);
            } else {
                v.clear_cost_indicator(false);
            }
            return ok;
        }
        let color = zm.get_zone_drag_color(0).trunc::<u8>();
        self.play_zone_sound(&ZONE_DRAG_SOUND);
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        zm.get_texture_for_zone(zt.cast_signed(), &mut key);
        tv.clear_current_selections();
        v.set_cost_indicator(cost.trunc::<u32>());
        let n = counted + i32::from(flag && counted == 0);
        if n == 0 {
            self.st.borrow_mut().cursor_text = EngineString::new();
            v.clear_cursor_text(ZONE_CURSOR_TEXT_ID);
        } else {
            let fmt =
                crate::app_statics::sl_string_load(FAILURE_REASON_GROUP, LOT_COUNT_TEXT_ID, true).unwrap_or_default();
            let s = EngineString::from_str(&sprintf_int(&fmt, n));
            if self.st.borrow().cursor_text.as_str() != s.as_str() {
                self.st.borrow_mut().cursor_text = EngineString::from_str(s.as_str());
                v.set_cursor_text(ZONE_CURSOR_TEXT_ID, 0, None, Some(&s), View3DWin_CursorTextIcon(1));
            }
        }
        let mark = |x: i32, y: i32| {
            tv.mark_selected_textured_point(
                &GridPoint { x, y },
                &key,
                0,
                false,
                TerrainHilightColorType(4),
                color,
                false,
            );
        };
        if zt == 0 {
            if has_flood {
                let b = region.bounds;
                for y in b.y1..=b.y2 {
                    for x in b.x1..=b.x2 {
                        if region_has(region, x, y) {
                            mark(x, y);
                        }
                    }
                }
            } else {
                for y in sel.y1..=sel.y2 {
                    for x in sel.x1..=sel.x2 {
                        mark(x, y);
                    }
                }
            }
        } else if zt == 14 {
            for y in sel.y1..=sel.y2 {
                for x in sel.x1..=sel.x2 {
                    if region_has(region, x, y) {
                        mark(x, y);
                    }
                }
            }
        } else {
            zone_developer().highlight_parcels(region, ZoneManager_ZoneType(zt), None, None);
        }
        ok
    }

    /// Updates the cursor each tick. When the cursor is on the click cell, it waits 750 ms without a region. Then it flood-fills from the click cell. Unless it is the undo-zone case, it asks the zone developer to highlight parcels and replaces the region with the result. Then it computes the selected area.
    /// When the cursor is off the click cell, it resets the timer and erases the region.
    pub fn do_cursor_update(&self) {
        let r = self.st.borrow().last_region;
        if r.x2 == r.x1 && r.y2 == r.y1 {
            if self.st.borrow().still_time_ms > 750.0 && self.flood.borrow().is_none() {
                let f = self.flood_fill_region(&GridPoint { x: r.x2, y: r.y2 });
                let some = f.is_some();
                *self.flood.borrow_mut() = f;
                let zt = self.st.borrow().zone_type;
                if some && zt != 0 {
                    let start = GridPoint { x: r.x1, y: r.y1 };
                    let mut out = None;
                    {
                        let f = self.flood.borrow();
                        zone_developer().highlight_parcels(
                            f.as_ref().unwrap(),
                            ZoneManager_ZoneType(zt),
                            Some(&start),
                            Some(&mut out),
                        );
                    }
                    *self.flood.borrow_mut() = out;
                }
                self.compute_and_mark_selected_area();
            }
            return;
        }
        self.st.borrow_mut().still_time_ms = 0.0;
        let f = self.flood.borrow_mut().take();
        drop(f);
    }

    /// Returns false if the control is not initialized.
    /// For message `0x277a9364`, it shows the grid helper only when the grid is off and no drag is in progress.
    /// For message `0x86ad10ee`, it adds the message's integer data, reinterpreted as a float, to the timer, then runs the cursor update.
    /// Returns true for all other messages.
    pub fn do_message(&self, msg: &dyn framework::message2::Message2) -> bool {
        if !self.base.initialized.get() {
            return false;
        }
        msg::match_msg!(msg {
            msg::ZoneNotification(_) => {
                let show = if self.terrain_view().get_display_grid_flag() { false } else { !self.st.borrow().dragging };
                self.grid.show_effect(show);
            }
            msg::AnimationTick(_) => {
                let d = f32::from_bits(msg.get_data(3).trunc::<u32>());
                let v = d + self.st.borrow().still_time_ms;
        self.st.borrow_mut().still_time_ms = v;
                self.do_cursor_update();
            }
            _ => {}
        });
        true
    }

    /// Handles a key press, only when on top. Esc (27) while dragging ends input and returns true. Another key while dragging updates the modifiers and recomputes the selection.
    /// Returns false otherwise.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) {
            return false;
        }
        if vkey == 27 {
            if !self.st.borrow().dragging {
                return false;
            }
            self.end_input();
            return true;
        }
        if !self.st.borrow().dragging {
            return false;
        }
        self.set_developer_options(modifiers);
        self.compute_and_mark_selected_area();
        false
    }

    /// When on top and dragging, updates the modifiers and recomputes the selection. Always returns false.
    pub fn on_key_up(&self, _vkey: u32, modifiers: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) || !self.st.borrow().dragging {
            return false;
        }
        self.set_developer_options(modifiers);
        self.compute_and_mark_selected_area();
        false
    }

    /// Ends the drag if one is active. It clears the drag flag, releases mouse capture, and removes the tick subscription.
    /// It erases the region, clears the cost indicator, and clears the cursor text and string. It then clears highlights, hides the grid effect, and clears the current selections on the view.
    pub fn end_input(&self) {
        if self.st.borrow().dragging {
            self.st.borrow_mut().dragging = false;
            self.base.release_capture();
            let t = self.target.borrow().clone();
            atm().remove_tickable_object(t.as_ref(), u32::MAX);
        }
        let f = self.flood.borrow_mut().take();
        drop(f);
        let v = self.view3d();
        v.clear_cost_indicator(false);
        if !self.st.borrow().cursor_text.as_str().is_empty() {
            v.clear_cursor_text(ZONE_CURSOR_TEXT_ID);
            self.st.borrow_mut().cursor_text = EngineString::new();
        }
        self.clear_highlights();
        self.grid.show_effect(false);
        let tv = self.terrain_view.borrow().clone();
        if let Some(tv) = tv {
            tv.clear_current_selections();
        }
    }

    /// Handles the left button press. It sets the options from the modifiers. Without a view, it returns false. It stops the effect if it is on.
    /// If picking the terrain fails, it returns true. Otherwise it plays the click sound, starts dragging, stops keyboard scrolling, and captures the mouse.
    /// It sets the click and current cells to the picked position divided by the cell width (truncated). It turns off automatic cell cursor updates, computes the selected area, subscribes to the tick, resets the timer, clears the region, and hides the grid effect.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        self.set_developer_options(modifiers);
        let mut p = [0.0f32; 3];
        let v = self.base.view3d.borrow().clone();
        let Some(v) = v else { return false };
        let e = self.outline.borrow().clone();
        if let Some(e) = e
            && e.is_started()
        {
            e.stop(VisualEffectTransitionType(0));
        }
        if !v.pick_terrain(x, y, &mut p, false) {
            return true;
        }
        self.play_zone_sound(&ZONE_CLICK_SOUND);
        self.st.borrow_mut().dragging = true;
        v.kill_keyboard_scrolling();
        self.base.set_capture();
        let cw = self.st.borrow().cell_width;
        let cx = cvtt(p[0] / cw);
        let cz = cvtt(p[2] / cw);
        self.st.borrow_mut().last_region = GridRect { x1: cx, y1: cz, x2: cx, y2: cz };
        let v = self.terrain_view().set_automatic_cell_cursor_update_status(false);
        self.st.borrow_mut().prev_auto_cell_cursor_update = v;
        self.compute_and_mark_selected_area();
        let t = self.target.borrow().clone();
        atm().add_tickable_object(t.as_ref(), ZONE_TICK_MASK);
        self.st.borrow_mut().still_time_ms = 0.0;
        let f = self.flood.borrow_mut().take();
        drop(f);
        self.grid.show_effect(false);
        true
    }

    /// Handles mouse movement. It sets the options. If picking fails, it hides the grid effect and returns false.
    /// Otherwise it sets the grid helper's position, and shows it only when the grid is off and no drag is in progress.
    /// With the effect present, it moves the effect's source transform to the cell's centre, in double precision: `floor(p / w) * w + 0.5 * w`, with the pick's y and scale `w`. The flags are 2 and 1 if `w == 1`, otherwise 3. The effect is turned on only when not dragging.
    /// Without a drag, it returns false. Without the button flag `0x10`, it ends input.
    /// On a new cell, it records the cell, updates the cursor and computes the selected area. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        self.set_developer_options(modifiers);
        let mut p = [0.0f32; 3];
        let v = self.view3d();
        if !v.pick_terrain(x, y, &mut p, false) {
            self.grid.show_effect(false);
            return false;
        }
        self.grid.set_position(&Vector3 { x: p[0], y: p[1], z: p[2] });
        let show = if self.terrain_view().get_display_grid_flag() { false } else { !self.st.borrow().dragging };
        self.grid.show_effect(show);
        let e = self.outline.borrow().clone();
        if let Some(e) = e {
            let w = self.st.borrow().cell_width;
            let wd = f64::from(w);
            let half = 0.5 * wd;
            let cx = ((f64::from(p[0]) / wd).floor() * wd + half).to_f32_lossy();
            let cz = ((f64::from(p[2]) / wd).floor() * wd + half).to_f32_lossy();
            let mut t = Transform { generation: 2, flags: if w == 1.0 { 1 } else { 3 }, ..Transform::default() };
            t.rot.rows[0].x = 1.0;
            t.rot.rows[1].y = 1.0;
            t.rot.rows[2].z = 1.0;
            t.trans_scale = [cx, p[1], cz, w];
            e.set_source_transform(&t);
            let dragging = self.st.borrow().dragging;
            let started = e.is_started();
            if dragging {
                if started {
                    e.stop(VisualEffectTransitionType(0));
                }
            } else if !started {
                e.start(VisualEffectTransitionType(0));
            }
        }
        if !self.st.borrow().dragging {
            return false;
        }
        if modifiers & 0x10 == 0 {
            self.end_input();
            return true;
        }
        let w = self.st.borrow().cell_width;
        let cx = cvtt(p[0] / w);
        let cz = cvtt(p[2] / w);
        let mut r = self.st.borrow().last_region;
        if r.x2 == cx && r.y2 == cz {
            return true;
        }
        r.x2 = cx;
        r.y2 = cz;
        self.st.borrow_mut().last_region = r;
        self.do_cursor_update();
        self.compute_and_mark_selected_area();
        true
    }

    /// Handles left button release. It sets the options. Without a drag, it returns false. With a pick, it records the cell.
    /// It computes the selected area. If that failed, it plays the error sound. If it passed, it plays the plop sound and places the zone: the full rectangle with flags 0 and 0, or the region from the set bit with 1 and 1. It then clears the cost indicator with the result.
    /// Then it clears the cursor text and string and clears highlights. It turns the effect on and shows the grid helper if the grid is off. It clears current selections, restores automatic cell cursor updates, and unsubscribes from the tick.
    /// Finally it erases the region, releases capture, resets the dragging flag, and returns true.
    pub fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        self.set_developer_options(modifiers);
        if !self.st.borrow().dragging {
            return false;
        }
        let mut p = [0.0f32; 3];
        let v = self.view3d();
        if v.pick_terrain(x, y, &mut p, false) {
            let w = self.st.borrow().cell_width;
            let mut r = self.st.borrow().last_region;
            r.x2 = cvtt(p[0] / w);
            r.y2 = cvtt(p[2] / w);
            self.st.borrow_mut().last_region = r;
        }
        let zt = ZoneManager_ZoneType(self.st.borrow().zone_type);
        if self.compute_and_mark_selected_area() {
            self.play_zone_sound(&ZONE_PLOP_SOUND);
            let placed = if self.flood.borrow().is_none() {
                let mut local = new_region(self.st.borrow().sel, true);
                self.place_zone(zt, &mut local, false, false, None, None)
            } else {
                let mut f = self.flood.borrow_mut();
                self.place_zone(zt, f.as_mut().unwrap(), true, true, None, None)
            };
            v.clear_cost_indicator(placed != 0);
        } else {
            self.play_zone_sound(&ZONE_DRAG_ERROR_SOUND);
        }
        v.clear_cursor_text(ZONE_CURSOR_TEXT_ID);
        self.st.borrow_mut().cursor_text = EngineString::new();
        self.clear_highlights();
        let e = self.outline.borrow().clone();
        if let Some(e) = e
            && !e.is_started()
        {
            e.start(VisualEffectTransitionType(0));
        }
        let tv = self.terrain_view();
        self.grid.show_effect(!tv.get_display_grid_flag());
        tv.clear_current_selections();
        tv.set_automatic_cell_cursor_update_status(self.st.borrow().prev_auto_cell_cursor_update);
        let t = self.target.borrow().clone();
        atm().remove_tickable_object(t.as_ref(), ZONE_TICK_MASK);
        let f = self.flood.borrow_mut().take();
        drop(f);
        self.base.release_capture();
        self.st.borrow_mut().dragging = false;
        true
    }
}

impl Object for ViewInputControlZone {
    // The interface lookup and `AddRef` are inherited from the base control.
    crate::com_macros::view_input_control_faces!(ViewInputControlZone);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Release uses the base class's release logic, together with this class's shutdown.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlZone);

/// The message target of a view input control, as its own small object:
/// the message server keeps a strong `TargetRef`, and this one holds the control only weakly,
/// so the control is not kept alive by its own subscription.
/// Messages after the control is gone return false.
pub struct WeakControlTarget(pub Box<dyn Fn(&framework::message2::MessageRef) -> bool>);

impl framework::message2::MessageTarget2Interface for WeakControlTarget {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        (self.0)(msg)
    }
}

/// Builds the target of `rc` from its `DoMessage`.
pub fn weak_control_target<T: 'static>(rc: &Rc<T>, f: fn(&T, &framework::message2::MessageRef) -> bool) -> TargetRef {
    let w = Rc::downgrade(rc);
    Rc::new(WeakControlTarget(Box::new(move |m| w.upgrade().is_some_and(|t| f(&t, m)))))
}

// P-tools: the tool built as a COM object with its message target.
impl ViewInputControlZone {
    /// `new` in an Rc, with `target` (the message target) pointing back at it weakly:
    /// what the view gets when it creates a new control.
    pub fn new_rc(zone_type: ZoneManager_ZoneType) -> Rc<Self> {
        let rc = Self::new(zone_type).into_rc();
        let t = crate::view_input_control_zone::weak_control_target(&rc, |t, m| t.do_message(&**m));
        *rc.target.borrow_mut() = Some(t);
        rc
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

/// ViewInputControlInterface of `ViewInputControlZone`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlZone {
    fn init(&self) -> bool {
        ViewInputControlZone::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlZone::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, window: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlZone::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlZone::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlZone::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlZone::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlZone::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlZone::on_mouse_exit(self)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod tests_p_tools;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<ZoneState>();
    }

    #[test]
    fn initial_state_holds_zone_type_and_is_idle() {
        let c = ViewInputControlZone::new(ZoneManager_ZoneType(3));
        let st = c.st.borrow();
        assert_eq!(st.zone_type, 3);
        assert!(!st.dragging);
        assert!(!st.prev_auto_cell_cursor_update);
        assert_eq!(st.still_time_ms, 0.0);
        assert!(st.cursor_text.as_str().is_empty());
    }
}
