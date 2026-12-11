//! Opens the tool's panels through the UI script service ([`av_lib::utility::ui_script_service`]).

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

/// Layout key group: type 0, group 0x96a006b0.
pub const UI_SCRIPT_GROUP: u32 = 0x96a0_06b0;

/// Without the script service this returns `false`. Otherwise the key {0, 0x96a006b0, instance} goes to the service's create-window call with the parent and the ID. The result is whether the created window answers `iid`.
pub fn create_window_from_script_key(
    instance: u32,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
    iid: u32,
    out: &mut Option<Rc<dyn WinInterface>>,
) -> bool {
    let Some(service) = ::av_lib::utility::ui_script_service() else { return false };
    let key = PersistResourceKey { type_id: 0, group_id: UI_SCRIPT_GROUP, instance_id: instance };
    *out = service.create_window_from_script(&key, parent, id).filter(|w| w.query_interface(iid));
    out.is_some()
}

// Only the members the ported methods read. The tool (`tool`) is the network tool the UI drives.

/// NetworkToolUI (the members of R8-O0-27's and R9-O0-26's methods).
#[derive(Default)]
pub struct NetworkToolUI {
    /// Self handle to this object (the message target the tick manager keeps, the window procedure
    /// the bridge dialog gets),
    /// handed out from `&self` methods no `Rc` reaches.
    pub me: RefCell<std::rc::Weak<NetworkToolUI>>,
    /// The network tool.
    pub tool: std::cell::RefCell<Option<Rc<dyn av_iface::NetworkToolInterface>>>,
    /// The sound system, held with a counted reference.
    pub sound: RefCell<Option<Rc<dyn av_iface::sl::SndSysInterface>>>,
    /// The view, attached to without taking a counted reference.
    pub view: RefCell<Option<Rc<dyn View3DWinInterface>>>,
    /// Plain-data state, see [`NetworkToolUiState`].
    pub(crate) st: RefCell<NetworkToolUiState>,
    pub is_active: std::cell::Cell<bool>,
    /// The bool `LiesOnSegment` passes to `DrawNetworkLine`.
    pub draw_line_flag: std::cell::Cell<u8>,
    /// The anchor points (a list of points).
    pub anchors: RefCell<Vec<GridPoint<u32>>>,
    /// The failure reason shown in the cursor text, as a string.
    pub failure_reason: RefCell<String>,
    /// A list of bridge entries.
    pub bridges: RefCell<Vec<BridgeEntry>>,
    /// The network type `LiesOnSegment` passes to `DrawNetworkLine`.
    pub network_type: std::cell::Cell<u32>,
    /// The tool's placement parameters, fetched during `init`. They include the minimum step count for each zoom level.
    pub params: RefCell<NetworkToolPlacementParams>,
    /// The bridge dialog. The original keeps a COM pointer and gets its window through a method on
    /// it; the port keeps that window.
    pub bridge_dialog: RefCell<Option<Rc<dyn WinInterface>>>,
}

/// Plain-data state of [`NetworkToolUI`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug, Default)]
pub(crate) struct NetworkToolUiState {
    /// The time of the last anchor change, in milliseconds of the system clock.
    pub(crate) last_anchor_change_ms: i32,
    /// Set once init has run; shutdown clears it.
    pub(crate) inited: bool,
    /// Cleared along with the byte before it by the placement abort's 16-bit store.
    pub(crate) is_dragging: bool,
    /// The preview must be updated on the next tick (`DoMessage`).
    pub(crate) preview_pending: bool,
    /// The major bridge is a land bridge (`OnMouseUpL`; `UpdateIndicators` reads it).
    pub(crate) major_bridge_is_land: bool,
    /// The terrain view's automatic cell cursor update status to restore.
    pub(crate) saved_cursor_update_status: bool,
    /// The placement params byte, set by Init.
    pub(crate) params_byte_24: u8,
    /// The picked y of the mouse-down cell (`OnMouseDownL`'s `ScreenToCell` output).
    pub(crate) mouse_down_y: f32,
    /// The picked y while dragging (`OnMouseMove`'s `ScreenToCell` output and plane height).
    pub(crate) drag_picked_y: f32,
    /// The last cell under the mouse (its x and z; (-1, -1) after `OnMouseDownL`).
    pub(crate) current_cell: GridPoint<u32>,
    /// The cell where the drag started (`OnMouseDownL`).
    pub(crate) drag_start_cell: GridPoint<u32>,
    /// The preferred bridge.
    pub(crate) preferred_bridge: i32,
    /// The chosen bridge's altitude.
    pub(crate) chosen_bridge_altitude: f32,
    /// The altitude offset.
    pub(crate) altitude_offset: f32,
    /// The bridge altitude, `chosen_bridge_altitude` plus `altitude_offset`.
    pub(crate) bridge_altitude_override: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NetworkToolUiState>();
};

impl NetworkToolUI {
    #[inline]
    pub(crate) fn last_anchor_change_ms_get(&self) -> i32 {
        self.st.borrow().last_anchor_change_ms
    }
    #[inline]
    pub(crate) fn last_anchor_change_ms_set(&self, v: i32) {
        self.st.borrow_mut().last_anchor_change_ms = v;
    }
    #[inline]
    pub(crate) fn inited_get(&self) -> bool {
        self.st.borrow().inited
    }
    #[inline]
    pub(crate) fn inited_set(&self, v: bool) {
        self.st.borrow_mut().inited = v;
    }
    #[inline]
    pub(crate) fn is_dragging_get(&self) -> bool {
        self.st.borrow().is_dragging
    }
    #[inline]
    pub(crate) fn is_dragging_set(&self, v: bool) {
        self.st.borrow_mut().is_dragging = v;
    }
    #[inline]
    pub(crate) fn preview_pending_get(&self) -> bool {
        self.st.borrow().preview_pending
    }
    #[inline]
    pub(crate) fn preview_pending_set(&self, v: bool) {
        self.st.borrow_mut().preview_pending = v;
    }
    #[inline]
    pub(crate) fn major_bridge_is_land_get(&self) -> bool {
        self.st.borrow().major_bridge_is_land
    }
    #[inline]
    pub(crate) fn major_bridge_is_land_set(&self, v: bool) {
        self.st.borrow_mut().major_bridge_is_land = v;
    }
    #[inline]
    pub(crate) fn saved_cursor_update_status_get(&self) -> bool {
        self.st.borrow().saved_cursor_update_status
    }
    #[inline]
    pub(crate) fn saved_cursor_update_status_set(&self, v: bool) {
        self.st.borrow_mut().saved_cursor_update_status = v;
    }
    #[inline]
    pub(crate) fn params_byte_24_get(&self) -> u8 {
        self.st.borrow().params_byte_24
    }
    #[inline]
    pub(crate) fn params_byte_24_set(&self, v: u8) {
        self.st.borrow_mut().params_byte_24 = v;
    }
    #[inline]
    pub(crate) fn mouse_down_y_get(&self) -> f32 {
        self.st.borrow().mouse_down_y
    }
    #[inline]
    pub(crate) fn mouse_down_y_set(&self, v: f32) {
        self.st.borrow_mut().mouse_down_y = v;
    }
    #[inline]
    pub(crate) fn drag_picked_y_get(&self) -> f32 {
        self.st.borrow().drag_picked_y
    }
    #[inline]
    pub(crate) fn drag_picked_y_set(&self, v: f32) {
        self.st.borrow_mut().drag_picked_y = v;
    }
    #[inline]
    pub(crate) fn current_cell_get(&self) -> GridPoint<u32> {
        self.st.borrow().current_cell
    }
    #[inline]
    pub(crate) fn current_cell_set(&self, v: GridPoint<u32>) {
        self.st.borrow_mut().current_cell = v;
    }
    #[inline]
    pub(crate) fn drag_start_cell_get(&self) -> GridPoint<u32> {
        self.st.borrow().drag_start_cell
    }
    #[inline]
    pub(crate) fn drag_start_cell_set(&self, v: GridPoint<u32>) {
        self.st.borrow_mut().drag_start_cell = v;
    }
    #[inline]
    pub(crate) fn preferred_bridge_get(&self) -> i32 {
        self.st.borrow().preferred_bridge
    }
    #[inline]
    pub(crate) fn preferred_bridge_set(&self, v: i32) {
        self.st.borrow_mut().preferred_bridge = v;
    }
    #[inline]
    pub(crate) fn chosen_bridge_altitude_get(&self) -> f32 {
        self.st.borrow().chosen_bridge_altitude
    }
    #[inline]
    pub(crate) fn chosen_bridge_altitude_set(&self, v: f32) {
        self.st.borrow_mut().chosen_bridge_altitude = v;
    }
    #[inline]
    pub(crate) fn altitude_offset_get(&self) -> f32 {
        self.st.borrow().altitude_offset
    }
    #[inline]
    pub(crate) fn altitude_offset_set(&self, v: f32) {
        self.st.borrow_mut().altitude_offset = v;
    }
    #[inline]
    pub(crate) fn bridge_altitude_override_get(&self) -> f32 {
        self.st.borrow().bridge_altitude_override
    }
    #[inline]
    pub(crate) fn bridge_altitude_override_set(&self, v: f32) {
        self.st.borrow_mut().bridge_altitude_override = v;
    }
}

/// A bridge entry: the bridge id and its altitude (8 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BridgeEntry {
    pub id: i32,
    pub altitude: f32,
}

/// Plop sound played on placement, one entry per network type.
pub const K_NETWORK_PLOP_SOUND: [u32; 13] = [
    0x6a5e_c1d8,
    0x6a5e_c1ae,
    0x6a5e_c1d8,
    0x6a5e_c1d8,
    0x8a5e_c185,
    0x0a5e_c4f2,
    0x6a5e_c1d8,
    0x0a5e_c22a,
    0x6a5e_c1ae,
    0x6a5e_c1ae,
    0x6a5e_c1d8,
    0x6a5e_c1d8,
    0x6a5e_c1d8,
];
/// The cursor text id of the tool (`-372736128`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const NETWORK_TOOL_CURSOR_TEXT: u32 = (-372736128i32) as u32;
/// The tick message `DoMessage` answers (`-2035478290`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_ANIMATION_TICK: u32 = (-2035478290i32) as u32;
/// The bridge dialog's buttons: OK (place), Cancel, and the first bridge (`0xa1000`).
pub const BRIDGE_DIALOG_OK: u32 = 0x2000;
pub const BRIDGE_DIALOG_CANCEL: u32 = 0x2001;
pub const BRIDGE_BUTTON_FIRST: u32 = 0xa1000;
/// The IID `OnButtonActivated` asks the bridge buttons for (34832).
pub const IID_BRIDGE_BUTTON: u32 = 0x8810;

/// The sound system call `DoPlacement` uses to play the plop, with arguments (1, sound, 0, 0, 0).
/// The sound pointer in av_iface is `dyn Any`; the sound system installed there answers this trait.
pub trait ToolUISoundSystem {
    fn play_slot10(&self, a: u32, sound: u32, b: u32, c: u32, d: u32);
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// The shared animation tick manager. Its av_lib accessor is still pending.
fn atm() -> Rc<dyn AnimationTickManagerInterface> {
    ::av_lib::sl_accessor::atm_typed().expect("SL::ATM() (null call in the original)")
}

/// Returns the terrain view. Callers assume it is never null, since a null one crashes.
fn terrain_view() -> Rc<dyn TerrainViewInterface> {
    ::av_lib::sl_accessor::terrain_view().expect("SL::TerrainView() (null call in the original)")
}

/// Formats an amount as money text, using language utility 0 from av_win's value support. The utility is not checked for presence, so a missing one panics here.
fn make_money_string(v: i64, out: &mut EngineString) {
    struct Lu(Rc<dyn av_win::controls::value_support::LanguageUtility>);
    impl ::av_lib::utility::LanguageUtilityMoney for Lu {
        fn make_money_string(&self, v: i64, out: &mut EngineString, sym: Option<&EngineString>) -> bool {
            let mut s = String::new();
            let r = self.0.make_money_string(v, &mut s, sym.map(av_iface::EngineString::to_char));
            *out = EngineString::from_str(&s);
            r
        }
    }
    let lu = Lu(av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)"));
    let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&lu), ..Default::default() };
    ::av_lib::utility::format_money_string(v, out, &svc);
}

/// The bridge button image: the buffer loaded for the group and instance (color type 1).
/// The av_lib buffer holds a `graphic::buffer::BufferInterface`, and the button takes av_win's `av_win::draw::BufferInterface`. The same buffer goes through `av_win::graphic_bind::GBuf`, a wrapper that only forwards. The two crates keep their own copy of the buffer interface, so the structure differs.
fn bridge_bitmap(group: u32, instance: u32) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    let b = ::av_lib::sl_buffer::SLBuffer::from_ids(0, group, instance, 1, false);
    b.buffer.clone().map(|g| Rc::new(av_win::graphic_bind::GBuf(g)) as Rc<dyn av_win::draw::BufferInterface>)
}

/// Intersects a screen point (x, y) with a plane `height` units above the ground. Returns false (and no point) when there is no view, renderer or view utilities.
/// The screen height of one unit is measured by projecting the origin and the unit up point. y is shifted by that unit times `height`,
/// truncated toward zero. The ground-plane intersection of (x, y') is then lifted by `height` on y, and false is returned when there is none.
/// Unlike the original game, the view utilities come from the static-class accessor rather than through the renderer.
/// Only the renderer's null check is kept.
pub fn get_viewport_point_intersection_with_plane(
    view: Option<&Rc<dyn View3DWinInterface>>,
    x: i32,
    y: i32,
    height: f32,
    out: &mut [f32; 3],
) -> bool {
    let Some(view) = view else { return false };
    let Some(r) = view.get_renderer() else { return false };
    if r.get_view_utilities().is_none() {
        return false;
    }
    let vu = ctx().view_utility_statics();
    let mut a = [0.0f32, 0.0, 0.0];
    let mut b = [0.0f32, 1.0, 0.0];
    vu.project_point_to_viewport_coordinates(&mut a);
    vu.project_point_to_viewport_coordinates(&mut b);
    let yy = cvttss2si(y.to_f32_lossy() - (b[1] - a[1]) * height);
    if !vu.get_viewport_point_intersection_with_ground_plane(x, yy, out) {
        return false;
    }
    out[1] += height;
    true
}

/// Chooses which plane, if any, replaces the terrain pick. `picked` is the picked height, or `None` when the terrain pick missed.
/// A hit without `clamp` keeps the pick (`Some(None)`). With `clamp`, a pick below `min` gives the plane at `min`, a pick above `max` gives the plane at `max`, and otherwise the pick stays.
/// A miss uses the plane at `fallback` when clamping; otherwise the call fails (`None`).
pub fn screen_to_cell_plane(
    picked: Option<f32>,
    clamp: bool,
    fallback: f32,
    min: f32,
    max: f32,
) -> Option<Option<f32>> {
    match picked {
        Some(_) if !clamp => Some(None),
        Some(y) if min > y => Some(Some(min)),
        Some(y) if y > max => Some(Some(max)),
        Some(_) => Some(None),
        None if clamp => Some(Some(fallback)),
        None => None,
    }
}

/// Returns the direction (0..7) of the one-cell step from `a` to `b`, using wrapping 32-bit deltas.
/// A straight step with dz == 0 gives 4 when dx > 0, else 0. A straight step with dx == 0 gives 2 when dz < 0, else 6.
/// A diagonal step, where the absolute difference of |dx| and |dz| is at most 1, gives 5 or 1 when dx and dz have the same sign, and 3 or 7 otherwise, chosen by the sign of dx. Anything else gives -1.
pub fn is_one_segment(a: &av_iface::types::GridPoint<u32>, b: &av_iface::types::GridPoint<u32>) -> i32 {
    let dx = b.x.wrapping_sub(a.x).cast_signed();
    let dz = b.y.wrapping_sub(a.y).cast_signed();
    if dz == 0 {
        return if dx > 0 { 4 } else { 0 };
    }
    if dx == 0 {
        return ((dz >> 31) & -4) + 6;
    }
    let d = dx.wrapping_abs().wrapping_sub(dz.wrapping_abs()).wrapping_abs();
    if d > 1 {
        return -1;
    }
    let sx = if dx > 0 { 1 } else { -1 };
    let sz = if dz > 0 { 1 } else { -1 };
    if sx == sz { 1 + 4 * i32::from(dx > 0) } else { 3 + 4 * i32::from(dx <= 0) }
}

impl NetworkToolUI {
    fn tool(&self) -> Rc<dyn av_iface::NetworkToolInterface> {
        self.tool.borrow().clone().expect("cSC4NetworkToolUI+0x28 (null call in the original)")
    }

    /// Whether the tool is active.
    pub fn is_active(&self) -> bool {
        self.is_active.get()
    }

    /// The view input control id, as reported by the tool.
    pub fn view_input_control_id(&self) -> i32 {
        self.tool().view_input_control_id()
    }

    /// The cursor id, as reported by the tool.
    pub fn cursor_id(&self) -> i32 {
        self.tool().cursor_id()
    }

    /// The base id of the directional cursors, as reported by the tool.
    pub fn directional_cursor_base(&self) -> i32 {
        self.tool().directional_cursor_base()
    }

    /// Writes the pen width into `w` and `h`, as reported by the tool.
    pub fn pen_width(&self, w: &mut i32, h: &mut i32) {
        self.tool().pen_width(w, h);
    }

    /// False when `p` lies outside the bounding box of `a` and `b`.
    /// Otherwise the tool draws the line between `a` and `b`, and `p` must be one of the dragged cells (found by linear search).
    pub fn lies_on_segment(
        &self,
        p: &av_iface::types::GridPoint<u32>,
        a: &av_iface::types::GridPoint<u32>,
        b: &av_iface::types::GridPoint<u32>,
    ) -> bool {
        let (minx, maxx) = (a.x.min(b.x), a.x.max(b.x));
        let (miny, maxy) = (a.y.min(b.y), a.y.max(b.y));
        if maxy < p.y || maxx < p.x || minx > p.x || miny > p.y {
            return false;
        }
        let mut l88 = *a;
        let mut l80 = *b;
        let tool = self.tool();
        tool.draw_network_line(
            &mut l88,
            &mut l80,
            self.draw_line_flag.get() != 0,
            av_iface::NetworkManager_eNetworkType(self.network_type.get()),
        );
        let mut cells = Vec::new();
        tool.get_dragged_cells(&mut cells);
        cells.iter().any(|c| c.x == p.x && c.y == p.y)
    }

    /// With at least three dragged cells, takes the step from the third-last cell to the last one: (dx, dz), in 32 bits. A zero step gives -1.
    /// Otherwise the angle atan2(dx, -dz) is mapped to an octant 0..7 using the low three bits of a float rounding trick. Fewer than three cells give -1.
    /// Uses the double-precision atan2 from `framework::x86_libm`.
    pub fn last_drag_direction(&self) -> i32 {
        let mut cells: Vec<av_iface::types::GridPoint<u32>> = Vec::new();
        self.tool().get_dragged_cells(&mut cells);
        let n = cells.len();
        if n < 3 {
            return -1;
        }
        let dx = cells[n - 1].x.wrapping_sub(cells[n - 3].x).cast_signed();
        let dz = cells[n - 1].y.wrapping_sub(cells[n - 3].y).cast_signed();
        if dx | dz == 0 {
            return -1;
        }
        let a = framework::x86_libm::atan2(f64::from(dx.to_f32_lossy()), f64::from(dz.wrapping_neg()));
        let r = (a * 1.2732395447351628_f64).to_f32_lossy() + 12582912.0_f32;
        (r.to_bits() & 7).cast_signed()
    }
}

impl NetworkToolUI {
    /// Creates a default-initialised tool UI wrapped in an `Rc`, with its self-reference set.
    pub fn new_rc() -> Rc<Self> {
        Rc::new_cyclic(|w| {
            let s = Self::default();
            *s.me.borrow_mut() = w.clone();
            s
        })
    }

    fn view(&self) -> Rc<dyn View3DWinInterface> {
        self.view.borrow().clone().expect("cSC4NetworkToolUI+0x38 (null call in the original)")
    }
    fn view_win(&self) -> Rc<dyn WinInterface> {
        self.view().as_igz_win().expect("cISC4View3DWin::AsIGZWin (null call in the original)")
    }
    fn dialog(&self) -> Rc<dyn WinInterface> {
        self.bridge_dialog.borrow().clone().expect("cSC4NetworkToolUI+0x1c0 (null call in the original)")
    }
    fn target(&self) -> framework::message2::TargetRef {
        self.me.borrow().upgrade().expect("cSC4NetworkToolUI (this)")
    }
    /// The bridge dialog leaves the view: `view->AsWin()->ChildDelete(dialog)` and the dialog
    /// reference is released
    /// (`AbortPlacement`, `DoPlacement` and OnButtonActivated(0x2000) share these lines).
    fn close_bridge_dialog(&self) {
        let dlg = self.dialog();
        self.view_win().child_delete(&dlg);
        *self.bridge_dialog.borrow_mut() = None;
    }

    /// Stores the tool and the network type, and marks the UI as inited. Returns true.
    /// Also takes the shared sound service, copies the tool's placement parameters (a null tool panics here), copies one byte of those parameters, and registers with the animation tick manager at priority 255.
    pub fn init(&self, tool: Option<Rc<dyn NetworkToolInterface>>, ty: u32) -> bool {
        self.inited_set(true);
        *self.tool.borrow_mut() = tool.clone();
        self.network_type.set(ty);
        *self.sound.borrow_mut() = ctx().try_ss();
        tool.expect("cISC4NetworkTool (null call in the original)").get_placement_params(&mut self.params.borrow_mut());
        self.params_byte_24_set(self.params.borrow().head[0x24]);
        atm().add_tickable_object(Some(&self.target()), 255);
        true
    }

    /// If inited, unregisters from the animation tick manager (priority 255), aborts any placement and marks the UI as not inited. Always returns true.
    pub fn shutdown(&self) -> bool {
        if !self.inited_get() {
            return true;
        }
        atm().remove_tickable_object(Some(&self.target()), 255);
        self.abort_placement();
        self.inited_set(false);
        true
    }

    /// Does nothing unless active. Otherwise it clears the active and pending-preview flags, closes the bridge dialog, and resets the tool.
    /// It clears the tool's previews and occupant highlights, restores the terrain view's cursor status and clears current selections (the terrain view is fetched each time). It clears the cost indicator and cursor text in the view, then decreases the city's UI lock count.
    pub fn abort_placement(&self) {
        if !self.is_active.get() {
            return;
        }
        self.is_active.set(false);
        self.is_dragging_set(false);
        self.preview_pending_set(false);
        if self.bridge_dialog.borrow().is_some() {
            self.close_bridge_dialog();
        }
        let tool = self.tool();
        tool.reset();
        tool.clear_cell_previews();
        tool.clear_occupant_highlights();
        terrain_view().set_automatic_cell_cursor_update_status(self.saved_cursor_update_status_get());
        terrain_view().clear_current_selections();
        if let Some(v) = self.view.borrow().clone() {
            v.clear_cost_indicator(false);
            v.clear_cursor_text(NETWORK_TOOL_CURSOR_TEXT);
        }
        ctx().city().ui_decrease_lock_count();
    }

    /// Aborts the placement (same as `abort_placement`).
    pub fn cancel_input(&self) {
        self.abort_placement();
    }

    /// Aborts the placement, then stores the view without taking an extra reference.
    pub fn attach_to_view(&self, v: Option<Rc<dyn View3DWinInterface>>) {
        self.abort_placement();
        *self.view.borrow_mut() = v;
    }

    /// Only the animation tick message is handled, and returns true for it. If a preview is pending, it is cleared and redone, and the indicators are updated from the result.
    pub fn do_message_type(&self, ty: u32) -> bool {
        if ty != MSG_ANIMATION_TICK {
            return false;
        }
        if !self.preview_pending_get() {
            return true;
        }
        self.preview_pending_set(false);
        let ok = self.update_preview();
        self.update_indicators(ok);
        true
    }

    /// If the tool has a view id other than 0, pushes it onto the view manager.
    pub fn enter_ui(&self) {
        let id = self.tool().get_tool_view_id();
        if id == 0 {
            return;
        }
        ::av_lib::sl_accessor::view_manager().expect("SL::ViewManager()").push_view(id.cast_unsigned());
    }

    /// Pops the same view id from the view manager.
    pub fn leave_ui(&self) {
        let id = self.tool().get_tool_view_id();
        if id == 0 {
            return;
        }
        ::av_lib::sl_accessor::view_manager().expect("SL::ViewManager()").pop_view(id.cast_unsigned());
    }

    /// Runs a test placement. The tool's failure reason replaces the stored reason, and goes to the cursor text when it changes.
    /// A failed test clears the cost indicator and the tool's valid step count, and returns false. Otherwise the cost goes to the cost indicator and the money text, and the result is whether total funds (64-bit) cover the cost.
    /// With the bridge dialog open, its child 0x3003 gets the money text as caption (empty after a failure).
    pub fn update_preview(&self) -> bool {
        let ok = self.test_placement(true);
        let tool = self.tool();
        let mut reason = EngineString::from_str("");
        tool.get_failure_reason_string(&mut reason);
        if *self.failure_reason.borrow() != reason.as_str() {
            *self.failure_reason.borrow_mut() = reason.as_str().to_string();
            let text = EngineString::from_str(&self.failure_reason.borrow());
            self.view().set_cursor_text(NETWORK_TOOL_CURSOR_TEXT, 0, None, Some(&text), View3DWin_CursorTextIcon(1));
        }
        let mut money = EngineString::from_str("");
        let result = if ok {
            let cost = tool.get_cost_of_solution();
            self.view().set_cost_indicator(cost);
            let funds = ctx().budget_sim().get_total_funds();
            let r = funds >= i64::from(cost);
            make_money_string(i64::from(cost), &mut money);
            r
        } else {
            self.view().clear_cost_indicator(false);
            tool.set_valid_step_count(0);
            false
        };
        if let Some(dlg) = self.bridge_dialog.borrow().clone()
            && let Some(t) = dlg.get_child_window_from_id(0x3003)
        {
            t.set_caption(money.as_str());
        }
        result
    }

    /// Does nothing when the last two anchors are equal, when the valid step count is below the zoom's minimum, when the straight step count is 1..3, when `valid - 1 - straight` is 0..2 (unsigned), or when the step `valid - 1` is not regular.
    /// Otherwise the point is accepted, or the tool's last valid point is used when `valid < total`. The last anchor is dropped. With three or more anchors, the one before it is dropped too when the two preceding segments are one-cell segments in the same or opposite direction.
    /// The point is pushed twice, the change time is recorded, and the anchors are sent to the tool. With fewer than two anchors this panics.
    pub fn update_anchor_point(&self, p: &GridPoint<u32>) {
        let n = {
            let a = self.anchors.borrow();
            let n = a.len();
            if a[n - 1].x == a[n - 2].x && a[n - 1].y == a[n - 2].y {
                return;
            }
            n
        };
        let tool = self.tool();
        let valid = tool.get_valid_step_count();
        let (mut zoom, mut rot) = (0i32, 0i32);
        ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rot);
        let min = self.params.borrow().v28[zoom.wrap::<usize>()];
        if (valid.cast_unsigned()) < min {
            return;
        }
        let straight = tool.get_straight_step_count();
        if (straight.wrapping_sub(1).cast_unsigned()) < 3 {
            return;
        }
        let last = valid.wrapping_sub(1);
        if (last.wrapping_sub(straight).cast_unsigned()) < 3 {
            return;
        }
        if !tool.is_regular_step(last) {
            return;
        }
        let mut pt = *p;
        if valid < tool.get_total_step_count() {
            tool.get_last_valid_point(&mut pt);
        }
        {
            let mut a = self.anchors.borrow_mut();
            a.pop();
            if n.trunc::<i32>() >= 3 {
                let b = a[n - 2];
                let c = a[n - 3];
                let d1 = is_one_segment(&c, &b);
                if d1 >= 0 {
                    let d2 = is_one_segment(&b, &pt);
                    if d2 >= 0 && (d1 == d2 || (d1 + 4) & 7 == d2) {
                        a.pop();
                    }
                }
            }
            a.push(pt);
            a.push(pt);
        }
        self.last_anchor_change_ms_set(framework::time::Time::get_millisecond_system_time().cast_signed());
        tool.set_anchor_points(&self.anchors.borrow());
    }

    /// Only does work while active. Closes the bridge dialog, then withdraws the cost from the budget; whether that succeeds decides if it is paid. The cost indicator is cleared and the active flag is reset.
    /// If paid: the tool is reset, the preferred bridge and altitude override are applied, the anchors are set, and all segments are placed without preview. If the tool has no failure, the possible neighbour connection is requested and the segments are placed again with it. Then the plop sound for the network type plays.
    /// Always: occupant highlights and previews are cleared, the terrain view's cursor status is restored, the cursor text is cleared, and the user is queried for potential intersections when paid. The tool is reset and the city's UI lock count is decreased.
    pub fn do_placement(&self) {
        if !self.is_active.get() {
            return;
        }
        if self.bridge_dialog.borrow().is_some() {
            self.close_bridge_dialog();
        }
        let tool = self.tool();
        let budget = ctx().budget_sim();
        let cost = tool.get_cost_of_solution();
        let paid = budget.withdraw_funds(i64::from(cost));
        self.view().clear_cost_indicator(paid);
        self.is_active.set(false);
        let ty = NetworkManager_eNetworkType(self.network_type.get());
        if paid {
            let setup = || {
                tool.reset();
                tool.set_preferred_bridge(self.preferred_bridge_get());
                tool.set_bridge_altitude_override(self.bridge_altitude_override_get());
                tool.set_anchor_points(&self.anchors.borrow());
            };
            setup();
            tool.place_all_segments(false, self.draw_line_flag.get() != 0, true, ty);
            let mut info = NetworkTool_NeighborConnectionInfo { x: 0, z: 0, solver_value: 0, reserved_fc: 0 };
            let made = if tool.get_possible_neighbor_connection(&mut info) {
                let ns = ctx().try_neighbors_sim();
                if tool.get_failure_state() {
                    false
                } else {
                    ns.expect("SL::spNeighborsSim").request_create_connection(
                        NeighborsSimulator_ConnectionType(info.solver_value),
                        info.x.cast_signed(),
                        info.z.cast_signed(),
                        info.reserved_fc.trunc::<u8>() != 0,
                    )
                }
            } else {
                false
            };
            setup();
            tool.place_all_segments(true, self.draw_line_flag.get() != 0, made, ty);
            if let Some(snd) = self.sound.borrow().clone() {
                snd.post_event_data(1, K_NETWORK_PLOP_SOUND[self.network_type.get() as usize], 0, 0, 0);
            }
        }
        tool.clear_occupant_highlights();
        tool.clear_cell_previews();
        terrain_view().set_automatic_cell_cursor_update_status(self.saved_cursor_update_status_get());
        self.view().clear_cursor_text(NETWORK_TOOL_CURSOR_TEXT);
        if paid {
            tool.query_user_for_potential_intersections();
        }
        tool.reset();
        ctx().city().ui_decrease_lock_count();
    }

    /// Id 0x2000 closes the bridge dialog and places; 0x2001 aborts.
    /// A bridge button id (0xa1000 + index, below the entry count) checks itself and unchecks the others, recursively through the dialog. A different bridge becomes the preferred bridge, with its altitude as the override and the altitude plus the stored offset as the bridge altitude.
    /// The dialog's child 0x3002 gets the bridge name as caption, and the indicators are updated from the preview result. The dialog is used without a null check, so a missing one crashes.
    pub fn on_button_activated(&self, id: u32) {
        if id == BRIDGE_DIALOG_OK {
            self.close_bridge_dialog();
            self.do_placement();
            return;
        }
        if id == BRIDGE_DIALOG_CANCEL {
            self.abort_placement();
            return;
        }
        let dlg = self.dialog();
        let idx = id.wrapping_sub(BRIDGE_BUTTON_FIRST);
        if self.bridges.borrow().len() as u64 <= u64::from(idx) {
            return;
        }
        let mut child_id = BRIDGE_BUTTON_FIRST;
        while let Some(b) = dlg.get_child_as_recursive(child_id, IID_BRIDGE_BUTTON) {
            if let Some(btn) = av_win::controls::btn::as_btn(&*b) {
                av_win::controls::btn::WinBtnInterface::set_checked(btn, id == child_id);
            }
            child_id = child_id.wrapping_add(1);
        }
        let e = self.bridges.borrow()[idx as usize];
        if self.preferred_bridge_get() != e.id {
            self.preferred_bridge_set(e.id);
            self.chosen_bridge_altitude_set(e.altitude);
            let alt = e.altitude + self.altitude_offset_get();
            self.bridge_altitude_override_set(alt);
            if let Some(t) = dlg.get_child_window_from_id(0x3002) {
                let mut name = EngineString::from_str("");
                self.tool().get_bridge_name(&mut name, e.id);
                t.set_caption(name.as_str());
            }
            let ok = self.update_preview();
            self.update_indicators(ok);
        }
    }

    /// Only with the bridge dialog open. `high` is true when the major bridge's altitude is known and is at least the sea level plus 30.0 (NaN counts as false).
    /// Children 0x4000 and 0x4001 are flagged by `high` when the major bridge is not a land bridge, and 0x2000 is flagged by `ok`.
    /// The ferry indicator (0x4000, 0x4001) follows [`ferry_indicator_high`].
    pub fn update_indicators(&self, ok: bool) {
        let Some(dlg) = self.bridge_dialog.borrow().clone() else { return };
        let mut alt = 0.0f32;
        let tool = self.tool();
        let high = if tool.get_major_bridge_altitude(&mut alt) {
            let sea = ctx().terrain().get_sea_level();
            let asked = framework::extension::decide::has_subscriber(framework::extension::decide::Site::FerryCanPass);
            let ty = self.network_type.get();
            let data = asked
                .then(|| self.major_bridge_ferry_data(tool.get_major_bridge()))
                .flatten()
                .map(|(gap, deck)| (gap, deck != 0 && deck_is_bridge_obstruction(ty, deck)));
            ferry_indicator_high(alt, sea, data)
        } else {
            false
        };
        let land = self.major_bridge_is_land_get();
        if let Some(w) = dlg.get_child_window_from_id(0x4000) {
            w.set_flag(1, !land & high);
        }
        if let Some(w) = dlg.get_child_window_from_id(0x4001) {
            w.set_flag(1, !land && !high);
        }
        if let Some(w) = dlg.get_child_window_from_id(0x2000) {
            w.set_flag(2, ok);
        }
    }

    /// B0429: the ceiling gap (the bridge type's property 0x482cb468, subtracted from the cell height for the passage ceiling) and the deck model (the piece laid over the span) for bridge type `bridge` of this tool's network type.
    /// Returns None for a negative index or a type the tables do not have.
    fn major_bridge_ferry_data(&self, bridge: i32) -> Option<(f32, u32)> {
        let ty = self.network_type.get() as usize;
        let bridge = usize::try_from(bridge).ok()?;
        crate::network_tool::with_s_network_type_info(|v| {
            v.get(ty)?.bridge_types.get(bridge).map(|b| (b.floats_120[6], b.value_48))
        })
    }

    /// With a pen wider than 1, anchor 0 is the drag start. With exactly two anchors, its x (or y) steps back by one when it is not zero and `2*dx >= |dz|` (or `2*dz >= |dx|`), where dx and dz are the current cell minus the old anchor 0 (signed compares).
    /// Then the tool is reset, the preferred bridge and altitude override are set, preview updates are enabled as the argument says, the failure reason is cleared, and a line is drawn from anchor n-2 to the current cell. If it draws, the last anchor becomes the (possibly changed) cell, the anchors are set on the tool, and segments are placed without preview.
    /// Finally preview updates are enabled, and the result is whether there is no failure. With fewer than two anchors this panics.
    pub fn test_placement(&self, preview: bool) -> bool {
        let tool = self.tool();
        let (mut w, mut h) = (0i32, 0i32);
        tool.pen_width(&mut w, &mut h);
        if w > 1 {
            let mut a = self.anchors.borrow_mut();
            let cur = self.current_cell_get();
            let dx = (cur.x.cast_signed()).wrapping_sub(a[0].x.cast_signed());
            let dz = (cur.y.cast_signed()).wrapping_sub(a[0].y.cast_signed());
            let start = self.drag_start_cell_get();
            a[0] = start;
            if a.len() == 2 {
                if start.x != 0 && dx.wrapping_shl(1) >= dz.wrapping_abs() {
                    a[0].x = start.x.wrapping_sub(1);
                }
                if start.y != 0 && dz.wrapping_shl(1) >= dx.wrapping_abs() {
                    a[0].y = start.y.wrapping_sub(1);
                }
            }
        }
        let mut l64 = {
            let a = self.anchors.borrow();
            a[a.len() - 2]
        };
        let mut l48 = self.current_cell_get();
        tool.reset();
        tool.set_preferred_bridge(self.preferred_bridge_get());
        tool.set_bridge_altitude_override(self.bridge_altitude_override_get());
        tool.enable_preview_update(preview);
        tool.clear_failure_reason();
        let ty = NetworkManager_eNetworkType(self.network_type.get());
        if tool.draw_network_line(&mut l64, &mut l48, self.draw_line_flag.get() != 0, ty) {
            {
                let mut a = self.anchors.borrow_mut();
                let n = a.len();
                a[n - 1] = l48;
            }
            tool.set_anchor_points(&self.anchors.borrow());
            tool.place_all_segments(false, self.draw_line_flag.get() != 0, false, ty);
        }
        tool.enable_preview_update(true);
        !tool.get_failure_state()
    }

    /// The name is not used. Adds a bridge button to the bridge dialog's list panel (child 0x1001 of 0x1000). The buttons are laid out in a grid whose column count is the panel width divided by the button width, at the cell for the current entry count. The panel's area is extended to the button's bottom.
    /// The button (from the button script, ID 0xa0000, interface 0x22ba0121) gets ID 0xa1000 + count and the dialog as notification target. Its font colour is red when total funds are below the cost (signed 64-bit). Its image is the bridge bitmap for the bridge's group and instance, and its tip text is the bridge name.
    /// The entry {id, altitude} is recorded. The cost label (child 0xa0003) shows the money text of the cost, in red when funds are short. The slider 0x3001 is shown with maximum equal to the list panel's height plus the button's bottom when that is positive, and hidden otherwise.
    pub fn add_bridge_entry(&self, _name: &EngineString, cost: i64, id: u32, altitude: f32) {
        let dlg = self.dialog();
        let Some(outer) = dlg.get_child_window_from_id(0x1000) else { return };
        let Some(inner) = outer.get_child_window_from_id(0x1001) else { return };
        let oa = outer.get_area();
        let ia = inner.get_area();
        let mut out = None;
        if !create_window_from_script_key(0xebd0_d36d, Some(&inner), 0xa0000, 0x22ba_0121, &mut out) {
            return;
        }
        let btn = out.expect("SC4CreateWindowFromScript: true without a window (null call in the original)");
        let ba = btn.get_area();
        let w = ba.right.wrapping_sub(ba.left);
        let cols = ia.right.wrapping_sub(ia.left) / w;
        let n = self.bridges.borrow().len() as u64;
        let c = i64::from(cols).cast_unsigned();
        let (q, r) = (n / c, n % c);
        btn.win_move_to(
            w.wrapping_mul(r.trunc::<i32>()),
            ba.bottom.wrapping_sub(ba.top).wrapping_mul(q.trunc::<i32>()),
        );
        let mut rect = ia;
        rect.bottom = btn.get_b();
        inner.set_area_rect(&rect);
        let funds = ctx().budget_sim().get_total_funds();
        if let Some(child) = btn.get_child_window_from_id(0xa0002) {
            child.set_id((n.trunc::<u32>()).wrapping_add(BRIDGE_BUTTON_FIRST));
            child.set_notification_target(Some(&dlg));
            if let Some(b) = av_win::controls::btn::as_btn(&*child) {
                use av_win::controls::btn::WinBtnInterface;
                if funds < cost {
                    b.set_font_color_rgb(0, 0xffff_0000);
                }
                let (mut group, mut instance) = (0u32, 0u32);
                if self.tool().get_bridge_bitmap_key(id.cast_signed(), &mut group, &mut instance)
                    && let Some(buf) = bridge_bitmap(group, instance)
                {
                    b.set_style(b.get_style(), Some(buf), None);
                }
                let mut s = EngineString::from_str("");
                self.tool().get_bridge_name(&mut s, id.cast_signed());
                b.set_tip_text(s.as_str());
            }
        }
        self.bridges.borrow_mut().push(BridgeEntry { id: id.cast_signed(), altitude });
        if let Some(price) = btn.get_child_window_from_id(0xa0003) {
            let mut money = EngineString::from_str("");
            make_money_string(cost, &mut money);
            price.set_caption(money.as_str());
            if funds < cost
                && let Some(t) = av_win::controls::text::as_text(&*price)
            {
                use av_win::controls::text::WinTextInterface;
                let buf = price.get_buffer_to_draw_to().expect("GetBufferToDrawTo (null call in the original)");
                t.set_text_color_idx_native(0, buf.convert_rgb_value_to_native(255, 0, 0));
            }
        }
        if let Some(sw) = dlg.get_child_as(SLIDER_SCROLL, av_win::controls::slider::IID_IGZWINSLIDER) {
            let v = oa.top.wrapping_sub(oa.bottom).wrapping_add(rect.bottom);
            if v > 0 {
                sw.set_flag(1, true);
                if let Some(s) = av_win::controls::slider::as_slider(&*sw) {
                    s.set_maximum_value(v);
                }
            } else {
                sw.set_flag(1, false);
            }
        }
    }

    /// Returns false when there is no view or no drag. Otherwise the drag ends. A tool failure plays sound 0xaa62c9d5 and aborts.
    /// Otherwise the bridge list is cleared. Without possible bridges, placement happens directly. With bridges, the old dialog is released and a new bridge dialog is created under the view's window (nothing more if that fails). Its win proc is set to this and it is aligned to the view. The land-bridge flag is set, which hides children 0x3000 and 0x3004.
    /// A major bridge moves to the front of the list: the first matching entry is removed and it is inserted at the front, even if it was not found. Each bridge with a passing test is added with its name, altitude and cost. Panel 0x1001 grows to the height of 0x1000 when shorter. The preferred bridge is cleared, button 0xa1000 is activated, and true is returned.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if self.view.borrow().is_none() || !self.is_dragging_get() {
            return false;
        }
        self.is_dragging_set(false);
        let tool = self.tool();
        if tool.get_failure_state() {
            self.play_sound(0xaa62_c9d5);
            self.abort_placement();
            return true;
        }
        let mut list: Vec<i32> = Vec::new();
        self.bridges.borrow_mut().clear();
        if !tool.get_possible_bridges(&mut list) {
            self.do_placement();
            return true;
        }
        let view_win = self.view_win();
        *self.bridge_dialog.borrow_mut() = None;
        let mut out = None;
        let made = create_window_from_script_key(
            0xebd0_d36c,
            Some(&view_win),
            0x0c52_5b9e,
            av_win::ids::IID_IGZWINGEN,
            &mut out,
        );
        *self.bridge_dialog.borrow_mut() = out;
        if !made {
            return true;
        }
        let dlg = self.dialog();
        let me: Rc<dyn av_win::win::WinProcInterface> = self.me.borrow().upgrade().expect("cSC4NetworkToolUI (this)");
        av_win::controls::r#gen::as_win_gen(&*dlg).expect("cIGZWinGen (QI 0x5386d516)").set_win_proc(Some(me));
        ::av_advisors::n_ui::align_window_to_window(dlg.get_id(), 0xaaaa, 0, None);
        let land = tool.is_major_bridge_land_bridge();
        self.major_bridge_is_land_set(land);
        if land {
            if let Some(w) = dlg.get_child_window_from_id(0x3000) {
                w.hide_window();
            }
            if let Some(w) = dlg.get_child_window_from_id(0x3004) {
                w.hide_window();
            }
        }
        let major = tool.get_major_bridge();
        if major >= 0 {
            if let Some(i) = list.iter().position(|&b| b == major) {
                list.remove(i);
            }
            list.insert(0, major);
        }
        for &b in &list {
            self.preferred_bridge_set(b);
            self.bridge_altitude_override_set(-1.0);
            if self.test_placement(false) {
                let mut name = EngineString::from_str("");
                tool.get_bridge_name(&mut name, b);
                let mut alt = 0.0f32;
                tool.get_major_bridge_reference_altitude(&mut alt);
                let cost = tool.get_cost_of_solution();
                self.add_bridge_entry(&name, u64::from(cost).cast_signed(), b.cast_unsigned(), alt);
            }
        }
        if let Some(outer) = self.dialog().get_child_window_from_id(0x1000) {
            let oa = outer.get_area();
            let h = oa.bottom.wrapping_sub(oa.top);
            if let Some(inner) = outer.get_child_window_from_id(0x1001) {
                let mut r = inner.get_area();
                if r.bottom < h {
                    r.bottom = h;
                    inner.set_area_rect(&r);
                    outer.invalidate_self_and_parents();
                }
            }
        }
        self.preferred_bridge_set(-1);
        self.on_button_activated(BRIDGE_BUTTON_FIRST);
        true
    }
}

/// Drag sound per network type, one entry per type.
pub const K_NETWORK_DRAG_SOUND: [u32; 13] = [0x495a_6c6e; 13];
/// Drag error sound id, played when the drag preview fails.
pub const K_NETWORK_DRAG_ERROR_SOUND: [u32; 13] = [0x495a_6d86; 13];
/// Offsets of the planes that `ScreenToCell` clamps the dragged pick to, relative to the mouse-down height: 50 units below and 50 units above.
pub const DRAG_PLANE_MIN: f32 = -50.0;
pub const DRAG_PLANE_MAX: f32 = 50.0;

/// The (min, max) planes for the drag clamp, relative to the picked y of the mouse-down cell: min = `down_y` - 50, max = `down_y` + 50.
/// A drag over a hill keeps picking the terrain under the cursor; only a pick more than 50 units above or below the drag start is moved onto that plane.
pub fn drag_planes(down_y: f32) -> (f32, f32) {
    (DRAG_PLANE_MIN + down_y, down_y + DRAG_PLANE_MAX)
}
/// Window message ids handled by the window procedure: the button-activated message and the slider message.
pub const MSG_BUTTON_ACTIVATED: u32 = 0x2872_59f6;
pub const MSG_SLIDER: u32 = 0x8871_13a3;
pub const SLIDER_ALTITUDE: u32 = 0x3000;
pub const SLIDER_SCROLL: u32 = 0x3001;

/// Minimum clearance a ferry needs under a bridge. The occupant's passage ceiling minus the water surface must be at least this.
pub const FERRY_MIN_CLEARANCE: f32 = 20.0;

/// Whether ferries pass under a bridge at deck `altitude`, following the routing rule for placed bridge pieces.
/// A span piece (corner heights equal to the bridge altitude) gets passage ceiling `altitude - ceiling_gap` unless its exemplar is a bridge obstruction. Navigability needs `ceiling - water >= 20`. Open water's surface is the sea level. The `>=` is false on a NaN.
pub fn ferry_can_pass(altitude: f32, sea_level: f32, ceiling_gap: f32, obstruction: bool) -> bool {
    !obstruction && (altitude - ceiling_gap) - sea_level >= FERRY_MIN_CLEARANCE
}

/// The "suitable for ferries" indicator of a major bridge at deck `altitude` over `sea_level`. `data` is the bridge
/// type's ceiling gap and whether its deck is a bridge obstruction, when known.
///
/// The game's answer: the deck at least the minimum clearance above the sea, the published `ferry_min_clearance`
/// rule (the original's 30.0 by default). That answer is then folded through the [`framework::extension::decide::Site::FerryCanPass`] decision
/// with `(altitude bits, sea level bits, gap, deck obstructs)` (gap 0 and no obstruction when `data` is unknown).
#[must_use]
pub fn ferry_indicator_high(altitude: f32, sea_level: f32, data: Option<(f32, bool)>) -> bool {
    use framework::extension::decide::{Site, decide_bool};
    let clearance = framework::extension::rules::with_current(|r| r.ferry_min_clearance);
    let original = altitude >= sea_level + clearance;
    let (gap, obstructs) = data.unwrap_or((0.0, false));
    let args =
        [i64::from(altitude.to_bits()), i64::from(sea_level.to_bits()), gap.trunc_sat::<i64>(), i64::from(obstructs)];
    decide_bool(Site::FerryCanPass, args, original)
}

/// Reads the deck exemplar's "Bridge Obstruction" bool, the same way `insert_bridge_piece` does.
/// Looks up the deck's exemplar in the network type's exemplar group. Returns false if the exemplar or the property is missing.
fn deck_is_bridge_obstruction(network_type: u32, model: u32) -> bool {
    let group =
        crate::network_tool::with_s_network_type_ids(|ids| ids.get(network_type as usize).map(|t| t.exemplar_group));
    let Some(group) = group else { return false };
    let key = PersistResourceKey { type_id: 0x6534_284a, group_id: group, instance_id: model };
    let Some(ex) = av_iface::sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &key) else { return false };
    let Some(holder) = ex.as_isc_property_holder() else { return false };
    let mut obstruction = false;
    crate::network_tool_placement::get_property_value_bool(&*holder, 0xabe1_b5a3, &mut obstruction);
    obstruction
}

/// Flushes the window manager's input message queue. Called with no argument at the end of the mouse-move handler. The result is ignored and the manager is not checked for null.
fn wm_slot_19() {
    av_win::services::wm().expect("RZ::WM() (null call in the original)").flush_input_message_queue();
}

/// Whether the key is currently held down, queried through the window manager's keyboard.
fn is_key_down_now_static(key: u32) -> bool {
    av_win::services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
}

impl NetworkToolUI {
    fn play_sound(&self, sound: u32) {
        if let Some(snd) = self.sound.borrow().clone() {
            snd.post_event_data(1, sound, 0, 0, 0);
        }
    }

    /// Tears down the tool: shuts it down first, then releases the bridge dialog, the vectors, the string, the anchors, the shared pointer and the tool, in that order.
    /// Here: `shutdown` from the owner and the drop glue of the fields.
    pub fn destroy(&self) {
        self.shutdown();
    }

    /// Maps a screen point to a grid cell. Returns false with no view.
    /// Picks terrain through the view, stopping at water when the tool requires it. When `clamp` is set and the pick failed, or the picked y is below `min` or above `max`, the point is the view ray's intersection with the plane at `fallback`/`min`/`max` (false if there is none). A failed pick without `clamp` returns false.
    /// The cell is `(int)(x / CellWidth)` and `(int)(z / CellWidth)`, clamped to [0, count - 1]. `y_out` receives y.
    #[allow(clippy::too_many_arguments)]
    pub fn screen_to_cell(
        &self,
        x: i32,
        y: i32,
        y_out: Option<&dyn Fn(f32)>,
        clamp: bool,
        fallback: f32,
        min: f32,
        max: f32,
    ) -> Option<GridPoint<u32>> {
        let view = self.view.borrow().clone()?;
        let mut pos = [0.0f32; 3];
        let stop = self.tool().stop_pick_at_water();
        let picked = view.pick_terrain(x, y, &mut pos, stop);
        let plane = screen_to_cell_plane(picked.then_some(pos[1]), clamp, fallback, min, max)?;
        if let Some(h) = plane {
            let mut p = [0.0f32; 3];
            if !get_viewport_point_intersection_with_plane(Some(&view), x, y, h, &mut p) {
                return None;
            }
            pos = p;
        }
        let t = ctx().terrain();
        let w = t.cell_width();
        let nx = t.cell_count_x();
        let nz = t.cell_count_z();
        let cx = cvttss2si(pos[0] / w);
        let cz = cvttss2si(pos[2] / w);
        let cx = if cx < 0 { 0 } else { cx };
        let cx = if cx < nx { cx } else { nx.wrapping_sub(1) };
        let cz = if cz < 0 { 0 } else { cz };
        let cz = if cz < nz { cz } else { nz.wrapping_sub(1) };
        let cell = GridPoint::<u32> { x: cx.cast_unsigned(), y: cz.cast_unsigned() };
        if let Some(o) = y_out {
            o(pos[1]);
        }
        Some(cell)
    }

    /// Starts a drag on left mouse-down. Returns false with no view.
    /// Aborts any active placement and records whether shift is not held. A miss of the pick returns true. Otherwise it marks the drag active, resets the drag state, locks the city UI, force-reloads the tool, plays the drag sound, stores the start cell, turns off the terrain view's automatic cursor update (remembering its previous state), sets the anchors to the start cell, records the start time, clears the failure string, resets the last cell to (-1, -1) and runs the mouse-move handler. Returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        if self.view.borrow().is_none() {
            return false;
        }
        if self.is_active.get() {
            self.abort_placement();
        }
        self.draw_line_flag.set(u8::from(!is_key_down_now_static(16)));
        self.params_byte_24_set(0);
        let Some(cell) = self.screen_to_cell(x, y, Some(&|v| self.mouse_down_y_set(v)), false, 0.0, 0.0, 0.0) else {
            return true;
        };
        self.is_active.set(true);
        self.is_dragging_set(true);
        self.preferred_bridge_set(-1);
        self.altitude_offset_set(0.0);
        self.bridge_altitude_override_set(-1.0);
        ctx().city().ui_increase_lock_count();
        let tool = self.tool();
        tool.force_reload();
        self.play_sound(K_NETWORK_DRAG_SOUND[self.network_type.get() as usize]);
        self.current_cell_set(cell);
        self.drag_start_cell_set(cell);
        let old = terrain_view().set_automatic_cell_cursor_update_status(false);
        self.saved_cursor_update_status_set(old);
        {
            let mut a = self.anchors.borrow_mut();
            a.clear();
            a.push(cell);
            a.push(cell);
        }
        tool.set_anchor_points(&self.anchors.borrow());
        self.last_anchor_change_ms_set(framework::time::Time::get_millisecond_system_time().cast_signed());
        self.failure_reason.borrow_mut().clear();
        self.current_cell_set(GridPoint { x: u32::MAX, y: u32::MAX });
        self.on_mouse_move(x, y, flags);
        true
    }

    /// Updates the drag on mouse move. Returns false with no view or no active drag.
    /// Picks the cell under the cursor, clamped to the planes 50 units above and below the mouse-down height ([`drag_planes`]), falling back to the previous pick. A miss, or the same cell as the last one, returns true. Otherwise it stores the cell and updates the preview.
    /// If the preview failed: the first anchor is restored to the start cell, the anchors are sent, segments are placed without the drop flag, a line is drawn from the last anchor to the cell, and the valid step count is reset to 0.
    /// Otherwise, with 3 or more anchors and a cell other than the second-to-last anchor, if the cell lies on a segment between anchors, the anchors after that segment are cut. The cell is then pushed and the anchors are sent.
    /// The last anchor point is updated once 308 ms have passed since the drag started. A clock earlier than the start time resets that start time. The drag (or drag error) sound plays when its id is non-zero, and the window manager's input queue is flushed. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.view.borrow().is_none() || !self.is_dragging_get() {
            return false;
        }
        let fallback = self.drag_picked_y_get();
        let (min, max) = drag_planes(self.mouse_down_y_get());
        let Some(cell) = self.screen_to_cell(x, y, Some(&|v| self.drag_picked_y_set(v)), true, fallback, min, max)
        else {
            return true;
        };
        let prev = self.current_cell_get();
        if cell.x == prev.x && cell.y == prev.y {
            return true;
        }
        self.current_cell_set(cell);
        let last = *self.anchors.borrow().last().expect("anchors (read before the vector in the original)");
        let ok = self.update_preview();
        if self.params_byte_24_get() != 0 {
            let tool = self.tool();
            let ty = NetworkManager_eNetworkType(self.network_type.get());
            if !ok {
                {
                    let mut a = self.anchors.borrow_mut();
                    a[0] = self.drag_start_cell_get();
                    let n = a.len();
                    a[n - 1] = last;
                }
                tool.set_anchor_points(&self.anchors.borrow());
                tool.place_all_segments(false, self.draw_line_flag.get() != 0, false, ty);
                let mut l96 = last;
                let mut l88 = cell;
                tool.draw_network_line(&mut l96, &mut l88, self.draw_line_flag.get() != 0, ty);
                tool.set_valid_step_count(0);
            }
            let n = self.anchors.borrow().len().trunc::<i32>();
            if n >= 3 {
                let a = self.anchors.borrow().clone();
                let before = a[(n - 2).wrap::<usize>()];
                if cell.x != before.x || cell.y != before.y {
                    let keep = if self.lies_on_segment(&cell, &a[0], &a[1]) {
                        Some(1)
                    } else {
                        let mut k = 0i32;
                        let mut found = None;
                        while k < n - 3 {
                            let hit =
                                self.lies_on_segment(&cell, &a[(k + 1).wrap::<usize>()], &a[(k + 2).wrap::<usize>()]);
                            k += 1;
                            if hit {
                                found = Some(k + 1);
                                break;
                            }
                        }
                        found
                    };
                    if let Some(keep) = keep {
                        {
                            let mut v = self.anchors.borrow_mut();
                            if keep < n {
                                v.truncate(keep.wrap::<usize>());
                            }
                            v.push(cell);
                        }
                        tool.set_anchor_points(&self.anchors.borrow());
                    }
                }
            }
            let now = framework::time::Time::get_millisecond_system_time();
            let since = self.last_anchor_change_ms_get().cast_unsigned();
            let interval = {
                let p = self.params.borrow();
                u32::from_le_bytes([p.mid40[0x1c], p.mid40[0x1d], p.mid40[0x1e], p.mid40[0x1f]])
            };
            if now < since.wrapping_add(interval) {
                if now < since {
                    self.last_anchor_change_ms_set(0);
                }
            } else {
                let p = *self.anchors.borrow().last().expect("anchors");
                self.update_anchor_point(&p);
            }
        }
        let table = if ok { &K_NETWORK_DRAG_SOUND } else { &K_NETWORK_DRAG_ERROR_SOUND };
        let s = table[self.network_type.get() as usize];
        if s != 0 {
            self.play_sound(s);
        }
        wm_slot_19();
        true
    }

    /// Handles window messages. Only command messages are handled.
    /// The button-activated message calls the button handler and returns true. The slider message returns true for slider ids 0x3000 and 0x3001 and false for any other id.
    /// Slider 0x3000 stores value / 10.0 and stores that plus the stored offset, and sets the drag flag.
    /// Slider 0x3001 finds child panel 0x1000 of the bridge dialog, moves its child 0x1001 to (0, -value), and invalidates panel 0x1000 and its parents.
    pub fn do_win_proc_message(&self, kind: u32, msg: u32, id: u32) -> bool {
        if kind != 3 {
            return false;
        }
        if msg == MSG_BUTTON_ACTIVATED {
            self.on_button_activated(id);
            return true;
        }
        if msg != MSG_SLIDER {
            return false;
        }
        if id != SLIDER_ALTITUDE && id != SLIDER_SCROLL {
            return true;
        }
        let dlg = self.dialog();
        let Some(w) = dlg.get_child_as(id, av_win::controls::slider::IID_IGZWINSLIDER) else { return true };
        let Some(slider) = av_win::controls::slider::as_slider(&*w) else { return true };
        let value = slider.get_value();
        if id == SLIDER_ALTITUDE {
            let v = value.to_f32_lossy() / 10.0;
            self.altitude_offset_set(v);
            self.bridge_altitude_override_set(v + self.chosen_bridge_altitude_get());
            self.preview_pending_set(true);
        } else if let Some(outer) = dlg.get_child_window_from_id(0x1000)
            && let Some(inner) = outer.get_child_window_from_id(0x1001)
        {
            inner.win_move_to(0, value.wrapping_neg());
            outer.invalidate_self_and_parents();
        }
        true
    }
}

/// `InterfaceId` id for the window-procedure interface, exposed as a separate subobject of the tool.
pub const IID_IGZ_WIN_PROC: u32 = 0x22e8_5d8e;

impl Object for NetworkToolUI {
    // InterfaceId query: the tool's own interface ids and the base interface id return the tool itself. The window-procedure id returns its window-procedure subobject, and the message-target id returns its message-target subobject.
    // AddRef and Release are the default Object behaviour.
    framework::interfaces! { NetworkToolUI {
        dyn NetworkToolUIInterface,
        dyn Object,
        dyn av_win::win::WinProcInterface,
        dyn framework::message2::MessageTarget2Interface,
    } }
}

/// The interface's methods are the ones implemented here.
impl NetworkToolUIInterface for NetworkToolUI {
    fn shutdown(&self) -> bool {
        NetworkToolUI::shutdown(self)
    }
    fn view_input_control_id(&self) -> i32 {
        NetworkToolUI::view_input_control_id(self)
    }
    fn cursor_id(&self) -> i32 {
        NetworkToolUI::cursor_id(self)
    }
    fn pen_width(&self, out_width: &mut i32, out_height: &mut i32) {
        NetworkToolUI::pen_width(self, out_width, out_height);
    }
    fn enter_ui(&self) {
        NetworkToolUI::enter_ui(self);
    }
    fn leave_ui(&self) {
        NetworkToolUI::leave_ui(self);
    }
    fn on_mouse_down_l(&self, x: i32, z: i32, modifiers: u32) -> bool {
        NetworkToolUI::on_mouse_down_l(self, x, z, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, z: i32, modifiers: u32) -> bool {
        NetworkToolUI::on_mouse_up_l(self, x, z, modifiers)
    }
    fn on_mouse_move(&self, x: i32, z: i32, modifiers: u32) -> bool {
        NetworkToolUI::on_mouse_move(self, x, z, modifiers)
    }
    fn cancel_input(&self) {
        NetworkToolUI::cancel_input(self);
    }
    fn is_active(&self) -> bool {
        NetworkToolUI::is_active(self)
    }
    fn directional_cursor_base(&self) -> i32 {
        NetworkToolUI::directional_cursor_base(self)
    }
    fn last_drag_direction(&self) -> i32 {
        NetworkToolUI::last_drag_direction(self)
    }
    fn attach_to_view(&self, view: Option<&Rc<dyn View3DWinInterface>>) {
        NetworkToolUI::attach_to_view(self, view.cloned());
    }
}

/// The window-procedure subobject's message entry forwards to `do_win_proc_message`. The message's type, p1 and p2 are read as `msg_type`, p1 and p2. p1 is compared as a full 64-bit value, so a p1 above 32 bits matches neither message.
impl av_win::win::WinProcInterface for NetworkToolUI {
    /// The interface ids answered by the query (see the list above).
    fn query_interface(&self, iid: u32) -> bool {
        use framework::object::InterfaceId;
        [
            <dyn NetworkToolUIInterface as InterfaceId>::IID,
            framework::object::IID_OBJECT,
            IID_IGZ_WIN_PROC,
            <dyn framework::message2::MessageTarget2Interface as InterfaceId>::IID,
        ]
        .contains(&iid)
    }
    fn do_win_proc_message(&self, _win: &dyn WinInterface, msg: &mut av_win::message::Message) -> bool {
        let m = if msg.p1 >> 32 == 0 { msg.p1.trunc::<u32>() } else { 0 };
        self.do_win_proc_message(msg.msg_type, m, msg.p2.trunc::<u32>())
    }
}

impl framework::message2::MessageTarget2Interface for NetworkToolUI {
    /// The message-target subobject's `do_message` dispatches to `do_message_type` with the message's type.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_type(framework::message2::Message2::get_type(&**msg))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_ferry_indicator;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<NetworkToolUiState>();
    }

    #[test]
    fn default_state_is_idle() {
        let s = NetworkToolUiState::default();
        assert!(!s.inited && !s.is_dragging && !s.preview_pending && !s.major_bridge_is_land);
        assert_eq!(s.preferred_bridge, 0);
    }
}
