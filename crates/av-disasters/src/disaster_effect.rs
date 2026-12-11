use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_api::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::disaster_layer::DisasterManager;
use framework::cast::*;

/// Message the effect posts when it ends (`SetFinishNotifyMessage`) and `DoMessage`'s Shutdown cue.
pub const MSG_DISASTER_EFFECT_FINISHED: u32 = <msg::DisasterEffectFinished as MessageId>::ID;
/// Message with the effect's new cell (data2/data3).
pub const MSG_DISASTER_EFFECT_LOCATION: u32 = <msg::DisasterEffectLocation as MessageId>::ID;
/// The `AddNotification` calls made by Init and the `RemoveNotification` calls made by Shutdown, in that order.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::DisasterEffectFinished, msg::DisasterEffectLocation];
/// The `GetDisasterManager` id of the effect manager, as looked up in Init.
pub const DISASTER_MANAGER_EFFECT_ID: u32 = 0x6a7b_4397;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// DisasterInstanceEffect (sizeof 0x48).
pub struct DisasterInstanceEffect {
    /// Self handle: `as_isc4_disaster_instance`, `as_target` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// Reference count for this object. When the last reference is released, the destructor runs,
    /// which calls Shutdown if the effect has started.
    pub ref_count: framework::refcount::RefCount,
    /// Cell position.
    pub x: Cell<i32>,
    pub z: Cell<i32>,
    pub started: Cell<bool>,
    pub id: u32,
    /// The disaster layer this effect belongs to (a counted reference).
    pub layer: RefCell<Option<Rc<dyn DisasterLayerInterface>>>,
    /// The effect manager (a counted reference).
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// The visual effect (a counted reference, taken in the constructor).
    pub effect: Option<Rc<dyn VisualEffectInterface>>,
}

impl DisasterInstanceEffect {
    /// Zeroes the leading fields, stores the id, and takes a reference to the effect unconditionally. The effect is required, not optional.
    pub fn new(effect: Rc<dyn VisualEffectInterface>, id: u32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            x: Cell::new(0),
            z: Cell::new(0),
            started: Cell::new(false),
            id,
            layer: RefCell::new(None),
            manager: RefCell::new(None),
            effect: Some(effect),
        })
    }

    fn this_ptr(&self) -> u64 {
        std::ptr::from_ref::<Self>(self).cast::<u8>() as u64
    }

    /// Returns the `DisasterInstance` interface view of this object.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Runs once. With an effect: sets the finish-notify message to 0x2a7b582d with this as its context (the pointer truncated to 32 bits; `do_message` matches the low 32 bits), sets void param 13 to this, and starts the effect with `Start(0)`.
    /// Then takes a reference on the city's disaster layer and on the manager 0x6a7b4397, adds this instance to the manager's list, sends notifications for 0x2a7b582d and 0x2a7b582e, and calls the layer's `DisasterHasBegun` with this instance.
    pub fn init(&self) -> bool {
        if self.started.get() {
            return true;
        }
        self.started.set(true);
        if let Some(e) = &self.effect {
            e.set_finish_notify_message(MSG_DISASTER_EFFECT_FINISHED, self.this_ptr().trunc::<u32>());
            let p = [std::ptr::from_ref::<Self>(self) as *mut c_void];
            e.set_void_params(VisualEffectParamType(13), &p);
            e.start(VisualEffectTransitionType(0));
        }
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("cSC4DisasterInstanceEffect::Init: no disaster layer");
        *self.layer.borrow_mut() = Some(layer.clone());
        if let Some(m) = layer.get_disaster_manager(DISASTER_MANAGER_EFFECT_ID) {
            *self.manager.borrow_mut() = Some(m);
        }
        let me = self.as_disaster_instance();
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstanceEffect::Init: null manager");
        mgr.add_instance_to_list(me.as_ref());
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.as_target()) {
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        layer.disaster_has_begun(me.as_ref());
        true
    }

    /// Does nothing and returns true if not started. Otherwise clears the started state and stops the effect if it is running, then removes both notifications.
    /// With the layer: calls `DisasterHasEnded`, unregisters this instance's disaster locations, and releases the layer. Then removes this instance from the manager's list (with no null check) and releases the manager.
    pub fn shutdown(&self) -> bool {
        if !self.started.get() {
            return true;
        }
        self.started.set(false);
        if let Some(e) = &self.effect
            && e.is_started()
        {
            e.stop(VisualEffectTransitionType(1));
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.as_target()) {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        let me = self.as_disaster_instance();
        let layer = self.layer.borrow().clone();
        if let Some(layer) = layer {
            layer.disaster_has_ended();
            layer.unregister_disaster_locations(me.as_ref());
            *self.layer.borrow_mut() = None;
        }
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstanceEffect::Shutdown: null manager");
        mgr.remove_instance_from_list(me.as_ref());
        *self.manager.borrow_mut() = None;
        true
    }

    /// Shuts down if started, then releases the effect.
    pub fn drop_d2(&self) {
        if self.started.get() {
            self.shutdown();
        }
    }

    /// Converts the position's x and z to cell coordinates via the city and stores them in this instance. Then registers the disaster location with the layer at those cells.
    pub fn set_location(&self, p: &[f32; 3]) {
        let city = ctx().city();
        let (mut x, mut z) = (self.x.get(), self.z.get());
        city.position_to_cell(p[0], p[2], &mut x, &mut z);
        self.x.set(x);
        self.z.set(z);
        let layer = self.layer.borrow().clone().expect("SetLocation: null layer");
        layer.register_disaster_location(self.as_disaster_instance().as_ref(), x, z, None, 0, false);
    }

    /// Sets float parameter 11 on the effect to 0. The effect is not checked for null.
    pub fn cancel_attract(&self) {
        let e = self.effect.as_ref().expect("CancelAttract: null effect");
        e.set_float_params(VisualEffectParamType(11), &[0.0]);
    }
}

impl Object for DisasterInstanceEffect {
    // interface answers 0x22223ba4 with this instance's `DisasterInstance` view and defers other IIDs to the base object. `Release` is the base's. When the count drops below 2, the destructor runs `shutdown` if started.
    // Reference-counted.
    framework::interfaces! { DisasterInstanceEffect [ref_count => DisasterInstanceEffect::drop_d2] {
        dyn DisasterInstance,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstanceEffect {
    fn shutdown(&self) -> bool {
        DisasterInstanceEffect::shutdown(self)
    }
    /// Returns the stored manager's `DisasterManagerInterface` view, or `None` if no manager is stored.
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone()
    }
    /// Returns the id stored at construction.
    fn get_id(&self) -> i32 {
        self.id.cast_signed()
    }
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) -> bool {
        *out_x = self.x.get();
        *out_z = self.z.get();
        true
    }
    /// Always reports phase 1.
    fn get_phase(&self) -> i32 {
        1
    }
}

impl DisasterInstanceEffectInterface for DisasterInstanceEffect {
    fn shutdown(&self) -> bool {
        DisasterInstanceEffect::shutdown(self)
    }
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        DisasterInstance::get_manager(self)
    }
    fn get_id(&self) -> i32 {
        self.id.cast_signed()
    }
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) -> bool {
        DisasterInstance::get_location(self, out_x, out_z)
    }
    fn get_phase(&self) -> i32 {
        1
    }
    /// Shuts the instance down, via the overridable `shutdown`.
    fn stop(&self) -> bool {
        DisasterInstanceEffect::shutdown(self)
    }
}

impl MessageTarget2Interface for DisasterInstanceEffect {
    /// For message 0x2a7b582e whose `GetVoid1` is this, copies `GetData2` and `GetData3` into the instance's location fields. For message 0x2a7b582d whose `GetData1` is this, shuts down (virtually). Always returns true.
    /// Both matches compare only the low 32 bits of the pointer. A full 64-bit comparison never matches here: the effect's `this` is handed out truncated to 32 bits, and heap objects sit above 4 GB, so the meteor, robot, UFO and tornado disasters would never end and the clock would stay paused. Comparing the low 32 bits restores the intended 32-bit behaviour. This applies in deterministic mode too, since the end-to-end games wait for these disasters to end.
    /// The location message has the same truncation: the scrubber posts only the low 32 bits of the pointer, so "Go to disaster" would stay on the start cell. It therefore compares the low 32 bits as well.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::DisasterEffectLocation(m) if m.instance.trunc::<u32>() == self.this_ptr().trunc::<u32>() => {
                self.x.set(m.x);
                self.z.set(m.z);
            }
            msg::DisasterEffectFinished(m) if m.instance.trunc::<u32>() == self.this_ptr().trunc::<u32>() => {
                DisasterInstanceEffect::shutdown(self);
            }
            _ => {}
        });
        true
    }
}

/// The class id reported by `GetCLSID` for the effect manager.
pub const DISASTER_MANAGER_EFFECT_CLSID: u32 = 0x6a7b_3e9b;

/// `DisasterManagerEffect` (size 0x80): the disaster manager is the first part of it, and the
/// disaster manager effect interface is the subobject after that. The base's methods are
/// forwarded.
pub struct DisasterManagerEffect {
    /// Self handle: `as_isc4_disaster_manager` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The disaster manager that this effect wraps.
    pub base: DisasterManager,
    /// The instances made by `start_disaster_effect`, which is their only constructor call, typed as the concrete object. The creator keeps the concrete type rather than casting from an interface pointer.
    made: RefCell<Vec<Weak<DisasterInstanceEffect>>>,
}

impl DisasterManagerEffect {
    /// The constructor is inlined into the factory. The base manager's construction and the vtable setup happen here.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new(), made: RefCell::new(Vec::new()) })
    }

    /// Restores the class's own vtables, then runs the base manager's destructor.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Returns the `DisasterManagerInterface` view of this object.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Always returns false.
    pub fn attempt_disaster_start(&self) -> bool {
        false
    }

    /// Always returns false. The position is ignored.
    pub fn attempt_disaster_start_at(&self, _x: i32, _z: i32) -> bool {
        false
    }

    /// Returns 0x6a7b3e9b.
    pub fn get_gzclsid(&self) -> u32 {
        DISASTER_MANAGER_EFFECT_CLSID
    }

    /// Returns 0x6a7b4397.
    pub fn get_id(&self) -> i32 {
        DISASTER_MANAGER_EFFECT_ID.cast_signed()
    }

    /// Delegates to the base manager's `init`.
    pub fn init(&self) -> bool {
        self.base.init()
    }

    /// Delegates to the base manager's `shutdown`.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }

    /// Always returns true.
    pub fn on_standard_message(&self, _msg: &MessageRef) -> bool {
        true
    }

    /// Creates a new instance (72 bytes) for the effect and id, runs its `init`, then sets its location to the position and returns its `DisasterInstance` view.
    /// The constructor takes a reference to the effect, so a null effect panics here.
    pub fn start_disaster_effect(
        &self,
        effect: Option<&Rc<dyn VisualEffectInterface>>,
        position: &Vector3,
        id: u32,
    ) -> Rc<DisasterInstanceEffect> {
        let effect = effect.expect("cSC4DisasterManagerEffect::StartDisasterEffect: null effect");
        let inst = DisasterInstanceEffect::new(effect.clone(), id);
        {
            let mut made = self.made.borrow_mut();
            made.retain(|w| w.strong_count() > 0);
            made.push(Rc::downgrade(&inst));
        }
        inst.init();
        inst.set_location(&[position.x, position.y, position.z]);
        inst
    }

    /// The first instance in the instance list (the first node value, a disaster instance pointer
    /// stored inside the object), as its `DisasterInstanceEffect`. The pointer is adjusted back
    /// to the start of that object, a null pointer stays null, and the object's own methods are
    /// called.
    fn first_instance(&self) -> Rc<DisasterInstanceEffect> {
        let first =
            self.base.instances.borrow().first().cloned().expect("cSC4DisasterManagerEffect: empty instance list");
        self.made
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|e| std::ptr::addr_eq(Rc::as_ptr(e), Rc::as_ptr(&first)))
            .expect("cSC4DisasterManagerEffect: the first instance is not one StartDisasterEffect made")
    }

    /// If there are no active instances, does nothing. Otherwise calls `set_location` with `p` on the first instance.
    pub fn attract_disaster_effect(&self, p: &[f32; 3]) {
        if self.base.get_active_instance_count() == 0 {
            return;
        }
        self.first_instance().set_location(p);
    }

    /// If there are no active instances, does nothing. Otherwise calls `cancel_attract` on the first instance.
    pub fn cancel_attract(&self) {
        if self.base.get_active_instance_count() == 0 {
            return;
        }
        self.first_instance().cancel_attract();
    }
}

impl Object for DisasterManagerEffect {
    // interface answers 0xca7b3f3c with this object's view of the manager interface and defers other IIDs to the base manager. `AddRef` and `Release` are the base's defaults with no side effects, so this is the standard `Object` behaviour.
    framework::interfaces! { DisasterManagerEffect {
        dyn DisasterManagerEffectInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerEffect {
    fn as_effect_manager(&self) -> Option<Rc<dyn DisasterManagerEffectInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DisasterManagerEffectInterface>)
    }
    fn init(&self) -> bool {
        DisasterManagerEffect::init(self)
    }
    fn shutdown(&self) -> bool {
        DisasterManagerEffect::shutdown(self)
    }
    fn get_id(&self) -> i32 {
        DisasterManagerEffect::get_id(self)
    }
    fn attempt_disaster_start(&self) -> bool {
        DisasterManagerEffect::attempt_disaster_start(self)
    }
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        DisasterManagerEffect::attempt_disaster_start_at(self, x, z)
    }
    framework::delegate! { to self.base;
        /// Inherited from the base disaster manager.
        fn add_instance_to_list(&self, a: Option<&Rc<dyn DisasterInstance>>);
        /// Inherited from the base disaster manager.
        fn remove_instance_from_list(&self, a: Option<&Rc<dyn DisasterInstance>>) -> bool;
        /// Inherited from the base disaster manager.
        fn get_active_instance_count(&self) -> i32;
        /// Inherited from the base disaster manager.
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl DisasterManagerEffectInterface for DisasterManagerEffect {
    /// Forwards to `start_disaster_effect`.
    fn start_disaster_effect(
        &self,
        visual_effect: Option<&Rc<dyn VisualEffectInterface>>,
        position: &Vector3,
        strength: u32,
    ) -> Option<Rc<dyn DisasterInstanceEffectInterface>> {
        Some(DisasterManagerEffect::start_disaster_effect(self, visual_effect, position, strength))
    }
    /// Forwards to `attract_disaster_effect`.
    fn attract_disaster_effect(&self, p: &[f32; 3]) {
        DisasterManagerEffect::attract_disaster_effect(self, p);
    }
    /// Forwards to `cancel_attract`.
    fn cancel_attract(&self) {
        DisasterManagerEffect::cancel_attract(self);
    }
}

impl MessageTarget2Interface for DisasterManagerEffect {
    /// Dispatches incoming messages to `OnStandardMessage`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod tests_location {
    use super::*;
    use framework::message2::{Message2 as _, StandardMessage};

    /// A visual effect that nothing in the test calls into.
    struct StubEffect;
    impl Object for StubEffect {}
    impl FakeVisualEffectInterface for StubEffect {}

    /// When the scrubber's location message arrives, the position fields are updated only if its data 1 equals this instance's pointer truncated to 32 bits, the value the scrubber posts since it keeps only the low 32 bits. Messages for other instances are ignored. Why: "Go to disaster" follows the moving effect.
    #[test]
    fn location_follows_the_32_bit_pointer() {
        let fx: Rc<dyn VisualEffectInterface> = Rc::new(StubEffect);
        let e = DisasterInstanceEffect::new(fx, 1);
        let send = |data1: u64, x: i32, z: i32| {
            let m = StandardMessage::with_type(0x2a7b_582e);
            m.set_data(1, data1);
            m.set_data(2, u64::from(x.cast_unsigned()));
            m.set_data(3, u64::from(z.cast_unsigned()));
            let m: MessageRef = m;
            assert!(MessageTarget2Interface::do_message(&*e, &m));
        };
        let me32 = u64::from(e.this_ptr().trunc::<u32>());
        send(me32, 12, 34);
        assert_eq!((e.x.get(), e.z.get()), (12, 34));
        send(me32, 13, 35);
        assert_eq!((e.x.get(), e.z.get()), (13, 35), "tracks the moving disaster");
        send(me32 ^ 0x10, 99, 99);
        assert_eq!((e.x.get(), e.z.get()), (13, 35), "another instance's message");
    }
}
