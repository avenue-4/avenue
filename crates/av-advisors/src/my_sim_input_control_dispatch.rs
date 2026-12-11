//! Pylon occupant filter for the `MySim` input dispatch.

use framework::object::RoleLookup as _;

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::rc::Rc;

use ::av_lib::occupant_filter::{ComSelf, OccupantFilter};
use av_iface::*;

/// Interface ID of the pylon-occupant face, queried by the occupant filter's inclusion check.
pub const IID_PYLON_OCCUPANT: u32 = 0xc9b6d7d6;
/// The occupant type of a pylon, matching the pylon entry in the occupant filter's type table.
pub const OCCUPANT_TYPE_PYLON: u32 = 0xa9b6d7de;

/// A filter built on the occupant-filter base that accepts only pylons standing still and owned by a `MySim`. It needs no teardown beyond the default, so it implements no Drop.
#[derive(Default)]
pub struct MySimPylonFilter {
    pub base: OccupantFilter,
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
}

impl MySimPylonFilter {
    pub fn new() -> Self {
        Self { base: OccupantFilter::new(), me: ComSelf::default() }
    }
}

impl MySimPylonFilter {
    /// The filter as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }
}

impl Object for MySimPylonFilter {
    // The three interface IDs are answered by the inherited occupant-filter query. Adding a reference clones the `Rc` the face holds.
    framework::interfaces! { MySimPylonFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
    // Reference counting is inherited with no side effects, using the default unknown-interface behaviour.
}

impl OccupantFilterInterface for MySimPylonFilter {
    /// Includes an occupant only if it is a pylon, its UI state is nonzero, it is not being dragged, and it has a pylon owner that answers the `MySim` interface. The `MySim` reference is released before the pylon reference.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        if occ.get_type() != OCCUPANT_TYPE_PYLON {
            return false;
        }
        let Some(pylon) = occ.as_pylon_occupant() else {
            return false;
        };
        if pylon.get_ui_state() == PylonOccupantUIState(0) {
            return false;
        }
        if pylon.get_drag_state() {
            return false;
        }
        let Some(owner) = pylon.get_pylon_owner() else { return false };
        let sim = framework::concrete_slot::role_of::<dyn MySimInterface, _>(&owner);
        sim.is_some()
    }
    // Type and property-holder inclusion checks are delegated to the base filter.
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

impl Serializable for MySimPylonFilter {
    // Serialisation and class-ID queries are delegated to the base filter.
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

// Dispatch control that drags the MySim's pylon.
// The timer is a `Box<dyn TimerStream>` injected by the constructor, since the timer type is not in the framework and this crate does not depend on avenue. This is the same approach as MySim.
// The MySim is held as `Rc<MySim>`, and the pylon filter is stored as the concrete filter type.
// Explicit add-ref and release calls beyond the auto ref-count guard in `set_hover_pylon` become `add_ref` and `release` calls on the pylon. The memory itself belongs to the `Rc`.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use ::av_lib::load_save_help::TimerStream;
use ::av_lib::view_input_control::ViewInputControl;
use framework::message2::{MessageRef, MessageServer2Interface, Subscriptions, TargetRef};
use framework::{match_msg, subscriptions};

use crate::my_sim::MySim;

/// Interface ID of the message-target face of the dispatch control.
pub const IID_IGZ_MESSAGE_TARGET2_DISPATCH_CONTROL: u32 = 0x4522_94aa;
/// The ID and cursor are both set from one 64-bit constant: the ID is the low 32 bits and the cursor is the high 32 bits.
pub const MY_SIM_DISPATCH_CONTROL_ID: u32 = 0xebab_04a9;
pub const MY_SIM_DISPATCH_CURSOR_ID: u32 = 0x2bac_4970;
/// Notifications subscribed to on init, in this order.
pub const DISPATCH_CONTROL_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::ViewInputControlChanged,
    msg::DispatchBegun,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::DispatchEnded,
    msg::SimsChanged,
];
/// Order in which shutdown cancels the notifications: the reverse of the subscription order.
pub const DISPATCH_CONTROL_NOTIFICATIONS_SHUTDOWN: Subscriptions = subscriptions![
    msg::SimsChanged,
    msg::ViewInputControlChanged,
    msg::DispatchBegun,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::DispatchEnded,
];
/// The cursor text that Shutdown clears on the 3D view (`1238379597`).
pub const DISPATCH_CONTROL_CURSOR_TEXT: u32 = 0x49d0_2c4d;
/// tUIState that `SetHoverPylon` sets on the pylon that leaves (1) and on the one that enters (3).
pub const PYLON_UI_STATE_NORMAL: u32 = 1;
pub const PYLON_UI_STATE_HOVER: u32 = 3;

/// The drag/hover cursor (`OnMouseMove`: `330381520`).
pub const DISPATCH_DRAG_CURSOR: u32 = 330_381_520;

use framework::cast::*;
use framework::x86::cvttss2si;

/// Projects a point onto viewport coordinates using the shared view-utilities service.
fn project_point_to_viewport_coordinates_2d(point: &mut [f32; 3]) {
    ctx().view_utilities().project_point_to_viewport_coordinates_2d(point);
}

/// Calls `RemoveAllViewInputControls(false)` on the shared 3D view, with no null check.
fn view3d_remove_all_view_input_controls() {
    let v = ctx().view3d();
    v.remove_all_view_input_controls(false);
}

/// Reads the new control's ID from the message payload with `GetVoid2()` and `GetID()`. The message carries only the address, so the control is the view's current control when the address matches. Otherwise it is the control that the change-input-control message returns through its view-input-control face (`query_message_face`).
fn new_control_id(ctl: &MySimInputControlDispatch, msg: &MessageRef, addr: u64) -> u32 {
    let cur = ctl.base.view3d.borrow().clone().and_then(|v| v.get_current_view_input_control());
    if let Some(c) = cur.filter(|c| Rc::as_ptr(c).cast::<()>() as u64 == addr) {
        return c.get_id();
    }
    msg.query_message_face(<dyn ViewInputControlInterface as framework::object::InterfaceId>::IID)
        .and_then(|f| f.role::<dyn ViewInputControlInterface>())
        .expect("GetVoid2 null after the test (the original does not test it)")
        .get_id()
}

/// Message posted by the mouse-down handler when the pylon is picked up or dropped.
pub const MSG_DISPATCH_PYLON_GRAB: u32 = <msg::DispatchPylonGrab as MessageId>::ID;

/// Restarting the timer is the same as resetting it and then starting it at the current SDL tick count. The `TimerStream` trait has no restart, so this helper performs both steps.
fn timer_restart(t: &mut dyn TimerStream) {
    t.reset();
    t.start();
}

/// Reads the altitude at (x, z) from the city's terrain (`get_terrain`); the original
/// does not test for null.
fn terrain_altitude(x: f32, z: f32) -> f32 {
    let city = ctx().city();
    let t = city.get_terrain().expect("GetTerrain: the original does not test");
    t.get_altitude(x, z)
}

/// `SL::spMS2` as MessageServer2Interface.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as Render3DInterface (the original does not test null).
fn sl_renderer() -> Rc<dyn Render3DInterface> {
    let any = ctx().renderer();
    any.clone()
}

fn same_opt<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// Dispatch for the My Sim input control, built on the view input control (`base`) and
/// a message target interface.
pub struct MySimInputControlDispatch {
    me: Weak<MySimInputControlDispatch>,
    /// The view input control that this dispatch builds on.
    pub base: ViewInputControl,
    /// Set to 4 in the constructor.
    pub value_48: Cell<i32>,
    pub can_dispatch: Cell<u8>,
    /// The drag offset applied to the pylon, as x and y.
    pub drag_offset_x: Cell<i32>,
    pub drag_offset_y: Cell<i32>,
    /// A timer stream.
    pub timer: RefCell<Box<dyn TimerStream>>,
    /// The cursor ID, set during init.
    pub default_cursor_id: Cell<u32>,
    /// The pylon under the mouse (an automatically reference-counted pointer).
    pub hover_pylon: RefCell<Option<Rc<dyn PylonOccupantInterface>>>,
    /// A string.
    pub text: RefCell<EngineString>,
    pub active: Cell<bool>,
    /// The pylon filter of Pick.
    pub filter: RefCell<Option<Rc<MySimPylonFilter>>>,
    /// The `MySim`, held with an added reference.
    pub my_sim: RefCell<Option<Rc<MySim>>>,
    /// The pylon's position at the start of the drag.
    pub drag_start_pos: Cell<[f32; 3]>,
    /// The pylon's dispatch state at the start of the drag.
    pub drag_start_state: Cell<i32>,
}

impl MySimInputControlDispatch {
    /// Builds the dispatch control on top of its base, with the base unit and the timer unit both set to 4. The given timer is used. Position and drag fields start at zero, the pylon and text slots start empty, and the `MySim` is held by a new reference.
    pub fn new(my_sim: Option<&Rc<MySim>>, timer: Box<dyn TimerStream>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base: ViewInputControl::new(),
            value_48: Cell::new(4),
            can_dispatch: Cell::new(0),
            drag_offset_x: Cell::new(0),
            drag_offset_y: Cell::new(0),
            timer: RefCell::new(timer),
            default_cursor_id: Cell::new(0),
            hover_pylon: RefCell::new(None),
            text: RefCell::new(EngineString::new()),
            active: Cell::new(false),
            filter: RefCell::new(None),
            my_sim: RefCell::new(my_sim.cloned()),
            drag_start_pos: Cell::new([0.0; 3]),
            drag_start_state: Cell::new(0),
        })
    }

    /// `this + 0x40` as MessageTarget2Interface.
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4MySimInputControlDispatch vivo")
    }

    /// If already initialised, returns true. Otherwise sets the ID and cursor, sets the timer's units to 4, initialises the base, subscribes to the six notifications on the message service if one exists, marks the control active, and installs a new pylon filter, releasing any previous one. Returns true.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(MY_SIM_DISPATCH_CONTROL_ID);
        self.base.cursor_id.set(MY_SIM_DISPATCH_CURSOR_ID);
        self.default_cursor_id.set(MY_SIM_DISPATCH_CURSOR_ID);
        self.timer.borrow_mut().set_units(4);
        self.base.init();
        if let Some(ms2) = sl_ms2() {
            let t = self.target();
            DISPATCH_CONTROL_NOTIFICATIONS.add(&*ms2, &t);
        }
        self.active.set(true);
        let f = MySimPylonFilter::new().into_rc();
        let old = self.filter.borrow_mut().replace(f);
        drop(old);
        true
    }

    /// Returns true straight away if not initialised. Otherwise clears the cursor text on the view if there is one, cancels the notifications, and releases the hovered pylon, setting its UI state to 1.
    /// If the `MySim`'s pylon (from `DispatchToolGetPylon`) is being dragged, its position and the dispatch tool state are restored to the values saved at the start of the drag.
    /// Then `DispatchToolEnd` is called, and if a pylon exists its drag state is cleared. Finally the pylon filter is released, the base shutdown runs, and true is returned.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let v3d = self.base.view3d.borrow().clone();
        if let Some(v) = v3d {
            v.clear_cursor_text(DISPATCH_CONTROL_CURSOR_TEXT);
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.target();
            DISPATCH_CONTROL_NOTIFICATIONS_SHUTDOWN.remove(&*ms2, &t);
        }
        let hover = self.hover_pylon.borrow().clone();
        if let Some(p) = hover {
            p.set_ui_state(PylonOccupantUIState(PYLON_UI_STATE_NORMAL));
            drop(p);
            let old = self.hover_pylon.borrow_mut().take();
            drop(old);
        }
        let sim = self.my_sim.borrow().clone().expect("cSC4MySimInputControlDispatch +0xb8 null");
        match sim.dispatch_tool_get_pylon() {
            None => {
                sim.dispatch_tool_end();
            }
            Some(p) => {
                if p.get_drag_state() {
                    let occ = p.as_occupant().expect("AsOccupant null");
                    occ.set_position(&self.drag_start_pos.get());
                    p.set_dispatch_state(DispatchManagerDispatchState(self.drag_start_state.get().cast_unsigned()));
                }
                sim.dispatch_tool_end();
                p.set_drag_state(false);
            }
        }
        let old = self.filter.borrow_mut().take();
        drop(old);
        self.base.shutdown();
        true
    }

    /// Calls the base's `IsKeyToBePassed` and always returns false.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        self.base.is_key_to_be_passed(vkey, modifiers);
        false
    }

    /// Picks the pylon under the given screen point with the renderer, using the pylon filter. The hit's owner must answer the pylon-occupant interface, and that pylon's owner must answer the `MySim` interface. Returns the pylon with a new reference, or `None` on any failure.
    pub fn pick_pylon_occupant(&self, x: i32, y: i32) -> Option<Rc<dyn PylonOccupantInterface>> {
        let r = sl_renderer();
        let mut inst: Option<Rc<dyn ModelInstanceInterface>> = None;
        let filter: Option<Rc<dyn OccupantFilterInterface>> =
            self.filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        if !r.pick(x, y, filter.as_ref(), &mut inst) {
            return None;
        }
        let inst = inst.expect("Pick true with null instance");
        let pylon = av_iface::handle_occupant(&inst.get_owner()?)?.as_pylon_occupant()?;
        framework::concrete_slot::role_of::<dyn MySimInterface, _>(&pylon.get_pylon_owner()?)?;
        Some(pylon)
    }

    /// If the given `MySim` is already current, returns true. Otherwise ends the dispatch tool on the current `MySim` (skipped if there is none), re-reads the current `MySim`, and if it still differs from the new one, swaps in the new one, taking a reference to it and releasing the old. Returns true.
    pub fn set_new_my_sim(&self, sim: Option<&Rc<MySim>>) -> bool {
        if same_opt(self.my_sim.borrow().as_ref(), sim) {
            return true;
        }
        let cur = self.my_sim.borrow().clone().expect("cSC4MySimInputControlDispatch +0xb8 null");
        cur.dispatch_tool_end();
        drop(cur);
        if same_opt(self.my_sim.borrow().as_ref(), sim) {
            return true;
        }
        let old = std::mem::replace(&mut *self.my_sim.borrow_mut(), sim.cloned());
        drop(old);
        true
    }

    /// If the hovered pylon is unchanged, does nothing. The pylon being left has its UI state set to 1 and its references released. The pylon being entered gets extra references and its UI state set to 3.
    pub fn set_hover_pylon(&self, p: Option<&Rc<dyn PylonOccupantInterface>>) {
        let cur = self.hover_pylon.borrow().clone();
        if same_opt(cur.as_ref(), p) {
            return;
        }
        if let Some(c) = cur {
            c.set_ui_state(PylonOccupantUIState(PYLON_UI_STATE_NORMAL));
            // PylonOccupant's count (Occupant: FinalRelease at the last Release)
            framework::refcount::release(&*c); // Drops the explicit reference held on the pylon being left.
            drop(c);
            let old = self.hover_pylon.borrow_mut().take();
            drop(old);
        }
        // `hover_pylon` is null here: the new one (not null) enters.
        let Some(p) = p else { return };
        *self.hover_pylon.borrow_mut() = Some(p.clone());
        framework::refcount::add_ref(&**p); // Takes an explicit reference on the pylon being entered.
        let cur = self.hover_pylon.borrow().clone().expect("+0x78");
        cur.set_ui_state(PylonOccupantUIState(PYLON_UI_STATE_HOVER));
    }

    /// Calls `Shutdown()`. Memory is freed by the `Rc`, so no explicit deletion happens here.
    pub fn final_release(&self) {
        ViewInputControlInterface::shutdown(self);
    }

    /// Never stacks with other input controls, so returns false.
    pub fn should_stack(&self) -> bool {
        false
    }

    // Handles incoming messages and returns true or false depending on the message.
    // Control swap (164149482): when this control is leaving for a control other than `0x48e2a1f8`, it is marked inactive, cursor text is cleared, and the hover pylon is dropped. If the MySim's pylon is being dragged, it is returned to its starting position and state. When this control is entered, it is marked active. Returns true.
    // Pylon removed (`0x99ef1143`): if the pylon under the mouse is the one in the message, it is released. Returns true.
    // Messages `0x894671f6` and `0xe94671eb` to `0xe94671ed` return true.
    // `0xaa25827c` with the MySim inactive removes all view input controls from the 3D view and returns false.
    // All other messages return false.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let me = self.me.as_ptr().cast::<()>() as u64;
        match_msg!(msg {
            msg::ViewInputControlChanged(_) => {
                let v4 = msg.get_data(1);
                let v6 = msg.get_data(2);
                // The new control's ID is read only when this control is the one being left.
                if me == v4 && me != v6 && (v6 == 0 || new_control_id(self, msg, v6) != 1_222_812_152) {
                    self.active.set(false);
                    if let Some(v) = self.base.view3d.borrow().clone() {
                        v.clear_cursor_text(DISPATCH_CONTROL_CURSOR_TEXT);
                    }
                    self.set_hover_pylon(None);
                    let sim =
                        self.my_sim.borrow().clone().expect("cSC4MySimInputControlDispatch +0xb8 null");
                    let Some(p) = sim.dispatch_tool_get_pylon() else { return true };
                    if !p.get_drag_state() {
                        return true;
                    }
                    p.as_occupant().expect("AsOccupant").set_position(&self.drag_start_pos.get());
                    p.set_dispatch_state(DispatchManagerDispatchState(
                        self.drag_start_state.get().cast_unsigned(),
                    ));
                    return true;
                }
                if me == v4 || me != v6 {
                    return true;
                }
                self.active.set(true);
                true
            }
            msg::SimsChanged(_) => {
                let Some(sim) = self.my_sim.borrow().clone() else { return false };
                if sim.is_active() {
                    return false;
                }
                view3d_remove_all_view_input_controls();
                false
            }
            msg::DispatchEnded(_) | msg::DispatchBegun(_) | msg::DispatchState5(_) | msg::DispatchDeactivated(_) => true,
            msg::OccupantRemoved(m) => {
                let v14 = m.occupant_ptr;
                let hp =
                    self.hover_pylon.borrow().clone().expect("+0x78 null: the original does not test");
                let occ = hp.as_occupant();
                let addr = occ.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64);
                if addr != v14 {
                    return true;
                }
                let old = self.hover_pylon.borrow_mut().take();
                drop(old);
                true
            }
            _ => false,
        })
    }

    /// Stores in the drag-offset fields the difference between the pylon's projected viewport position and the mouse position, truncated to integers.
    pub fn calculate_drag_pylon_offset(&self, p: &dyn PylonOccupantInterface, x: i32, y: i32) {
        let mut pos = [0.0f32; 3];
        p.as_occupant().expect("AsOccupant").get_position(&mut pos);
        project_point_to_viewport_coordinates_2d(&mut pos);
        self.drag_offset_x.set(cvttss2si(pos[0] - x.to_f32_lossy()));
        self.drag_offset_y.set(cvttss2si(pos[1] - y.to_f32_lossy()));
    }
    /// Runs the mouse-down body, then always plays result sound 0 through the base before returning.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _k: u32) -> bool {
        let r = self.on_mouse_down_l_body(x, y);
        self.base.play_result_sound(0);
        r
    }

    /// Returns false without a view. The `MySim`'s pylon comes from `DispatchToolGetPylon`.
    /// A double click is a timer that is running with elapsed time of at most 499 ms. The timer is then reset. Otherwise it is restarted.
    /// If a pylon is being dragged: a double click posts the pylon-grab message with 1 and the `MySim`. A single click picks the terrain at the mouse plus the drag offset and, on a hit, moves the pylon there at the terrain altitude. Then the drag state is cleared, `DispatchToolLockPylon(1)` is called, and true is returned.
    /// If the pylon is standing still, or there is no pylon but the terrain pick hit, it re-picks the pylon under the mouse. If none is found, returns false.
    /// Otherwise, with no pylon and no terrain hit, it begins the dispatch tool and picks the terrain at the mouse, sets the altitude, and if `DispatchToolCanDispatch` allows, places the new pylon there and locks it. Returns true.
    /// If a pylon is under the mouse, its owner becomes the `MySim` through `SetNewMySim`, and the pylon is locked with the double-click flag. The drag state is set to the opposite of the double-click flag, and the grab message is posted. For a single click the drag offset, position and tool state are kept. Returns true.
    fn on_mouse_down_l_body(&self, x: i32, y: i32) -> bool {
        let Some(v3d) = self.base.view3d.borrow().clone() else { return false };
        let sim = || {
            self.my_sim.borrow().clone().expect("cSC4MySimInputControlDispatch +0xb8 null: the original does not test")
        };
        let pylon = sim().dispatch_tool_get_pylon();
        let mut picked: Option<Rc<dyn PylonOccupantInterface>>;
        let dbl = {
            let mut t = self.timer.borrow_mut();
            if !t.is_timer_running() {
                timer_restart(&mut **t);
                false
            } else if t.get_elapsed_time().trunc::<u32>() <= 499 {
                // Double-click window: elapsed times up to 499 ms count as a double click.
                t.reset();
                true
            } else {
                timer_restart(&mut **t);
                false
            }
        };
        match pylon.as_ref() {
            Some(p) if p.get_drag_state() => {
                if dbl {
                    self.post_dispatch_message(1);
                } else {
                    let mut pos = [0.0f32; 3];
                    if v3d.pick_terrain(
                        x.wrapping_add(self.drag_offset_x.get()),
                        y.wrapping_add(self.drag_offset_y.get()),
                        &mut pos,
                        false,
                    ) {
                        pos[1] = terrain_altitude(pos[0], pos[2]);
                        p.as_occupant().expect("AsOccupant: the original does not test").set_position(&pos);
                    }
                }
                p.set_drag_state(false);
                sim().dispatch_tool_lock_pylon(true);
                return true;
            }
            Some(_) => {
                picked = self.pick_pylon_occupant(x, y);
            }
            None => {
                picked = self.pick_pylon_occupant(x, y);
                if picked.is_none() {
                    let p = sim().dispatch_tool_begin();
                    let mut pos = [0.0f32; 3];
                    if v3d.pick_terrain(x, y, &mut pos, false) {
                        pos[1] = terrain_altitude(pos[0], pos[2]);
                        if sim().dispatch_tool_can_dispatch(pos[0], pos[2]) {
                            let p = p.expect("DispatchToolBegin null: the original does not test");
                            p.as_occupant().expect("AsOccupant: the original does not test").set_position(&pos);
                            sim().dispatch_tool_lock_pylon(true);
                        }
                    }
                    return true;
                }
                if picked.is_none() {
                    picked = self.pick_pylon_occupant(x, y);
                }
            }
        }
        let Some(pp) = picked.clone() else { return false };
        let owner = pp.get_pylon_owner().expect("GetPylonOwner is null: the original does not test it");
        // Asks the owner for the sim interface, then reads the sim itself from this crate's slot.
        let new_sim = framework::concrete_slot::role_of::<dyn MySimInterface, _>(&owner)
            .map(|s| MySim::concrete(&s).expect("a pylon owner sim that this crate did not create"));
        self.set_new_my_sim(new_sim.as_ref());
        sim().dispatch_tool_lock_pylon(dbl);
        pp.set_drag_state(!dbl);
        self.post_dispatch_message(u32::from(dbl));
        if !dbl {
            self.calculate_drag_pylon_offset(&*pp, x, y);
            let mut pos = self.drag_start_pos.get();
            pp.as_occupant().expect("AsOccupant: the original does not test").get_position(&mut pos);
            self.drag_start_pos.set(pos);
            self.drag_start_state.set(pp.get_dispatch_state().0.cast_signed());
        }
        drop(new_sim);
        true
    }

    /// Posts the pylon-grab message with `d1` as its first argument. The current `MySim`, read at send time, is attached as the message's unknown-interface payload, or nothing if there is none. Receivers request the `MySim` interface from it.
    fn post_dispatch_message(&self, d1: u32) {
        let unk = self.my_sim.borrow().clone().map(|s| s as Rc<dyn Object>);
        let ms2 = sl_ms2();
        let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
        ::av_lib::utility::broadcast_message2(MSG_DISPATCH_PYLON_GRAB, d1, 0, 0, 0, unk, &svc);
    }
    /// Returns true without a view or without the `MySim`'s pylon.
    /// When the pylon is standing still, it picks the pylon under the mouse. If none is found, the cursor is the default and there is no hover. If one is found with a nonzero UI state, it becomes the hover with cursor 330381520. Otherwise there is no hover and the default cursor.
    /// While dragging, the cursor is 330381520. If the timer is stopped or at least 500 ms (after a reset), the terrain is picked at the mouse plus the drag offset. On a hit, the height is the terrain altitude, the can-dispatch result is recorded, and the pylon moves there (state 3) or stays in state 1.
    /// Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        let Some(v3d) = self.base.view3d.borrow().clone() else { return true };
        let sim = self.my_sim.borrow().clone().expect("cSC4MySimInputControlDispatch +0xb8 null");
        let Some(p) = sim.dispatch_tool_get_pylon() else { return true };
        if p.get_drag_state() {
            self.base.set_cursor_by_id(DISPATCH_DRAG_CURSOR);
            let running = self.timer.borrow().is_timer_running();
            let go = if !running {
                true
            } else if self.timer.borrow().get_elapsed_time().trunc::<u32>() >= 500 {
                self.timer.borrow_mut().reset();
                true
            } else {
                false
            };
            if go {
                let mut pos = [0.0f32; 3];
                if v3d.pick_terrain(
                    x.wrapping_add(self.drag_offset_x.get()),
                    y.wrapping_add(self.drag_offset_y.get()),
                    &mut pos,
                    false,
                ) {
                    let city = ctx().city();
                    let t = city.get_terrain().expect("GetTerrain: the original does not test");
                    pos[1] = t.get_altitude(pos[0], pos[2]);
                    let ok = sim.dispatch_tool_can_dispatch(pos[0], pos[2]);
                    self.can_dispatch.set(u8::from(ok));
                    if ok {
                        p.as_occupant().expect("AsOccupant").set_position(&pos);
                        p.set_dispatch_state(DispatchManagerDispatchState(3));
                    } else {
                        p.set_dispatch_state(DispatchManagerDispatchState(1));
                    }
                }
            }
        } else if let Some(h) = self.pick_pylon_occupant(x, y) {
            if h.get_ui_state().0 == 0 {
                self.set_hover_pylon(None);
                self.base.set_cursor_by_id(self.default_cursor_id.get());
            } else {
                self.set_hover_pylon(Some(&h));
                self.base.set_cursor_by_id(DISPATCH_DRAG_CURSOR);
            }
        } else {
            self.base.set_cursor_by_id(self.default_cursor_id.get());
            self.set_hover_pylon(None);
        }
        true
    }
}

impl Drop for MySimInputControlDispatch {
    /// Releases the `MySim`, the pylon filter, the text, the hover pylon and the timer, then the base, in that order.
    fn drop(&mut self) {
        drop(self.my_sim.get_mut().take());
        drop(self.filter.get_mut().take());
        *self.text.get_mut() = EngineString::new();
        drop(self.hover_pylon.get_mut().take());
        self.base.drop_d2();
    }
}

impl framework::message2::MessageTarget2Interface for MySimInputControlDispatch {
    fn do_message(&self, msg: &MessageRef) -> bool {
        MySimInputControlDispatch::do_message(self, msg)
    }
}

impl Object for MySimInputControlDispatch {
    // Message-target and unknown-interface IDs both return the message-target face. A new reference is a clone of the `Rc` the face holds. Other IDs are answered by the view-input-control base's query, and the view-input-control ID returns this control.
    framework::interfaces! { MySimInputControlDispatch {
        dyn Object,
        dyn framework::message2::MessageTarget2Interface,
        dyn ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count and returns the new value.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Decrements the reference count and returns the new value while the count is at least 2.
            // Otherwise runs final release and returns 0.
            framework::refcount::Op::Release => self.base.release_with(|| self.final_release()),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ViewInputControlInterface for MySimInputControlDispatch {
    fn init(&self) -> bool {
        MySimInputControlDispatch::init(self)
    }
    fn shutdown(&self) -> bool {
        MySimInputControlDispatch::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, new_id: u32) {
        ViewInputControlInterface::set_id(&self.base, new_id);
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
        MySimInputControlDispatch::should_stack(self)
    }
    fn on_character(&self, ch: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        MySimInputControlDispatch::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        MySimInputControlDispatch::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        MySimInputControlDispatch::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlInterface::on_mouse_exit(&self.base)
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
mod tests_change_input_control_id;

#[cfg(test)]
mod tests_control_state;
