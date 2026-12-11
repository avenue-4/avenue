//! Models the view input control for the city situations. Its fields are the base view input control, a message target, the city's situation manager and dispatch manager (both reference-counted), and the mouse state.
//! Unlike the original game, the view input control operations are inherent methods, as in the other view input controls. The message target is a `TargetRef` that the owner sets through `target`, because there is no
//! subobject pointer.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use framework::message2::{MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// The control ID and cursor ID the constructor writes (0x43401c71abec6cfe).
pub const CITY_SITUATIONS_ID: u32 = 0xabec_6cfe;
pub const CITY_SITUATIONS_CURSOR_ID: u32 = 0x4340_1c71;
/// The message-target IID is checked before the base's interfaces. It resolves to the object itself, not to a separate message-target subobject.
pub const IID_CITY_SITUATIONS_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// The message Init registers and Shutdown removes (-1497917950).
pub const MSG_CITY_SITUATIONS: u32 = <msg::ViewChanged as MessageId>::ID;

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The three reset messages handled by [`do_message`]: -1497917950, 114144859, -1497917934.
pub const MSG_CITY_SITUATIONS_RESET: [u32; 3] = [
    <msg::ViewChanged as MessageId>::ID,
    <msg::ViewFilterChanged as MessageId>::ID,
    <msg::ViewRotated as MessageId>::ID,
];

/// The DispatchVehicleView calls of this control (all non-virtual in the original;
/// `::av_city::dispatch_vehicle_view::DispatchVehicleView` implements it with its own methods).
pub trait CitySituationsDispatchView {
    /// Looks up the indicator handle at the given coordinates.
    fn find_indicator_handle(&self, x: i32, y: i32) -> u32;
    /// Locks or unlocks the indicator with the given handle.
    fn lock_indicator(&self, handle: u32, lock: bool);
    /// Sets the active state of the indicator with the given handle.
    fn set_active_indicator(&self, handle: u32, state: i32);
    /// Returns the occupant of the active indicator, if there is one.
    fn get_active_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
}

impl CitySituationsDispatchView for ::av_city::dispatch_vehicle_view::DispatchVehicleView {
    fn find_indicator_handle(&self, x: i32, y: i32) -> u32 {
        ::av_city::dispatch_vehicle_view::DispatchVehicleView::find_indicator_handle(self, x, y)
    }
    fn lock_indicator(&self, handle: u32, lock: bool) {
        ::av_city::dispatch_vehicle_view::DispatchVehicleView::lock_indicator(self, handle, lock);
    }
    fn set_active_indicator(&self, handle: u32, state: i32) {
        ::av_city::dispatch_vehicle_view::DispatchVehicleView::set_active_indicator(self, handle, state);
    }
    fn get_active_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        ::av_city::dispatch_vehicle_view::DispatchVehicleView::get_active_occupant(self)
    }
}

/// How the control turns the dispatch manager's `GetDispatchVehicleView` into the concrete view.
pub type DispatchViewResolver = fn(&Rc<dyn DispatchManagerInterface>) -> Option<Rc<dyn CitySituationsDispatchView>>;

thread_local! {
    static DISPATCH_VIEW_RESOLVER: Cell<DispatchViewResolver> = Cell::new(default_dispatch_view);
}

/// Sets the resolver of [`DispatchViewResolver`] (tests, or the owner of the concrete view).
pub fn set_dispatch_view_resolver(f: DispatchViewResolver) {
    DISPATCH_VIEW_RESOLVER.with(|c| c.set(f));
}

/// Default resolver for the dispatch view. The manager is always the concrete `DispatchManager`, so the view is read from it directly, and that is the same object the trait exposes. The trait-object view lacks the four indicator methods, so the concrete view is needed.
/// The lookup is not virtual, so other manager implementations are outside its contract. A fake without a view yields `None`; a fake with a view panics.
fn default_dispatch_view(dm: &Rc<dyn DispatchManagerInterface>) -> Option<Rc<dyn CitySituationsDispatchView>> {
    if let Some(m) = ::av_city::dispatch_manager::DispatchManager::concrete(dm) {
        return m.vehicle_view.borrow().clone().map(|h| h.view.clone() as Rc<dyn CitySituationsDispatchView>);
    }
    dm.get_dispatch_vehicle_view()?;
    panic!(" is non-virtual: the dispatch manager must be a cSC4DispatchManager")
}

/// `GetDispatchVehicleView` of a dispatch manager, through the resolver.
fn dispatch_view(dm: &Rc<dyn DispatchManagerInterface>) -> Option<Rc<dyn CitySituationsDispatchView>> {
    DISPATCH_VIEW_RESOLVER.with(|c| c.get())(dm)
}

/// ViewInputControlCitySituations.
pub struct ViewInputControlCitySituations {
    pub base: ViewInputControl,
    /// This control as a message target, set by the owner. Init and Shutdown pass it to the message
    /// server.
    pub target: RefCell<Option<TargetRef>>,
    /// The city's situation manager, held with an added reference.
    pub situation_manager: RefCell<Option<Rc<dyn CitySituationManagerInterface>>>,
    /// The city's dispatch manager, held with an added reference.
    pub dispatch_manager: RefCell<Option<Rc<dyn DispatchManagerInterface>>>,
    pub hovered_indicator: Cell<u32>,
    pub pressed_indicator: Cell<u32>,
}

impl Default for ViewInputControlCitySituations {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlCitySituations {
    /// Builds the base, zeroes the manager and mouse-state fields, and sets the ID pair.
    pub fn new() -> Self {
        let s = ViewInputControlCitySituations {
            base: ViewInputControl::new(),
            target: RefCell::new(None),
            situation_manager: RefCell::new(None),
            dispatch_manager: RefCell::new(None),
            hovered_indicator: Cell::new(0),
            pressed_indicator: Cell::new(0),
        };
        s.base.id.set(CITY_SITUATIONS_ID);
        s.base.cursor_id.set(CITY_SITUATIONS_CURSOR_ID);
        s
    }

    /// Accepts the message-target IID, then defers to the base's interfaces.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        if iid == IID_CITY_SITUATIONS_MESSAGE_TARGET {
            self.base.add_ref();
            return true;
        }
        self.base.accepts_iid(iid)
    }

    /// Reference counting is delegated to the base.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Delegates to the base. The final release runs shutdown, and the object is freed when the last `Rc` is dropped.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| {
            self.shutdown();
        })
    }

    /// Returns true immediately if already initialized. Otherwise runs the base's init. If the city service is available, takes its situation and dispatch managers, adding a reference to each new one and releasing the old one when they differ. If the message service is available, registers the message target for notification 0xa6b79602. Returns true.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        if let Some(city) = ctx().try_city() {
            let sm = city.get_city_situation_manager();
            *self.situation_manager.borrow_mut() = sm;
            let dm = city.get_dispatch_manager();
            *self.dispatch_manager.borrow_mut() = dm;
        }
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (set by the owner)");
            ms2.subscribe::<msg::ViewChanged>(&t);
        }
        true
    }

    /// Returns true immediately if not initialized. Otherwise, if the message service is available, removes the message target's notification registration. Then clears and releases the situation and dispatch managers, and runs the base's shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x40 cIGZMessageTarget2 (set by the owner)");
            ms2.unsubscribe::<msg::ViewChanged>(&t);
        }
        let a = self.situation_manager.borrow_mut().take();
        drop(a);
        let b = self.dispatch_manager.borrow_mut().take();
        drop(b);
        self.base.shutdown();
        true
    }

    /// The current view level, read from the 3D view's `GetCurrentViewLevel`.
    /// Unlike the original game, there is no global 3D view object in `av_iface::sl`. The base's
    /// `view3d` field holds the same view, read at the base's Init.
    fn view_level(&self) -> Option<i32> {
        let v = self.base.view3d.borrow().clone()?;
        Some(v.get_current_view_level())
    }

    /// On any of the three reset messages, if a dispatch view is present and its handle is set, unlocks that indicator and deactivates handle 0 (state 1). The dispatch manager is assumed present and is not null-checked. Afterwards clears the hovered and pressed handles. Always returns true.
    pub fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::ViewChanged(_) | msg::ViewFilterChanged(_) | msg::ViewRotated(_) => {
                let dm = self.dispatch_manager.borrow().clone().expect("+0x50 null (the original crashes)");
                if let Some(v) = dispatch_view(&dm)
                    && self.hovered_indicator.get() != 0
                {
                    v.lock_indicator(self.hovered_indicator.get(), false);
                    v.set_active_indicator(0, 1);
                }
                self.hovered_indicator.set(0);
                self.pressed_indicator.set(0);
                true
            }
            _ => true,
        })
    }

    /// Only acts at view level 1. The indicator under the mouse becomes active (state 2) and is remembered as the pressed one.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.view_level() != Some(1) {
            return false;
        }
        self.pressed_indicator.set(0);
        let Some(dm) = self.dispatch_manager.borrow().clone() else { return false };
        let Some(v) = dispatch_view(&dm) else { return false };
        let h = v.find_indicator_handle(x, y);
        if h == 0 {
            return false;
        }
        v.set_active_indicator(h, 2);
        self.pressed_indicator.set(h);
        true
    }

    /// If nothing is hovered, locks the indicator under the mouse (including handle 0), remembers it as hovered, and shows it in state 3. If a different indicator is hovered, unlocks the previous one and clears the hover. Always returns false.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let Some(dm) = self.dispatch_manager.borrow().clone() else { return false };
        let Some(v) = dispatch_view(&dm) else { return false };
        let h = v.find_indicator_handle(x, y);
        let cur = self.hovered_indicator.get();
        if cur == 0 {
            v.lock_indicator(h, true);
            self.hovered_indicator.set(h);
            v.set_active_indicator(h, 3);
            return false;
        }
        if cur == h {
            return false;
        }
        v.lock_indicator(cur, false);
        self.hovered_indicator.set(0);
        false
    }

    /// At view level 1, with both managers present, the indicator under the mouse returns to state 1. If it is the pressed one and has an occupant, initiates a situation for that occupant with a null target on the situation manager, and returns true. Otherwise clears the pressed handle and returns false.
    pub fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.view_level() == Some(1) {
            let dm = self.dispatch_manager.borrow().clone();
            let sm = self.situation_manager.borrow().clone();
            if let (Some(dm), Some(sm)) = (dm, sm)
                && let Some(v) = dispatch_view(&dm)
            {
                let h = v.find_indicator_handle(x, y);
                if h != 0 {
                    v.set_active_indicator(h, 1);
                    if h == self.pressed_indicator.get()
                        && let Some(occ) = v.get_active_occupant()
                    {
                        sm.initiate_situation_for_occupant(Some(&occ), None);
                        return true;
                    }
                }
            }
        }
        self.pressed_indicator.set(0);
        false
    }

    /// Key presses are not handled; always returns false.
    pub fn on_key_down(&self, _vkey: u32, _modifiers: u32) -> bool {
        false
    }

    /// Key releases are not handled; always returns false.
    pub fn on_key_up(&self, _vkey: u32, _modifiers: u32) -> bool {
        false
    }
}

impl Drop for ViewInputControlCitySituations {
    /// Releases the dispatch manager, then the situation manager. The base has nothing further to release.
    fn drop(&mut self) {
        self.dispatch_manager.get_mut().take();
        self.situation_manager.get_mut().take();
    }
}

// P-tools: the tool built as a COM object with its `target` message target.
impl ViewInputControlCitySituations {
    /// `new` in an Rc, with `target` (a message target) pointing back at it weakly.
    /// This is what the view's own constructor gives.
    pub fn new_rc() -> Rc<Self> {
        let rc = Rc::new(Self::new());
        let t = crate::view_input_control_zone::weak_control_target(&rc, ViewInputControlCitySituations::do_message);
        *rc.target.borrow_mut() = Some(t);
        rc
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlCitySituations {
    // The message-target IID gives the message-target subobject. The base's interfaces (view input control and unknown) give the object itself. The typed query does not add a reference, since the `Rc` is the reference.
    crate::com_macros::view_input_control_faces!(ViewInputControlCitySituations {
        dyn MessageTarget2Interface => |o| o.target.borrow().clone(),
    });
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// ViewInputControlInterface of `ViewInputControlCitySituations`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlCitySituations {
    fn init(&self) -> bool {
        ViewInputControlCitySituations::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlCitySituations::shutdown(self)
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
    fn on_character(&self, ch: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlCitySituations::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlCitySituations::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlCitySituations::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlCitySituations::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlCitySituations::on_mouse_move(self, x, y, modifiers)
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

#[cfg(test)]
mod tests {
    use super::*;
    use framework::message2::{MessageRef, MessageServer2};

    /// A message target that ignores everything; only its registration is observed.
    struct NullTarget;

    impl MessageTarget2Interface for NullTarget {
        fn do_message(&self, _msg: &MessageRef) -> bool {
            true
        }
    }

    /// Returns the targets the server currently has registered for `ViewChanged`.
    fn view_changed_targets(server: &Rc<dyn MessageServer2Interface>) -> Vec<TargetRef> {
        let (map, _, _) = server.census_notifications().expect("a real message server");
        map.into_iter().find(|(ty, _)| *ty == MSG_CITY_SITUATIONS).map(|(_, t)| t).unwrap_or_default()
    }

    /// `init` registers the control's target for `ViewChanged` and `shutdown` removes it again.
    #[test]
    fn init_subscribes_view_changed_and_shutdown_unsubscribes() {
        let server: Rc<dyn MessageServer2Interface> = MessageServer2::new();
        ctx().set_ms2(Some(server.clone()));
        // The base control's init takes the window manager.
        let wm = av_win::mgr::WindowManager::new();
        wm.init();
        av_win::services::set_wm(Some(wm));

        let control = ViewInputControlCitySituations::new();
        // No cursor lookup: this test only observes the message registration.
        control.base.cursor_id.set(0);
        let target: TargetRef = Rc::new(NullTarget);
        *control.target.borrow_mut() = Some(target.clone());

        assert!(view_changed_targets(&server).is_empty());
        assert!(control.init());
        let registered = view_changed_targets(&server);
        assert_eq!(registered.len(), 1, "init must subscribe to ViewChanged");
        assert!(Rc::ptr_eq(&registered[0], &target));

        assert!(control.shutdown());
        assert!(view_changed_targets(&server).is_empty(), "shutdown must unsubscribe from ViewChanged");

        av_win::services::set_wm(None);
        ctx().set_ms2(None);
    }
}
