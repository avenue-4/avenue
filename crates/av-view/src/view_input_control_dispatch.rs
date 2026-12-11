//! The pylon filter and the dispatch control. The occupant filter base and its macro live in `view_input_control_query.rs`. The filter's destructor has no body.
//! The control's slots stay inherent methods, because `init`, `do_message` and the mouse handlers belong to another module.
//! The message target arrives as `target`, posted by whoever implements `do_message`.
//! `SL::spMS2` is `dyn Any` and is downcast the same way as in `building_occupant.rs`. `SL::spRenderer` is the `Rc<dyn Render3DInterface>` stored inside it.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_win::controls::value_support::Timer;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage, TargetRef};

use av_iface::*;
use framework::cast::*;

use crate::view_input_control_query::{OccupantFilter, occ_ref};

/// Pylon occupant type.
pub const OCCUPANT_TYPE_PYLON: u32 = 0xa9b6d7de;
/// The interface lookup that gives the PylonOccupantInterface (the same IID as DispatchManagerInterface, `isc4_dispatch_manager.rs`).
pub const IID_PYLON_OCCUPANT: u32 = 0xc9b6d7d6;

/// cPylonFilter (sizeof 0x18).
#[derive(Default)]
pub struct PylonFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(PylonFilter, base, into_rc);

// The filter needs no teardown.

impl OccupantFilterInterface for PylonFilter {
    /// A pylon is included when its UI state is non-zero and it is not being dragged. A pylon with no owner is always included. A pylon with an owner is included only if the owner does not answer interface ID `0x0a1da42f`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if occ.get_type() != OCCUPANT_TYPE_PYLON {
            return false;
        }
        let Some(pylon) = occ.as_pylon_occupant() else {
            return false;
        };
        if pylon.get_ui_state().0 != 0 && !pylon.get_drag_state() {
            match pylon.get_pylon_owner() {
                None => true,
                Some(owner) => framework::concrete_slot::role_of::<dyn MySimInterface, _>(&owner).is_none(),
            }
        } else {
            false
        }
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// Interface ID of `MessageTarget2Interface`, the interface served by the `target` slot.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Cursor text string shown by `update_cursor_text`.
pub const CURSOR_TEXT_STRING: (u32, u32) = (0x6a231eaa, 0x4a54ed13);
/// ID do texto do cursor na vista 3D (SetCursorText/ClearCursorText).
pub const CURSOR_TEXT_ID: u32 = 0x49d02c4d;
/// `init` subscribes to these messages and `shutdown` unsubscribes from them, in this order.
pub const DISPATCH_NOTIFICATIONS: msg::Subscriptions = msg::subscriptions![
    msg::ViewInputControlChanged,
    msg::DispatchBegun,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::DispatchEnded,
];

/// `SL::spMS2` as MessageServer2Interface (the same downcast as `building_occupant.rs`).
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Formats like printf, handling only `%d`, `%i` and `%u` (as used by the cursor text). Other text passes through literally.
fn sprintf_ints(fmt: &str, args: &[i32]) -> String {
    let mut out = String::new();
    let mut it = fmt.chars().peekable();
    let mut n = 0;
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('%') | None => out.push('%'),
            Some('d' | 'i') => {
                out.push_str(&args.get(n).copied().unwrap_or(0).to_string());
                n += 1;
            }
            Some('u') => {
                out.push_str(&(args.get(n).copied().unwrap_or(0).cast_unsigned()).to_string());
                n += 1;
            }
            Some(o) => {
                out.push('%');
                out.push(o);
            }
        }
    }
    out
}

/// cSC4ViewInputControlDispatch (sizeof 0xc8).
pub struct ViewInputControlDispatch {
    /// The underlying input control that this dispatch control extends.
    pub base: ViewInputControl,
    /// A message target.
    pub target: RefCell<Option<TargetRef>>,
    /// A dispatch type value.
    pub dispatch_type: Cell<u32>,
    pub can_dispatch_here: Cell<u8>,
    /// Offset of the drag.
    pub drag_offset: Cell<[i32; 2]>,
    /// A timer (unit 4).
    pub timer: Timer,
    pub default_cursor_id: Cell<u32>,
    /// The pylon under the mouse.
    pub hover_pylon: RefCell<Option<Rc<dyn PylonOccupantInterface>>>,
    /// A string holding the cursor's text.
    pub cursor_text: RefCell<EngineString>,
    pub is_active: Cell<u8>,
    /// The pylon filter for the pick.
    pub filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Position of the dragged pylon, as a 3D vector.
    pub drag_position: Cell<[f32; 3]>,
    /// Dispatch state written to the pylon on release.
    pub drag_state: Cell<u32>,
}

impl ViewInputControlDispatch {
    /// Creates the control for the given dispatch type, with the base control initialised first. The drag offset and the state flag start at zero, the timer is set up with arguments (4, 0, 0), and the cursor text starts empty. The active pylon, filter, and saved position and state start zeroed.
    pub fn new(dispatch_type: u32) -> Self {
        Self {
            base: ViewInputControl::new(),
            target: RefCell::new(None),
            dispatch_type: Cell::new(dispatch_type),
            can_dispatch_here: Cell::new(0),
            drag_offset: Cell::new([0; 2]),
            timer: Timer::new(4),
            default_cursor_id: Cell::new(0),
            hover_pylon: RefCell::new(None),
            cursor_text: RefCell::new(EngineString::new()),
            is_active: Cell::new(0),
            filter: RefCell::new(None),
            drag_position: Cell::new([0.0; 3]),
            drag_state: Cell::new(0),
        }
    }

    /// Drop releases only the cursor text, the timer and the base. The active pylon and the filter are not released here.
    pub fn drop_d2(&self) {
        *self.cursor_text.borrow_mut() = EngineString::new();
    }

    fn view3d(&self) -> Option<Rc<dyn View3DWinInterface>> {
        self.base.view3d.borrow().clone()
    }

    /// Formats the cursor text with the available pylon count for this dispatch type (`GetAvailablePylonCount`, read from the city's dispatch manager and passed twice) and stores it. With a 3D view, it also sets that text as the cursor text, using the cursor text ID.
    pub fn update_cursor_text(&self) {
        let city = ctx().city();
        let dm = city.get_dispatch_manager().expect("GetDispatchManager (the original does not test)");
        let fmt =
            crate::app_statics::sl_string_load(CURSOR_TEXT_STRING.0, CURSOR_TEXT_STRING.1, true).unwrap_or_default();
        let n = dm.get_available_pylon_count(DispatchManagerDispatchType(self.dispatch_type.get()));
        *self.cursor_text.borrow_mut() = EngineString::from_str(&sprintf_ints(&fmt, &[n, n]));
        if let Some(v) = self.view3d() {
            let t = EngineString::from_str(self.cursor_text.borrow().as_str());
            v.set_cursor_text(CURSOR_TEXT_ID, 0, Some(&t), None, View3DWin_CursorTextIcon(0));
        }
    }

    /// Returns true straight away if not initialized. Otherwise clears the cursor text, unsubscribes the five messages, releases the active pylon, returns the city dispatch manager's active pylon to the saved position and state, clears it with `SetActivePylon(0)`, ends the dispatch tool for this type, releases the filter, and calls the base's shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if let Some(v) = self.view3d() {
            v.clear_cursor_text(CURSOR_TEXT_ID);
        }
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone();
            if let Some(t) = t {
                DISPATCH_NOTIFICATIONS.remove(&*ms2, &t);
            }
        }
        let old = self.hover_pylon.borrow_mut().take();
        drop(old);
        let city = ctx().city();
        let dm = city.get_dispatch_manager().expect("GetDispatchManager (the original does not test)");
        if let Some(p) = dm.get_active_pylon() {
            let occ = p.as_occupant().expect("AsOccupant (the original does not test)");
            occ.set_position(&self.drag_position.get());
            p.set_dispatch_state(DispatchManagerDispatchState(self.drag_state.get()));
            dm.set_active_pylon(None);
        }
        dm.end_dispatch_tool(DispatchManagerDispatchType(self.dispatch_type.get()));
        let old = self.filter.borrow_mut().take();
        drop(old);
        self.base.shutdown();
        true
    }

    /// Tab (9) stays with this control. Other keys return false when `IsKeyToBePassed` says they should be passed on. `IsKeyToBePassed` does not read the modifiers argument.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        if vkey != 9 && self.base.is_key_to_be_passed(vkey, modifiers) {
            return false;
        }
        true
    }

    /// Drops the active pylon. Returns false with no active pylon. If the pylon lies within the cells of the source occupant (corners converted to cell positions, with NaN counted as outside), it revokes the dispatch for that pylon and returns false. Otherwise, with a dispatch manager whose `CanDispatch` is true and type not 8, it dispatches and returns whether the dispatch succeeded. Always clears the active pylon with `SetActivePylon(0)`. The dispatch manager is read again and dereferenced without a null check.
    pub fn drop_active_pylon(&self) -> bool {
        let dm = ctx().dispatch_manager();
        let Some(pylon) = dm.get_active_pylon() else { return false };
        let mut pos = [0.0f32; 3];
        pylon.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut pos);
        let mut result = false;
        let mut inside = false;
        if let Some(src) = pylon.get_source_occupant() {
            let mut r = GridRect::<i32>::default();
            src.get_bounding_city_cells(&mut r);
            let city = ctx().city();
            let (mut x0, mut z0, mut x1, mut z1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            city.cell_corner_to_position(r.x1, r.y1, &mut x0, &mut z0);
            city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut x1, &mut z1);
            inside = pos[0] >= x0 && x1 >= pos[0] && pos[2] >= z0 && z1 >= pos[2];
        }
        let dm = ctx().dispatch_manager();
        if inside {
            dm.revoke_dispatch_by_pylon(Some(&pylon));
        } else {
            let t = self.dispatch_type.get();
            if dm.can_dispatch(DispatchManagerDispatchType(t), pos[0], pos[2]) && t != 8 {
                result = dm.dispatch(DispatchManagerDispatchType(t), pos[0], pos[2]) != 0;
            }
        }
        dm.set_active_pylon(None);
        result
    }

    /// Builds a standard message carrying the type, the pylon and the four data values, posts it without immediate delivery, then releases it. It does not check that the MS2 messaging service is present.
    pub fn send_dispatch_message(
        &self,
        msg_type: u32,
        pylon: Option<&Rc<dyn PylonOccupantInterface>>,
        d1: u32,
        d2: u32,
        d3: u32,
        d4: u32,
    ) -> u32 {
        let m = StandardMessage::new();
        m.set_type(msg_type);
        m.set_unknown(pylon.map(|p| {
            framework::concrete_slot::publish_role(p);
            p.clone() as Rc<dyn Object>
        }));
        m.set_data(1, u64::from(d1));
        m.set_data(2, u64::from(d2));
        m.set_data(3, u64::from(d3));
        m.set_data(4, u64::from(d4));
        let m: MessageRef = m;
        ms2().expect("SL::spMS2 (the original does not test)").message_post(&m, false);
        // Release: the returned value is the counter after the Release.
        (Rc::strong_count(&m) - 1).trunc::<u32>()
    }

    /// The pylon under screen point (`x`, `y`): the renderer picks a model through this
    /// control's view filter, and the model's owner is returned when it is a pylon occupant.
    /// `None` when nothing is hit or the hit is not a pylon.
    pub fn pick_pylon_occupant(&self, x: i32, y: i32) -> Option<Rc<dyn PylonOccupantInterface>> {
        let r = ctx().renderer();
        let f = self.filter.borrow().clone();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        if !r.pick(x, y, f.as_ref(), &mut model) {
            return None;
        }
        let model = model.expect("the renderer reported a hit without a model");
        let owner = model.get_owner()?;
        av_iface::handle_occupant(&owner)?.as_pylon_occupant()
    }

    /// If the new pylon is the same as the current hover, nothing happens. Otherwise the old hover pylon returns to UI state 1 and is released, and the new one gets a reference and UI state 3.
    pub fn set_hover_pylon(&self, p: Option<&Rc<dyn PylonOccupantInterface>>) {
        let cur = self.hover_pylon.borrow().as_ref().map(|c| Rc::as_ptr(c).cast::<u8>());
        if cur == p.map(|p| Rc::as_ptr(p).cast::<u8>()) {
            return;
        }
        let old = self.hover_pylon.borrow_mut().take();
        if let Some(old) = old {
            old.set_ui_state(PylonOccupantUIState(1));
            drop(old);
        }
        *self.hover_pylon.borrow_mut() = p.cloned();
        let Some(p) = p else { return };
        p.set_ui_state(PylonOccupantUIState(3));
    }

    /// Shuts the control down. The memory itself is owned by the `Rc` held by the owner, so it is not freed here.
    pub fn final_release(&self) -> u32 {
        self.shutdown();
        0
    }

    /// Always returns false.
    pub fn should_stack(&self) -> bool {
        false
    }
}

/// Control ID set by `init`.
pub const DISPATCH_ID: u32 = 0x68e1_900a;
/// `d_100a1eac0`: the cursor per dispatch type (only the types with the bit set in 99 = 0b1100011, i.e. 0,
/// 1, 5 and 6, read the table; the others stay with 1).
pub const DISPATCH_CURSOR_TABLE: [u32; 7] =
    [0xc2e4_353d, 0x02e4_3537, 0x02e4_3537, 0x02e4_3537, 0x02e4_3537, 0x02e4_3537, 0xc2e4_353d];
/// Cursor for "over a pylon" / dragging (`SetCursor` 330381520).
pub const DISPATCH_PYLON_CURSOR: u32 = 0x13b1_38d0;
/// `SendDispatchMessage` for the double click / with the "follow" button: 1240531217.
pub const DISPATCH_MSG_FOLLOW: u32 = <msg::DispatchMsgFollow as MessageId>::ID;
/// `SendDispatchMessage` when picking up a pylon: -906952422.
pub const DISPATCH_MSG_PICKUP: u32 = <msg::DispatchMsgPickup as MessageId>::ID;
/// Control-switch message (data 1 the old one, data 2 the new one).
pub const DISPATCH_MSG_CONTROL_CHANGED: u32 = <msg::ViewInputControlChanged as MessageId>::ID;
/// Automaton-removed message (data 1).
pub const DISPATCH_MSG_AUTOMATON_GONE: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// Control ID that does not cancel the drag (the ID reported by the new control): 1222812152.
pub const DISPATCH_KEEP_CONTROL_ID: u32 = 0x48e2_a1f8;

fn same_pylon(a: Option<&Rc<dyn PylonOccupantInterface>>, b: Option<&Rc<dyn PylonOccupantInterface>>) -> bool {
    a.map(|p| Rc::as_ptr(p).cast::<u8>()) == b.map(|p| Rc::as_ptr(p).cast::<u8>())
}

/// Returns the new input control from a change message. The message carries the raw address of the control, and the object is the one the message holds in its object slot. The sender writes both. Returns None when the message is not of that class or the held object is not the control at that address.
pub fn changed_input_control(msg: &MessageRef, addr: u64) -> Option<Rc<dyn ViewInputControlInterface>> {
    let c = crate::view3_d_win::changed_input_control_of(msg)?;
    (Rc::as_ptr(&c).cast::<()>() as u64 == addr).then_some(c)
}

/// Returns the ID of the new control carried by the message at this address. The message's class is not checked, so this panics if the object cannot be found.
fn control_id_at(msg: &MessageRef, addr: u64) -> u32 {
    changed_input_control(msg, addr)
        .expect("GetVoid2 of a message 0x09c8b8ea that is not a cRZMessage2ChangeInputControl")
        .get_id()
}

impl ViewInputControlDispatch {
    fn city(&self) -> Rc<dyn CityInterface> {
        ctx().city()
    }

    /// Initialises the control. Sets the control ID, records the table cursor (or 1) in two fields, begins the dispatch tool for this type through the dispatch manager, sets the timer units to 4, runs the base's init, subscribes to the five messages on MS2, marks the control as initialised, updates the cursor text, and stores a new pylon filter (retaining it).
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(DISPATCH_ID);
        self.base.cursor_id.set(1);
        let t = self.dispatch_type.get();
        let cursor = if t <= 6 && (99u64 >> t) & 1 != 0 {
            let c = DISPATCH_CURSOR_TABLE[t as usize];
            self.base.cursor_id.set(c);
            c
        } else {
            1
        };
        self.default_cursor_id.set(cursor);
        let dm = self.city().get_dispatch_manager().expect("GetDispatchManager (the original does not test)");
        dm.begin_dispatch_tool(DispatchManagerDispatchType(t));
        self.timer.set_units(4);
        self.base.init();
        if let Some(ms2) = ms2() {
            let tg = self.target.borrow().clone();
            if let Some(tg) = tg {
                DISPATCH_NOTIFICATIONS.add(&*ms2, &tg);
            }
        }
        self.is_active.set(1);
        self.update_cursor_text();
        let f: Rc<dyn OccupantFilterInterface> = PylonFilter::default().into_rc();
        *self.filter.borrow_mut() = Some(f);
        true
    }

    /// Sets the drag offset to the pylon's position (taken from its occupant) projected to viewport coordinates, minus (x, y), truncated to whole numbers.
    pub fn calculate_drag_pylon_offset(&self, p: &Rc<dyn PylonOccupantInterface>, x: i32, y: i32) {
        let vu = av_iface::services::ctx().view_utility_statics();
        let mut v = [0.0f32; 3];
        p.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut v);
        vu.project_point_to_viewport_coordinates_2d(&mut v);
        self.drag_offset.set([cvttss2si(v[0] - x.to_f32_lossy()), cvttss2si(v[1] - y.to_f32_lossy())]);
    }

    /// Passes `a` to `set_camera_follow` on the vehicle manager.
    fn camera_follow(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        self.city().get_vehicle_manager().expect("GetVehicleManager (the original does not test)").set_camera_follow(a);
    }

    /// Handles a left mouse press. Returns false without a view. A double click (timer running and at most 499) resets the timer, drops the active pylon and, if the active pylon has an automaton, the camera follows it and message `0x49f10111` is sent; returns true.
    /// Otherwise the timer restarts and the pick runs. A pylon different from the active one is dropped first. Without bit 0 of keys it becomes active, with its position and state saved, its drag offset computed, the camera released, and message `0xc9f1011a` sent. With that bit it follows its automaton (`0x49f10111`) and returns true.
    /// With no pylon, or the same one: if a pylon is active, the point is offset by the drag offset. The terrain is picked at (x, y) and its altitude is added to y. Without an active pylon, dispatch starts if `CanDispatch`, type is not 8 and `Dispatch` is non-zero. With an active one, its position is set to the picked point, it is dropped, and the function returns false. Always plays result sound 0. The dispatch manager is read without a null check at the start.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, keys: u32) -> bool {
        let (mut x, mut y) = (x, y);
        let mut result = false;
        if let Some(view) = self.view3d() {
            let dm = ctx().dispatch_manager();
            if self.timer.is_timer_running() && self.timer.get_elapsed_time() <= 499 {
                self.timer.reset();
                let active = dm.get_active_pylon();
                self.drop_active_pylon();
                let auto = dm.get_automaton_from_pylon(active.as_ref());
                result = true;
                if let Some(a) = auto {
                    self.camera_follow(Some(&a));
                    self.send_dispatch_message(DISPATCH_MSG_FOLLOW, active.as_ref(), 0, 0, 0, 0);
                }
            } else {
                self.timer.restart();
                let mut terrain = true;
                if let Some(p) = self.pick_pylon_occupant(x, y) {
                    let active = dm.get_active_pylon();
                    if same_pylon(Some(&p), active.as_ref()) {
                        drop(p);
                    } else {
                        drop(active);
                        self.drop_active_pylon();
                        if keys & 1 == 0 {
                            dm.set_active_pylon(Some(&p));
                            let mut pos = [0.0f32; 3];
                            p.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut pos);
                            self.drag_position.set(pos);
                            self.drag_state.set(p.get_dispatch_state().0);
                            self.calculate_drag_pylon_offset(&p, x, y);
                            self.camera_follow(None);
                            self.send_dispatch_message(DISPATCH_MSG_PICKUP, Some(&p), 0, 0, 0, 0);
                        } else if let Some(a) = dm.get_automaton_from_pylon(Some(&p)) {
                            self.camera_follow(Some(&a));
                            self.send_dispatch_message(DISPATCH_MSG_FOLLOW, Some(&p), 0, 0, 0, 0);
                        }
                        drop(p);
                        result = true;
                        terrain = false;
                    }
                }
                if terrain {
                    let active = dm.get_active_pylon();
                    if active.is_some() {
                        let o = self.drag_offset.get();
                        x = x.wrapping_add(o[0]);
                        y = y.wrapping_add(o[1]);
                    }
                    let mut pos = [0.0f32; 3];
                    if view.pick_terrain(x, y, &mut pos, false) {
                        let t = self.city().get_terrain().expect("GetTerrain (the original does not test)");
                        pos[1] = t.get_altitude(pos[0], pos[2]);
                        match active {
                            None => {
                                if let Some(dm2) = ctx().try_dispatch_manager() {
                                    let ty = self.dispatch_type.get();
                                    if dm2.can_dispatch(DispatchManagerDispatchType(ty), pos[0], pos[2])
                                        && ty != 8
                                        && ctx().try_dispatch_manager().is_some()
                                    {
                                        result = dm2.dispatch(DispatchManagerDispatchType(ty), pos[0], pos[2]) != 0;
                                    }
                                }
                            }
                            Some(a) => {
                                a.as_occupant().expect("AsOccupant (the original does not test)").set_position(&pos);
                                self.drop_active_pylon();
                            }
                        }
                    }
                }
            }
        }
        self.base.play_result_sound(0);
        result
    }

    /// Handles mouse movement. Without a view, the state flag is cleared.
    /// With no active pylon, the pick runs. With no pylon under the cursor, the default cursor is set and the hover pylon goes back to UI state 1 and is released. With a pylon, a non-zero UI state makes it the hover pylon and sets cursor `0x13b138d0`; otherwise the hover is cleared and the default cursor set.
    /// With an active pylon, the cursor is `0x13b138d0`. If the timer is running and under 500, it returns true without changing the state flag. Otherwise the drag offset is added to the point. The terrain is then picked at the point and its altitude added. Without bit 1 of keys, and with a dispatch manager whose `CanDispatch` holds, the flag becomes 1 and the active pylon moves to the picked pylon in state 3. Otherwise the active pylon goes to state 1 and the flag becomes 0.
    pub fn on_mouse_move(&self, x: i32, y: i32, keys: u32) -> bool {
        let (mut x, mut y) = (x, y);
        let mut ok = 0u8;
        if let Some(view) = self.view3d() {
            let dm = self.city().get_dispatch_manager().expect("GetDispatchManager (the original does not test)");
            let active = dm.get_active_pylon();
            if active.is_none() {
                if let Some(p) = self.pick_pylon_occupant(x, y) {
                    let id = if p.get_ui_state().0 == 0 {
                        self.release_hover();
                        self.default_cursor_id.get()
                    } else {
                        self.set_hover_pylon(Some(&p));
                        DISPATCH_PYLON_CURSOR
                    };
                    ViewInputControlInterface::set_cursor_by_id(&self.base, id);
                    drop(p);
                } else {
                    ViewInputControlInterface::set_cursor_by_id(&self.base, self.default_cursor_id.get());
                    self.release_hover();
                }
            } else {
                ViewInputControlInterface::set_cursor_by_id(&self.base, DISPATCH_PYLON_CURSOR);
                if self.timer.is_timer_running() {
                    if self.timer.get_elapsed_time() >= 500 {
                        self.timer.reset();
                    } else {
                        return true;
                    }
                }
                let o = self.drag_offset.get();
                x = x.wrapping_add(o[0]);
                y = y.wrapping_add(o[1]);
            }
            let mut pos = [0.0f32; 3];
            if view.pick_terrain(x, y, &mut pos, false) {
                let t = self.city().get_terrain().expect("GetTerrain (the original does not test)");
                pos[1] = t.get_altitude(pos[0], pos[2]);
                let can = keys & 2 == 0
                    && match ctx().try_dispatch_manager() {
                        Some(dm2) => {
                            dm2.can_dispatch(DispatchManagerDispatchType(self.dispatch_type.get()), pos[0], pos[2])
                        }
                        None => false,
                    };
                if can {
                    if let Some(a) = &active {
                        a.as_occupant().expect("AsOccupant (the original does not test)").set_position(&pos);
                        a.set_dispatch_state(DispatchManagerDispatchState(3));
                    }
                    ok = 1;
                } else if let Some(a) = &active {
                    a.set_dispatch_state(DispatchManagerDispatchState(1));
                }
            }
        }
        if ok != self.can_dispatch_here.get() {
            self.can_dispatch_here.set(ok);
        }
        true
    }

    /// Drops the pylon in `hover_pylon`: sets its UI state to 1, releases it, and clears
    /// `hover_pylon`.
    fn release_hover(&self) {
        let old = self.hover_pylon.borrow_mut().take();
        if let Some(old) = old {
            old.set_ui_state(PylonOccupantUIState(1));
            drop(old);
        }
    }

    /// Handles messages. A control-change message has the old and new control addresses as data,
    /// compared with this object's address. Moving away from this control to one that is not
    /// `0x48e2a1f8` clears the flag, clears the cursor text, releases the hover pylon, returns the
    /// active pylon to its saved position and state, clears it, and returns true. Moving onto this
    /// control sets the flag and updates the cursor text.
    /// An automaton-change message leaves the hover pylon's automaton and releases the hover pylon
    /// without changing its UI state. The hover is not tested for null. For the four available-pylon
    /// messages, with the flag set, the cursor text is updated. Otherwise returns false.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let this = std::ptr::from_ref::<Self>(self) as usize as u64;
        msg::match_msg!(msg {
            msg::ViewInputControlChanged(m) => {
                let old = m.new_control_ptr;
                let new = m.old_control_ptr;
                if old == this && new != this && (new == 0 || control_id_at(msg, new) != DISPATCH_KEEP_CONTROL_ID) {
                    self.is_active.set(0);
                    if let Some(v) = self.view3d() {
                        v.clear_cursor_text(CURSOR_TEXT_ID);
                    }
                    self.release_hover();
                    let dm = ctx().dispatch_manager();
                    if let Some(p) = dm.get_active_pylon() {
                        p.as_occupant()
                            .expect("AsOccupant (the original does not test)")
                            .set_position(&self.drag_position.get());
                        p.set_dispatch_state(DispatchManagerDispatchState(self.drag_state.get()));
                        dm.set_active_pylon(None);
                    }
                    return true;
                }
                if old == this || new != this {
                    return true;
                }
                self.is_active.set(1);
                self.update_cursor_text();
                true
            }
            msg::OccupantRemoved(m) => {
                let gone = m.occupant_ptr;
                let h = self.hover_pylon.borrow().clone().expect("+0x78 (the original does not test)");
                let a = h.as_occupant().map_or(0, |o| Rc::as_ptr(&o).cast::<u8>() as usize as u64);
                if a != gone {
                    return true;
                }
                drop(h);
                self.hover_pylon.borrow_mut().take();
                true
            }
            msg::DispatchEnded(_) | msg::DispatchBegun(_) | msg::DispatchState5(_) | msg::DispatchDeactivated(_) => {
                if self.is_active.get() == 0 {
                    return true;
                }
                self.update_cursor_text();
                true
            }
            _ => false,
        })
    }
}

impl av_iface::Object for ViewInputControlDispatch {
    // Answers the message-target interface and interface ID 1 with this control's message-target slot, adding a reference. Other IDs go to the base's query.
    // Adds a reference to the count.
    crate::com_macros::view_input_control_faces!(ViewInputControlDispatch {
        dyn framework::message2::MessageTarget2Interface => |o| o.target.borrow().clone(),
    });
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Releases a reference through the base, finishing with this class's final release.
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.final_release();
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlDispatch);

// P-tools: the tool built as a COM object with its message target in `target`.
impl ViewInputControlDispatch {
    /// `new` in an Rc, with `target` (the message target subobject) pointing back
    /// at it weakly: what the view's constructor gives.
    pub fn new_rc(dispatch_type: u32) -> Rc<Self> {
        let rc = Self::new(dispatch_type).into_rc();
        let t = crate::view_input_control_zone::weak_control_target(&rc, ViewInputControlDispatch::do_message);
        *rc.target.borrow_mut() = Some(t);
        rc
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

/// ViewInputControlInterface of `ViewInputControlDispatch`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlDispatch {
    fn init(&self) -> bool {
        ViewInputControlDispatch::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlDispatch::shutdown(self)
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
        ViewInputControlDispatch::should_stack(self)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlDispatch::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, key_code: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, key_code, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlDispatch::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlDispatch::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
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
