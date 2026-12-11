//! The effect view input control that, on a terrain pick, starts a disaster effect through the disaster manager effect interface.
//! It embeds the base [`ViewInputControlEffect`] and overrides `init`, `shutdown`, `on_mouse_up_l` and `set_terrain_controlled_effect_state`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::view_input_control_effect::ViewInputControlEffect;
use av_api::prelude::ctx;
use av_iface::*;

/// Property that sets the pick flag, the last argument passed to `PickTerrain`.
pub const PROP_PICK_FLAG: u32 = 0x4a08_c702;
/// Control ID. It is written together with the cursor ID as one 64-bit constant, 0x4a08c57e6a40222a, whose low 32 bits are this ID.
pub const CONTROL_ID: u32 = 0x6a40_222a;
/// The cursor ID half of the same constant.
pub const CONTROL_CURSOR_ID: u32 = 0x4a08_c57e;
/// ID the disaster manager is requested with from the disaster layer during init: 1786463127 (0x6a7b4397).
pub const DISASTER_MANAGER_ID: u32 = 0x6a7b_4397;

use framework::x86::cvttss2si;

/// cSC4ViewInputControlEffectDisaster (sizeof 0xf8).
pub struct ViewInputControlEffectDisaster {
    /// The base view input control effect.
    pub base: ViewInputControlEffect,
    /// Whether a disaster manager was set (Init clears, `SetDisasterManager` sets).
    pub manager_set: Cell<bool>,
    /// The disaster manager ID.
    pub manager_id: Cell<i32>,
    /// The disaster manager, held as a shared reference.
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// The running disaster instance effect, held as a shared reference.
    pub instance: RefCell<Option<Rc<dyn DisasterInstanceEffectInterface>>>,
}

impl ViewInputControlEffectDisaster {
    /// Constructor. Calls the base constructor and clears the disaster manager and effect fields. Sets the control ID and cursor ID from the 64-bit constant. If an exemplar is given, reads the boolean pick property from its property holder (no null test on the holder) into the pick flag when found.
    pub fn new(exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> Self {
        let s = Self {
            base: ViewInputControlEffect::new(),
            manager_set: Cell::new(false),
            manager_id: Cell::new(0),
            manager: RefCell::new(None),
            instance: RefCell::new(None),
        };
        s.base.base.id.set(CONTROL_ID);
        s.base.base.cursor_id.set(CONTROL_CURSOR_ID);
        let Some(ex) = exemplar else { return s };
        let holder = ex.as_isc_property_holder().expect("cSC4ViewInputControlEffectDisaster: null property holder");
        let mut v = false;
        if let Some(p) = holder.get_property(PROP_PICK_FLAG) {
            // Reads a boolean property from the holder, taking the branch only when the lookup succeeds.
            if p.get_property_value().get_val_bool(&mut v) & 0xff != 0 {
                s.base.pick_flag.set(v);
            }
        }
        s
    }

    /// `new cSC4ViewInputControlEffectDisaster(exemplar)` as a COM object: [`Self::new`] in an `Rc`.
    pub fn new_rc(exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> Rc<Self> {
        Rc::new(Self::new(exemplar))
    }

    /// Drop. Releases the effect reference, then the disaster manager reference, then runs the base destructor.
    pub fn drop_d2(&self) {
        let i = self.instance.borrow_mut().take();
        drop(i);
        let m = self.manager.borrow_mut().take();
        drop(m);
        self.base.drop_d2();
    }

    /// Init. Returns false if already initialized. Otherwise runs the base init, fetches the manager with the fixed ID from the city's disaster layer (taking a reference and releasing any previous one), clears the effect and stores the ID, then returns true.
    /// There is no null check on the city or the layer, so a missing one panics.
    pub fn init(&self) -> bool {
        if self.base.base.initialized.get() {
            return false;
        }
        self.base.init();
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("cSC4ViewInputControlEffectDisaster::Init: no disaster layer");
        let m = layer.get_disaster_manager(DISASTER_MANAGER_ID);
        let old = std::mem::replace(&mut *self.manager.borrow_mut(), m);
        drop(old);
        self.manager_set.set(false);
        self.manager_id.set(DISASTER_MANAGER_ID.cast_signed());
        true
    }

    /// Shutdown. Returns false if not initialized. Otherwise clears and releases the disaster manager, the in-flight effect and the base control effect, in that order, then runs the base shutdown and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.base.initialized.get() {
            return false;
        }
        let m = self.manager.borrow_mut().take();
        drop(m);
        let i = self.instance.borrow_mut().take();
        drop(i);
        let c = self.base.control.borrow_mut().take();
        drop(c);
        self.base.shutdown();
        true
    }

    /// Mouse-up handler. Runs the base handler with this object as receiver so the overridden terrain-effect setter is used; if the base returns false, this returns false.
    /// With a disaster manager set, calls `AttemptDisasterStart` with the picked x and z truncated to integers, then returns true.
    pub fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        if !self.base.on_mouse_up_l(self, x, y, modifiers) {
            return false;
        }
        let m = self.manager.borrow().clone();
        let Some(m) = m else { return true };
        if !self.manager_set.get() {
            return true;
        }
        let p = self.base.pick.get();
        m.attempt_disaster_start_at(cvttss2si(p[0]), cvttss2si(p[2]));
        true
    }

    /// Sets the terrain-controlled effect state.
    /// Off: stops the current effect if one is set.
    /// On: places the control effect at the picked transform. If no disaster manager flag is set, queries the stored manager for the effect interface (no null test), starts the effect at the picked point with the control and ID, replaces the current effect reference, and releases the queried interface.
    /// The return value is not meaningful.
    pub fn set_terrain_controlled_effect_state(&self, on: bool) {
        if !on {
            let i = self.instance.borrow().clone();
            if let Some(i) = i {
                i.stop();
            }
            return;
        }
        let control = self.base.control.borrow().clone();
        let control = control.expect("SetTerrainControlledEffectState: null control effect");
        control.set_source_transform(&self.base.transform.borrow());
        if self.manager_set.get() {
            return;
        }
        let m = self.manager.borrow().clone().expect("SetTerrainControlledEffectState: null disaster manager");
        let Some(fx) = m.as_effect_manager() else {
            return;
        };
        let p = self.base.pick.get();
        let started = fx.start_disaster_effect(
            Some(&control),
            &Vector3 { x: p[0], y: p[1], z: p[2] },
            self.manager_id.get().cast_unsigned(),
        );
        let old = std::mem::replace(&mut *self.instance.borrow_mut(), started);
        drop(old);
    }

    /// Sets the disaster manager by ID. An ID of 0 does nothing.
    /// Otherwise looks up the manager from the city's disaster layer (the lookup is skipped if the layer is null). If found, replaces the stored manager, taking a reference and releasing the old one, and marks it set.
    /// The stored ID is updated in every case.
    pub fn set_disaster_manager(&self, id: u32) {
        if id == 0 {
            return;
        }
        let city = ctx().city();
        if let Some(layer) = city.get_disaster_layer()
            && let Some(m) = layer.get_disaster_manager(id)
        {
            let old = self.manager.borrow_mut().replace(m);
            drop(old);
            self.manager_set.set(true);
        }
        self.manager_id.set(id.cast_signed());
    }
}

impl crate::view_input_control_effect::ViewInputControlEffectVirt for ViewInputControlEffectDisaster {
    fn set_terrain_controlled_effect_state(&self, on: bool) {
        ViewInputControlEffectDisaster::set_terrain_controlled_effect_state(self, on);
    }
}

impl Object for ViewInputControlEffectDisaster {
    // interface answers the unknown interface and the view-input-control interface, both returning this object.
    framework::interfaces! { ViewInputControlEffectDisaster {
        dyn Object,
        dyn ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The count stays as written: the last release runs final release, which calls this class's Shutdown.
            // Adds a reference.
            framework::refcount::Op::AddRef => self.base.base.add_ref(),
            // Release. Its final release calls this class's Shutdown.
            framework::refcount::Op::Release => self.base.base.release_with(|| {
                self.base.base.final_release_with(|| ViewInputControlEffectDisaster::shutdown(self));
            }),
            framework::refcount::Op::Get => self.base.base.ref_count.get(),
        }
    }
}

/// Implements this class's init, shutdown and `on_mouse_up_l`, along with the base's overrides and the remaining base methods.
impl ViewInputControlInterface for ViewInputControlEffectDisaster {
    fn init(&self) -> bool {
        ViewInputControlEffectDisaster::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlEffectDisaster::shutdown(self)
    }
    // the ViewInputControlEffect overrides
    framework::delegate! { to self.base;
        /// Inherits the base effect's should-stack behaviour.
        fn should_stack(&self) -> bool;
        /// Inherits the base effect's key-down handling.
        fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool;
        /// Inherits the base effect's left mouse-down handling.
        fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool;
        /// Inherits the base effect's mouse-move handling.
        fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool;
        /// Inherits the base effect's mouse-exit handling.
        fn on_mouse_exit(&self) -> bool;
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlEffectDisaster::on_mouse_up_l(self, x, y, modifiers)
    }
    // the slots ViewInputControl implements (the vtable keeps the base's entries)
    framework::delegate! { via <dyn ViewInputControlInterface>(&self.base.base);
        fn get_id(&self) -> u32;
        fn set_id(&self, id: u32);
        fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>>;
        fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>);
        fn set_cursor_by_id(&self, id: u32);
        fn set_window(&self, window: Option<&Rc<dyn WinInterface>>);
        fn is_self_scrolling_view(&self) -> bool;
        fn on_character(&self, c: i8) -> bool;
        fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool;
        fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool;
        fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool;
        fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, delta: i32) -> bool;
        fn activate(&self);
        fn deactivate(&self);
        fn am_capturing(&self) -> bool;
    }
}

#[cfg(test)]
mod com_tests {
    //! The COM-visible surface of this class: the base's interface lookup, the control ID set by the constructor, and the methods overridden here.
    use super::*;
    use framework::object::RoleLookup as _;

    #[test]
    fn query_interface_and_vtable() {
        let c = ViewInputControlEffectDisaster::new_rc(None);
        let v =
            framework::object::RoleLookup::role::<dyn ViewInputControlInterface>(&c).expect("cISC4ViewInputControl");
        assert!(framework::object::RoleLookup::role::<dyn Object>(&c).is_some());
        assert!(framework::object::role_by_id::<dyn ViewInputControlInterface, _>(&c, 0x1234_5678).is_none());
        assert!(c.role::<dyn ViewInputControlInterface>().is_some());
        assert!(c.clone().by_id(0x1234_5678).is_none());
        assert_eq!(v.get_id(), CONTROL_ID);
        // Shutdown before init returns false.
        assert!(!v.shutdown());
        // Mouse-up without a capture returns false, via the base.
        assert!(!v.on_mouse_up_l(0, 0, 0));
        // Adds a reference to the base count, then releases it again.
        // The count should drop back by one.
        let n = framework::refcount::add_ref(&*c);
        assert_eq!(framework::refcount::release(&*c), n - 1);
    }
}
