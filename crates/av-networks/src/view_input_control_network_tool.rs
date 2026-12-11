//! The input control of the 3D view that connects the mouse to the network tool, with the tile outline effect and the local grid under the cursor. Built on the base view input control.
//! Virtual calls on this object that fall to the base (`SetCursor(u32)`, `AmCapturing`, `EndInput`) go to the base, since this class does not override them. `on_mouse_exit` is this class's own.
//! `do_message` compares the message's data 2 (the new control's address) with this object. The control's ID is read by the view's current control when the address matches, otherwise by the reader avenue installs with `set_changed_input_control_resolver`, because av_networks cannot see the control object. The rest of the message handling is in `do_message_other`.
//! The camera rotation comes through the `CameraControlInterface::get_rotation` interface (`camera_rotation`).
//! The destructor does not release the view reference (only `shutdown` does). Here the `Rc` drops with the struct.

use av_iface::msg::{self, MessageServer2Ext};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::view_input_control::{LocalGridHelper, ViewInputControl};
use av_iface::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// IID of the message target interface. The interface lookup with it returns the message target subobject.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// `shutdown` and `on_mouse_exit` clear the 3D view's cursor text with `ClearCursorText`.
pub const CURSOR_TEXT_ID: u32 = 0xe9c8_7f80;
/// `DoMessage`: the new control with this ID (`cmp $0x48e2a1f8`) does not cancel the tool.
pub const ID_KEEPS_NETWORK_TOOL: u32 = 0x48e2_a1f8;
/// Name of the tile outline effect. Static, so the tests' fakes can log it by name.
pub static TILE_OUTLINE_EFFECT: &str = "local_tile_outline";
/// Virtual key code for Escape.
pub const VK_ESCAPE: u32 = 27;
/// `OnMouseMove`: `testb $0x10` nos modificadores escolhe o cursor direcional.
pub const MOD_DIRECTIONAL_CURSOR: u32 = 0x10;
/// Mouse-move threshold: the position only changes when a coordinate differs by at least 0.0001.
pub const MOVE_EPSILON: f32 = f32::from_bits(0x38d1_b717);

// NaN of the x86 SSE operations (the same as av_lib::view_input_control): an invalid operation gives
// the negative "default NaN" (0xFFF8.. / 0xFFC00000), arm64 gives the positive one; with a NaN input,
// x86 returns the first NaN operand (the destination), quiet.
fn sse_fix(a: f64, b: f64, r: f64) -> f64 {
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f64::from_bits(a.to_bits() | 0x0008_0000_0000_0000)
    } else if b.is_nan() {
        f64::from_bits(b.to_bits() | 0x0008_0000_0000_0000)
    } else {
        f64::from_bits(0xFFF8_0000_0000_0000)
    }
}
fn sse_fix32(a: f32, b: f32, r: f32) -> f32 {
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f32::from_bits(a.to_bits() | 0x0040_0000)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | 0x0040_0000)
    } else {
        f32::from_bits(0xFFC0_0000)
    }
}
fn sse_div(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a / b)
}
fn sse_mul(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a * b)
}
fn sse_add(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a + b)
}
fn sse_mulss(a: f32, b: f32) -> f32 {
    sse_fix32(a, b, a * b)
}
fn sse_subss(a: f32, b: f32) -> f32 {
    sse_fix32(a, b, a - b)
}

/// `|d| < 0.0001f`, as in the original: the absolute value uses bit masks, so NaN stays NaN and the
/// test is an unordered comparison where NaN counts as "changed".
fn near(d: f32) -> bool {
    let a = if d < 0.0 { -d } else { d };
    MOVE_EPSILON > a
}

fn view3d(base: &ViewInputControl) -> Rc<dyn View3DWinInterface> {
    base.view3d.borrow().clone().expect("cSC4ViewInputControl+0x28 (vista 3D)")
}

/// The city message server (`SL::spMS2`), or `None` when it is not installed.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Reads the rotation from the view's renderer and then its camera control, which `SetRotation` writes. Null links along the chain are not tolerated.
fn camera_rotation(v: &dyn View3DWinInterface) -> i32 {
    let r = v.get_renderer().expect("cISC4View3DWin::GetRenderer");
    let cc = r.get_camera_control().expect("cISC43DRender::GetCameraControl");
    cc.get_rotation()
}

/// Reads the new control's ID from the message's data 2 (the control's address). The object is the view's current control when the address matches, otherwise the message's own control, which is the same object. A control pushed and popped within one pump turn is no longer current when the message arrives.
/// With no control at all (another message class), the ID is 0.
fn changed_input_control_id(base: &ViewInputControl, msg: &MessageRef) -> u32 {
    use framework::object::InterfaceId;
    let addr = msg.get_data(2);
    let same = |c: &Rc<dyn ViewInputControlInterface>| Rc::as_ptr(c).cast::<()>() as u64 == addr;
    let cur = base.view3d.borrow().clone().and_then(|v| v.get_current_view_input_control());
    cur.filter(same)
        .or_else(|| {
            msg.query_message_face(<dyn ViewInputControlInterface>::IID)?
                .role::<dyn ViewInputControlInterface>()
                .filter(same)
        })
        .map_or(0, |c| c.get_id())
}

/// cSC4ViewInputControlNetworkTool (sizeof 0x88).
pub struct ViewInputControlNetworkTool {
    pub base: ViewInputControl,
    /// The terrain's view, fetched from the terrain service, with a reference added at Init.
    pub terrain_view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// The cell width (set in Init; the constructor does not write it: in the port it starts at 0).
    pub cell_width: Cell<f32>,
    /// The last position under the cursor (-1.0 at the start).
    pub last_pos: Cell<[f32; 3]>,
    /// The effect "`local_tile_outline`".
    pub tile_outline: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The local grid helper (`LocalGridHelper`).
    pub grid: LocalGridHelper,
    /// The network tool, taken from the network manager together with its type.
    pub network_tool: RefCell<Option<Rc<dyn NetworkToolInterface>>>,
    /// The tool's UI, fetched through the tool.
    pub ui: RefCell<Option<Rc<dyn NetworkToolUIInterface>>>,
    /// Network type of the tool, from the network manager's enum.
    pub network_type: Cell<u32>,
    /// Whether the left button is pressed (set on left mouse down, cleared on left mouse up).
    pub mouse_down: Cell<bool>,
    /// Self handle: `target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<ViewInputControlNetworkTool>,
}

impl ViewInputControlNetworkTool {
    /// Starts with no view, outline effect, network tool or UI links. The three last-position floats start at -1.0. The grid helper is constructed, the network type is stored, and the pressed flag is cleared.
    pub fn new(network_type: NetworkManager_eNetworkType) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            base: ViewInputControl::new(),
            terrain_view: RefCell::new(None),
            cell_width: Cell::new(0.0),
            last_pos: Cell::new([-1.0; 3]),
            tile_outline: RefCell::new(None),
            grid: LocalGridHelper::new(),
            network_tool: RefCell::new(None),
            ui: RefCell::new(None),
            network_type: Cell::new(network_type.0),
            mouse_down: Cell::new(false),
            me: me.clone(),
        })
    }

    fn ui(&self) -> Rc<dyn NetworkToolUIInterface> {
        self.ui.borrow().clone().expect("+0x78 cISC4NetworkToolUI")
    }

    /// `this + 0x40` como MessageTarget2Interface.
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("SC4ViewInputControlNetworkTool outside the Rc") as TargetRef
    }

    /// Stops the outline (`tile_outline`) if it is on (checks whether it is started, then stops
    /// it):
    /// `OnMouseDownL`, `OnMouseMove`, `OnMouseExit`.
    fn stop_outline(&self) {
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx
            && fx.is_started()
        {
            fx.stop(VisualEffectTransitionType(0));
        }
    }

    /// Initializes the tool. The base initialization runs through `init_with`.
    pub fn init(&self) -> bool {
        self.init_with(::av_lib::view_input_control::ViewInputControl::init)
    }

    /// The body of `init`, with the base's init passed as a closure so tests can substitute a fake (the base's window-manager call is `todo!` in av_lib). If already initialized, returns true at once. Otherwise, in order:
    /// - Gets the network tool for the network type from the network manager, stores it, and calls its `init`.
    /// - Clears the UI link and gets the tool's UI.
    /// - Sets the view input control ID and cursor ID directly from the UI.
    /// - Runs the base init. If it succeeded, attaches the UI to the view and enters the UI.
    /// - Registers for the view input control change message, without a null test on the message service.
    /// - If there is a terrain: sets the cell width from it and takes a reference to the view.
    /// - Inits the grid helper. If the outline is unset, creates the `local_tile_outline` effect.
    /// - Marks itself initialized and returns the base's result.
    ///   The previous view reference is overwritten without a separate release, since it is never set when `init` runs (`shutdown` clears it). Here the old `Rc` simply drops.
    pub fn init_with(&self, base_init: impl FnOnce(&ViewInputControl) -> bool) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() null: the original falls over");
        let tool = nm
            .get_network_tool(NetworkManager_eNetworkType(self.network_type.get()), true)
            .expect("GetNetworkTool(type, true) null: the original falls into Init");
        let old = self.network_tool.borrow_mut().replace(tool);
        drop(old);
        let tool = self.network_tool.borrow().clone().expect("+0x70 cISC4NetworkTool");
        tool.init();

        let old = self.ui.borrow_mut().take();
        drop(old);
        *self.ui.borrow_mut() = tool.get_ui_tool();
        let id = self.ui().view_input_control_id();
        self.base.id.set(id.cast_unsigned());
        let cursor = self.ui().cursor_id();
        self.base.cursor_id.set(cursor.cast_unsigned());

        let r = base_init(&self.base);
        if r {
            let v = self.base.view3d.borrow().clone();
            self.ui().attach_to_view(v.as_ref());
            self.ui().enter_ui();
        }
        ms2().expect("SL::spMS2").subscribe::<msg::ViewInputControlChanged>(&self.target());
        if let Some(terrain) = ctx().try_terrain() {
            self.cell_width.set(terrain.cell_width());
            let view = terrain.get_view();
            *self.terrain_view.borrow_mut() = view;
        }
        self.grid.init();
        if self.tile_outline.borrow().is_none() {
            let em = ctx().effects_manager();
            let mut fx = None;
            em.create_visual_effect_by_name(TILE_OUTLINE_EFFECT, &mut fx);
            *self.tile_outline.borrow_mut() = fx;
        }
        self.base.initialized.set(true);
        r
    }

    /// If not initialized, returns true. Otherwise clears the view's cursor text and cost indicator (indicator off), shuts down the grid helper, drops the view reference, stops and releases the outline, removes the message registration, leaves the UI and detaches it from the view, shuts down and drops the network tool, shuts down and drops the UI, then returns the base's shutdown.
    /// The message service, network tool and UI links are not tested for null.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let v = view3d(&self.base);
        v.clear_cursor_text(CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        self.grid.shutdown();
        let tv = self.terrain_view.borrow_mut().take();
        drop(tv);
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx {
            if fx.is_started() {
                fx.stop(VisualEffectTransitionType(0));
            }
            let old = self.tile_outline.borrow_mut().take();
            drop(old);
        }
        let ms2 = ms2().expect("SL::spMS2");
        ms2.unsubscribe::<msg::ViewInputControlChanged>(&self.target());
        let ui = self.ui();
        ui.leave_ui();
        ui.attach_to_view(None);
        let tool = self.network_tool.borrow().clone().expect("+0x70 cISC4NetworkTool");
        tool.shutdown();
        drop(tool);
        let old = self.network_tool.borrow_mut().take();
        drop(old);
        self.ui().shutdown();
        drop(ui);
        let old = self.ui.borrow_mut().take();
        drop(old);
        self.base.shutdown()
    }

    /// Always checks whether the view is on top first. Returns false for Escape or when the view is not on top.
    /// Otherwise, if the UI is active, cancels its input; if not, ends input. Returns true.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        let on_top = self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>());
        if vkey != VK_ESCAPE || !on_top {
            return false;
        }
        let ui = self.ui.borrow().clone();
        if let Some(ui) = ui
            && ui.is_active()
        {
            self.ui().cancel_input();
            self.end_drag_state();
            return true;
        }
        self.base.end_input();
        true
    }

    /// Stops keyboard scrolling, captures the mouse, sets the pressed flag, stops the outline, hides the grid, forwards the press to the UI, and sets the cursor to the UI's cursor ID. Returns the UI's result.
    pub fn on_mouse_down_l(&self, x: i32, z: i32, modifiers: u32) -> bool {
        view3d(&self.base).kill_keyboard_scrolling();
        self.base.set_capture();
        self.mouse_down.set(true);
        self.stop_outline();
        self.grid.show_effect(false);
        let ui = self.ui();
        let r = ui.on_mouse_down_l(x, z, modifiers);
        let id = ui.cursor_id();
        ViewInputControlInterface::set_cursor_by_id(self, id.cast_unsigned());
        r
    }

    /// Without the button pressed, returns false. Otherwise releases capture, clears the pressed flag, restarts the outline (start at 0) if it is not running, forwards the release to the UI, and sets the cursor to the UI's cursor ID.
    pub fn on_mouse_up_l(&self, x: i32, z: i32, modifiers: u32) -> bool {
        if !self.mouse_down.get() {
            return false;
        }
        self.base.release_capture();
        self.mouse_down.set(false);
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx
            && !fx.is_started()
        {
            fx.start(VisualEffectTransitionType(0));
        }
        let ui = self.ui();
        let r = ui.on_mouse_up_l(x, z, modifiers);
        let id = ui.cursor_id();
        ViewInputControlInterface::set_cursor_by_id(self, id.cast_unsigned());
        r
    }

    /// Picks the terrain at the last mouse position. On a hit, x and z snap to the cell centre: `floor(v / w) * w + 0.5 * w`, computed in double and cast to float.
    /// The position counts as changed if x, y or z differs by at least 0.0001 (checked in that order). It is always stored.
    /// With no hit, or while the mouse is captured: stops the outline and hides the grid.
    /// On a hit, not captured, with a changed position: moves the grid to the position and shows it unless the grid's display flag is set. With the outline, sets its source transform: an identity transform translated to the stroke's corner (the position minus `(n-1)*w*0.5` in x and z when the pen width gives n > 1), scaled by `w*n`, with flag 1 if the scale is exactly 1.0 and 3 otherwise, and kind 2. Starts the outline if stopped.
    /// Then forwards the move to the UI.
    /// On a hit with the button pressed: reads the directional cursor base. Without bit 0x10 in the modifiers, cancels the UI's input if the UI is active and returns true. With it, when the base is nonzero and the last drag direction is >= 0, sets the cursor to `((dir - 2*rot) & 7) + base`, where `rot` is the camera rotation.
    pub fn on_mouse_move(&self, x: i32, z: i32, modifiers: u32) -> bool {
        let v = view3d(&self.base);
        let mut p = self.last_pos.get();
        let picked = v.pick_terrain(x, z, &mut p, false);
        let mut snapped = false;
        if picked {
            let w = f64::from(self.cell_width.get());
            let fx = sse_div(f64::from(p[0]), w).floor();
            let fx = sse_mul(fx, w);
            let half = sse_mul(0.5, w);
            p[0] = sse_add(fx, half).to_f32_lossy();
            let fz = sse_div(f64::from(p[2]), w).floor();
            let fz = sse_mul(fz, w);
            p[2] = sse_add(fz, half).to_f32_lossy();
            snapped = true;
        }
        let last = self.last_pos.get();
        let changed = !(near(p[0] - last[0]) && near(p[1] - last[1]) && near(p[2] - last[2]));
        self.last_pos.set(p);

        if snapped && !ViewInputControlInterface::am_capturing(self) {
            if changed {
                self.grid.set_position(&Vector3 { x: p[0], y: p[1], z: p[2] });
                let tv = self.terrain_view.borrow().clone().expect("+0x48 cISTETerrainView");
                let grid_flag = tv.get_display_grid_flag();
                self.grid.show_effect(!grid_flag);
                let fx = self.tile_outline.borrow().clone();
                if let Some(fx) = fx {
                    let (mut n, mut m) = (0i32, 0i32);
                    self.ui().pen_width(&mut n, &mut m);
                    let w = self.cell_width.get();
                    let (tx, tz) = if n > 1 {
                        let off = sse_mulss(sse_mulss((n - 1).to_f32_lossy(), w), 0.5);
                        (sse_subss(p[0], off), sse_subss(p[2], off))
                    } else {
                        (p[0], p[2])
                    };
                    let scale = sse_mulss(w, n.to_f32_lossy());
                    let mut t = Transform::default();
                    t.rot.rows[0].x = 1.0;
                    t.rot.rows[1].y = 1.0;
                    t.rot.rows[2].z = 1.0;
                    t.trans_scale = [tx, p[1], tz, scale];
                    t.flags = if scale == 1.0 { 1 } else { 3 };
                    t.generation = 2;
                    fx.set_source_transform(&t);
                    if !fx.is_started() {
                        fx.start(VisualEffectTransitionType(0));
                    }
                }
            }
        } else {
            self.stop_outline();
            self.grid.show_effect(false);
        }

        let ui = self.ui();
        let r = ui.on_mouse_move(x, z, modifiers);
        if !snapped || !self.mouse_down.get() {
            return r;
        }
        let cursor_base = ui.directional_cursor_base();
        if modifiers & MOD_DIRECTIONAL_CURSOR == 0 {
            let ui2 = self.ui.borrow().clone();
            if let Some(ui2) = ui2
                && ui2.is_active()
            {
                self.ui().cancel_input();
            }
            self.end_drag_state();
            return true;
        }
        if cursor_base == 0 {
            return r;
        }
        let dir = ui.last_drag_direction();
        if dir < 0 {
            return r;
        }
        let rot = camera_rotation(&*view3d(&self.base));
        let idx = (dir.wrapping_sub(rot.wrapping_add(rot)) & 7).wrapping_add(cursor_base);
        ViewInputControlInterface::set_cursor_by_id(self, idx.cast_unsigned());
        r
    }

    /// Leaves the pressed state: the button is no longer held and the mouse capture is released, so a drag cannot stay stuck.
    fn end_drag_state(&self) {
        self.mouse_down.set(false);
        self.base.release_capture();
    }

    /// Ends a drag that lost the capture while the button was held. Releases capture, stops the outline, hides the grid, clears the cursor text and the cost indicator (off). Returns true.
    pub fn on_mouse_exit(&self) -> bool {
        // A held button without the capture means the release can no longer be expected here. A tool pushed on top
        // (camera scroll) also sends the exit, but while the drag still holds the capture, and must keep the drag.
        // Without a held button an active UI is a pending bridge choice, which has to survive the cursor leaving.
        if self.mouse_down.get() && !ViewInputControlInterface::am_capturing(self) {
            let ui = self.ui.borrow().clone();
            if let Some(ui) = ui
                && ui.is_active()
            {
                ui.cancel_input();
            }
            self.mouse_down.set(false);
        }
        self.base.release_capture();
        self.stop_outline();
        self.grid.show_effect(false);
        let v = view3d(&self.base);
        v.clear_cursor_text(CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        true
    }

    /// Only handles the view input control change message type; any other type returns false.
    /// If the new control is this object, returns true. Otherwise continues in `do_message_other` with its ID.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let old_control_ptr = msg::match_msg!(msg {
            msg::ViewInputControlChanged(m) => m.old_control_ptr,
            _ => return false,
        });
        if old_control_ptr == std::ptr::from_ref::<Self>(self) as u64 {
            return true;
        }
        let id = changed_input_control_id(&self.base, msg);
        self.do_message_other(id)
    }

    /// If the ID is 0x48e2a1f8, returns true. Otherwise cancels the UI's input (if there is a UI), calls `on_mouse_exit`, clears the pressed flag, and returns true.
    pub fn do_message_other(&self, id: u32) -> bool {
        if id == ID_KEEPS_NETWORK_TOOL {
            return true;
        }
        let ui = self.ui.borrow().clone();
        if let Some(ui) = ui {
            ui.cancel_input();
        }
        self.on_mouse_exit();
        self.mouse_down.set(false);
        true
    }
}

impl Drop for ViewInputControlNetworkTool {
    /// Drops the UI and network tool links, the grid helper (releasing its effect), and the outline link, then the base, in that order.
    fn drop(&mut self) {
        self.ui.get_mut().take();
        self.network_tool.get_mut().take();
        self.grid.drop_d1();
        self.tile_outline.get_mut().take();
        self.base.drop_d2();
    }
}

impl Object for ViewInputControlNetworkTool {
    // The message target interface gives the message target subobject. The other interfaces come from the base view input control.
    framework::interfaces! { ViewInputControlNetworkTool {
        dyn MessageTarget2Interface,
        dyn Object,
        dyn ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The reference count is the base's, as for the other view input controls. The last release runs final release, which calls this class's `shutdown`.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Release uses the base's count. The final release calls this class's `shutdown`.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl MessageTarget2Interface for ViewInputControlNetworkTool {
    /// Non-virtual entry point for `do_message`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        ViewInputControlNetworkTool::do_message(self, msg)
    }
}

impl ViewInputControlInterface for ViewInputControlNetworkTool {
    fn init(&self) -> bool {
        ViewInputControlNetworkTool::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlNetworkTool::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, window: Option<&Rc<dyn WinInterface>>) {
        ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlNetworkTool::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkTool::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkTool::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkTool::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlNetworkTool::on_mouse_exit(self)
    }
    fn activate(&self) {
        ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod tests_changed_input_control_id {
    //! Reads the ID of the control carried by the input control change message the view sends. The view stores the control and its address in the message.
    use super::*;
    use framework::DynObj;
    use framework::message2::{Message2, StandardMessage};
    use framework::object::InterfaceId;

    struct Ctl;
    impl Object for Ctl {}
    impl FakeViewInputControlInterface for Ctl {
        fn get_id(&self) -> u32 {
            0x4c3b_2a19
        }
    }

    /// A message for changing the input control: the standard part plus the control it names.
    struct ChangeMsg {
        base: Rc<StandardMessage>,
        control: Option<Rc<dyn ViewInputControlInterface>>,
    }
    impl Message2 for ChangeMsg {
        framework::delegate! { to self.base;
            fn get_type(&self) -> u32;
            fn set_type(&self, t: u32);
            fn get_has_data(&self, n: usize) -> bool;
            fn get_data(&self, n: usize) -> u64;
            fn set_data(&self, n: usize, v: u64);
            fn get_string(&self) -> Option<String>;
            fn set_string(&self, s: Option<String>);
            fn get_unknown(&self) -> Option<Rc<dyn Object>>;
            fn set_unknown(&self, u: Option<Rc<dyn Object>>);
        }
        fn query_message_face(&self, iid: u32) -> Option<DynObj> {
            if iid != <dyn ViewInputControlInterface>::IID {
                return None;
            }
            self.control.clone().map(|o| framework::answer!(dyn ViewInputControlInterface, o))
        }
    }

    fn change_msg(control: Option<Rc<dyn ViewInputControlInterface>>) -> MessageRef {
        let addr = control.as_ref().map_or(0, |c| Rc::as_ptr(c).cast::<()>() as u64);
        let m: MessageRef = Rc::new(ChangeMsg { base: StandardMessage::new(), control });
        m.set_type(<msg::ViewInputControlChanged as msg::MessageId>::ID);
        m.set_data(2, addr);
        m
    }

    /// Behaviour: the new control's ID comes from the message's own `control` even when it is no
    /// longer the view's current one, with no reader installed.
    /// Why: a right click pushes `CityScroll` and pops it in the same pump turn, so the queued message
    /// names a control that is not current any more; the port then demanded a reader nobody installs
    /// and panicked (crash to desktop on a trackpad right click). The original only reads the
    /// message's ID.
    #[test]
    fn id_of_a_control_that_is_not_current() {
        let tool = ViewInputControlNetworkTool::new(NetworkManager_eNetworkType(0));
        let c: Rc<dyn ViewInputControlInterface> = Rc::new(Ctl);
        assert_eq!(changed_input_control_id(&tool.base, &change_msg(Some(c))), 0x4c3b_2a19);
    }

    /// Behaviour: a message with no control behind it (another class, null `control`) answers ID 0
    /// instead of panicking. Unlike the original game, which would look up the ID on null and
    /// crash.
    #[test]
    fn no_control_gives_id_zero() {
        let tool = ViewInputControlNetworkTool::new(NetworkManager_eNetworkType(0));
        assert_eq!(changed_input_control_id(&tool.base, &change_msg(None)), 0);
    }
}

#[cfg(test)]
mod tests_drag_state;
