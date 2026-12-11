//! The toxic occupant is implemented elsewhere. The instance reads and writes its amount and cell fields directly, so it reaches the occupant through [`ToxicOccupantView`], which that type implements. [`new_toxic_occupant`] constructs one.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::msg::{self, MessageServer2Ext as _, match_msg};
use av_api::prelude::ctx;
use av_iface::sl;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::disaster_layer::{DisasterManager, LayerTimer};

/// The instance and the manager both report this ID from `get_id`. The ID that initialization requests from the layer is the same value.
pub const DISASTER_TOXIC_ID: u32 = 0xebfb_0404;
/// The class ID reported by the toxic disaster manager.
pub const DISASTER_MANAGER_TOXIC_CLSID: u32 = 0xebfb_0402;
/// The instance's own interface ID. The manager's `get_instance` requests it from the front instance.
pub const IID_DISASTER_INSTANCE_TOXIC: u32 = 0xebfb_0403;
/// The "`ToxicSpill`" command (Init/Shutdown/OnStandardMessage: 201015738).
pub const CMD_TOXIC_SPILL: u32 = <msg::CmdToxicSpill as av_api::msg::MessageId>::ID;
/// Priority of the instance as a tickable object (Init/Shutdown: 255).
pub const TOXIC_TICK_PRIORITY: u32 = 0xff;
/// Amount of waste spilled by an attempted disaster start.
pub const ATTEMPT_SPILL_AMOUNT: i32 = 120;

/// ToxicOccupant as DisasterInstanceToxic uses it (sizeof 0x98 in the original). The
/// class (R11-O0-20) implements this trait.
pub trait ToxicOccupantView: ToxicOccupantInterface {
    /// Amount of waste remaining, as an unsigned 32-bit value.
    fn amount(&self) -> u32;
    fn set_amount(&self, v: u32);
    /// The cell coordinates, written by `set_cell`.
    fn cell(&self) -> (i32, i32);
    /// Sets the occupant's cell coordinates.
    fn set_cell(&self, x: i32, z: i32);
    /// Initializes the occupant.
    fn init(&self) -> bool;
    /// Shuts the occupant down.
    fn shutdown(&self) -> bool;
}

/// Creates a new toxic occupant with a reference taken, as spilling waste does.
pub fn new_toxic_occupant() -> Rc<dyn ToxicOccupantView> {
    let t = crate::toxic_occupant::ToxicOccupant::new();
    t.occ.add_ref();
    t as Rc<dyn ToxicOccupantView>
}

use crate::disaster_layer::sl_atm;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn command_server() -> Rc<dyn ::av_lib::command_support::CommandServerReg> {
    ctx().command_server()
}

/// Reads the command parameter set from the `ToxicSpill` message's `GetVoid1` slot, reached through the message's command interface (see av_lib `gz_command.rs`). Data 1 holds only the object's address (`Rc::as_ptr`), not a `*const Rc<dyn ..>`. Reading it back as an `Rc` was undefined behavior; the same fix applies to `get_simulation_date` and the simulator's message handling. A message without the command interface would be a null read.
fn cmd_params(msg: &MessageRef) -> Rc<dyn CommandParameterSetInterface> {
    sl::command_message_face(msg).expect("ToxicSpill: null command parameters").command_parameters()
}

fn same_occupant(a: &Rc<dyn ToxicOccupantView>, b: &Rc<dyn ToxicOccupantView>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The toxic disaster instance. It implements the reference-counted base, the disaster instance
/// interface and the message target interface.
pub struct DisasterInstanceToxic {
    /// Self handle: `as_target`, `me_instance`, `shutdown`, `update` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The reference count. Its last release runs the destructor, which shuts the instance down if
    /// it was started.
    pub ref_count: framework::refcount::RefCount,
    pub initialized: Cell<bool>,
    /// The city's disaster layer, taken with an added reference.
    pub layer: RefCell<Option<Rc<dyn DisasterLayerInterface>>>,
    /// The toxic manager object. The manager interface is obtained from this object.
    pub manager: RefCell<Option<Rc<dyn DisasterManagerInterface>>>,
    /// A timer in milliseconds, based on `SDL_GetTicks` ([`LayerTimer`], not the sound clock, whose
    /// skipped stalls would throw the elapsed time back below `next_update` and stop the updates).
    pub timer: RefCell<LayerTimer>,
    /// The elapsed time of the next Update.
    pub next_update: Cell<u32>,
    /// A list of toxic occupants, in list order.
    pub toxics: RefCell<Vec<Rc<dyn ToxicOccupantView>>>,
}

impl DisasterInstanceToxic {
    /// Creates an instance that is not yet initialized: no layer or manager, a timer set up with 4, elapsed time at zero, and an empty occupant list.
    pub fn new() -> Rc<Self> {
        let inst = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            initialized: Cell::new(false),
            layer: RefCell::new(None),
            manager: RefCell::new(None),
            timer: RefCell::new(LayerTimer::new(4)),
            next_update: Cell::new(0),
            toxics: RefCell::new(Vec::new()),
        });
        THREAD_STATE.with(|tls| tls.toxic_instances.publish(&inst));
        inst
    }

    /// The toxic instance behind an interface handle, read from this crate's typed slot. None when the handle is not a toxic instance this crate created.
    pub fn concrete_of(inst: &Rc<dyn DisasterInstance>) -> Option<Rc<Self>> {
        THREAD_STATE.with(|tls| tls.toxic_instances.get(inst))
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn me_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    /// Returns the instance viewed as the `DisasterInstance` interface.
    pub fn as_disaster_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me_instance()
    }

    /// Toxic instances have no location, so this always returns false.
    pub fn get_location(&self, _x: &mut i32, _z: &mut i32) -> bool {
        false
    }

    /// Returns phase 1.
    pub fn get_phase(&self) -> i32 {
        1
    }

    /// Returns the instance's ID, 0xebfb0404.
    pub fn get_id(&self) -> i32 {
        DISASTER_TOXIC_ID.cast_signed()
    }

    /// Returns the owning manager as an `DisasterManagerInterface`, or none if it is unset.
    pub fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.manager.borrow().clone()
    }

    /// Initializes the instance once; later calls do nothing. Starts the timer and takes references to the layer and to the toxic manager. The layer is not null-checked. Adds this instance to the manager's list (also not null-checked), registers the animation tick (255) with the tick manager, and tells the layer that the disaster has begun. Returns true.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        self.timer.borrow_mut().start();
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("cSC4DisasterInstanceToxic::Init: null disaster layer");
        *self.layer.borrow_mut() = Some(layer.clone());
        if let Some(m) = layer.get_disaster_manager(DISASTER_TOXIC_ID) {
            *self.manager.borrow_mut() = Some(m);
        }
        let me = self.me_instance();
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstanceToxic::Init: null manager (+0x30)");
        mgr.add_instance_to_list(me.as_ref());
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.add_tickable_object(Some(&t), TOXIC_TICK_PRIORITY);
        }
        layer.disaster_has_begun(me.as_ref());
        true
    }

    /// Shuts the instance down once; if it was never initialized, it just returns true. Removes the instance from the animation tick list (255). If a layer is attached, notifies it that the disaster has ended, unregisters this instance's locations, and releases it. Removes this instance from the manager's list (not null-checked) and releases the manager. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        let keep = self.me.upgrade();
        self.initialized.set(false);
        if let (Some(atm), Some(t)) = (sl_atm(), self.as_target()) {
            atm.remove_tickable_object(Some(&t), TOXIC_TICK_PRIORITY);
        }
        let me = self.me_instance();
        let layer = self.layer.borrow().clone();
        if let Some(layer) = layer {
            layer.disaster_has_ended();
            layer.unregister_disaster_locations(me.as_ref());
            let l = self.layer.borrow_mut().take();
            drop(l);
        }
        let mgr = self.manager.borrow().clone().expect("cSC4DisasterInstanceToxic::Shutdown: null manager (+0x30)");
        mgr.remove_instance_from_list(me.as_ref());
        let m = self.manager.borrow_mut().take();
        drop(m);
        drop(keep);
        true
    }

    /// Shuts down if the instance was initialized, then frees the list's nodes. Occupants are not explicitly released here; their references end with the list.
    pub fn drop_d2(&self) {
        if self.initialized.get() {
            DisasterInstanceToxic::shutdown(self);
        }
        let l = std::mem::take(&mut *self.toxics.borrow_mut());
        drop(l);
    }

    /// Counts the occupants whose cell lies inside the rectangle. Bounds are inclusive on all sides. Returns 0 when the list is empty.
    pub fn get_toxic_count_in_cell_rect(&self, r: &GridRect<i32>) -> i32 {
        let list = self.toxics.borrow();
        if list.is_empty() {
            return 0;
        }
        let mut n = 0i32;
        for occ in list.iter() {
            let (x, z) = occ.cell();
            n += i32::from(r.x1 <= x && r.y1 <= z && r.x2 >= x && r.y2 >= z);
        }
        n
    }

    /// If an occupant already sits on the cell, adds the amount to it. Otherwise creates a new occupant with a reference taken, sets its cell, initializes it and gives it the amount. Inserts it into the occupant manager at position 0, appends it to the end of the list, and registers the cell with the layer. Returns true.
    pub fn spill_toxic_waste(&self, x: i32, z: i32, amount: i32) -> bool {
        let list = self.toxics.borrow().clone();
        for occ in &list {
            let (cx, cz) = occ.cell();
            if cx == x && cz == z {
                occ.set_amount(occ.amount().wrapping_add(amount.cast_unsigned()));
                return true;
            }
        }
        drop(list);
        let occ = new_toxic_occupant();
        occ.set_cell(x, z);
        occ.init();
        occ.set_amount(amount.cast_unsigned());
        let as_occ = occ.as_occupant();
        let om = ctx().occupant_manager();
        om.insert_occupant(as_occ.as_ref(), 0);
        self.toxics.borrow_mut().push(occ);
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("SpillToxicWaste: null disaster layer");
        layer.register_disaster_location(self.me_instance().as_ref(), x, z, as_occ.as_ref(), 0, false);
        true
    }

    /// Runs at most once per second of timer time. Each occupant loses 1 unit, or 4 times its hosed value floored at zero when it is hosed. The amount is unsigned, so subtracting from zero wraps. An occupant that reaches zero is removed from the occupant manager, shut down, removed from the list, released, and its location is unregistered from the layer. If the list is empty at the end, the instance shuts down.
    pub fn update(&self) {
        let now = self.timer.borrow().elapsed();
        if now < self.next_update.get() {
            return;
        }
        let keep = self.me.upgrade();
        self.next_update.set(now.wrapping_add(1000));
        let mut i = 0usize;
        loop {
            let occ = self.toxics.borrow().get(i).cloned();
            let Some(occ) = occ else { break };
            let hosed = occ.get_hosed();
            let v = if hosed == 0 {
                occ.amount().wrapping_sub(1)
            } else {
                let d = (hosed.cast_unsigned()) << 2;
                let a = occ.amount();
                a.saturating_sub(d)
            };
            occ.set_amount(v);
            if v != 0 {
                i += 1;
                continue;
            }
            let as_occ = occ.as_occupant();
            let om = ctx().occupant_manager();
            om.remove_occupant(as_occ.as_ref(), true, 0);
            occ.shutdown();
            {
                let mut l = self.toxics.borrow_mut();
                if l.get(i).is_some_and(|o| same_occupant(o, &occ)) {
                    l.remove(i);
                } else if let Some(p) = l.iter().position(|o| same_occupant(o, &occ)) {
                    l.remove(p);
                }
            }
            drop(occ);
            let city = ctx().city();
            let layer = city.get_disaster_layer().expect("Update: null disaster layer");
            layer.unregister_disaster_location_by_occupant(self.me_instance().as_ref(), as_occ.as_ref());
        }
        if !self.toxics.borrow().is_empty() {
            return;
        }
        DisasterInstanceToxic::shutdown(self);
        drop(keep);
    }

    /// Runs `update` on the animation tick and returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        // the tick (DoMessage: -2035478290)
        match_msg!(msg {
            msg::AnimationTick(_) => self.update(),
            _ => {}
        });
        true
    }
}

/// The manager's `get_instance` asks the front instance for this ID. The instance answers with itself as its concrete class.
impl framework::object::InterfaceId for DisasterInstanceToxic {
    const IID: u32 = IID_DISASTER_INSTANCE_TOXIC;
}
framework::role_slot!(DisasterInstanceToxic);

impl Object for DisasterInstanceToxic {
    // Answers the DisasterInstance interface, the class's own ID (returning itself), and the base unknown interface (ID 1). Any other ID fails. Release uses the base reference counting. When the count drops below two, the destructor shuts the instance down if it was initialized. The concrete ID is answered by this interface, so it is not missing.
    framework::interfaces! { DisasterInstanceToxic [ref_count => DisasterInstanceToxic::drop_d2] {
        dyn DisasterInstance,
        struct DisasterInstanceToxic,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstanceToxic {
    fn shutdown(&self) -> bool {
        DisasterInstanceToxic::shutdown(self)
    }
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        DisasterInstanceToxic::get_manager(self)
    }
    fn get_id(&self) -> i32 {
        DisasterInstanceToxic::get_id(self)
    }
    fn get_location(&self, x: &mut i32, z: &mut i32) -> bool {
        DisasterInstanceToxic::get_location(self, x, z)
    }
    fn get_phase(&self) -> i32 {
        DisasterInstanceToxic::get_phase(self)
    }
}

impl MessageTarget2Interface for DisasterInstanceToxic {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

/// DisasterManagerToxic (sizeof 0x80): DisasterManager and DisasterManagerToxicInterface at
pub struct DisasterManagerToxic {
    /// Self handle: `as_isc4_disaster_manager`, `init`, `shutdown` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    pub base: DisasterManager,
}

impl DisasterManagerToxic {
    /// Creates a manager with the base disaster-manager state initialized and its interface tables set up.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new() })
    }

    /// Drops the manager's own interface tables, then the base disaster-manager state.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Returns the manager viewed as an `DisasterManagerInterface` interface.
    pub fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Always returns false.
    pub fn attempt_disaster_start(&self) -> bool {
        false
    }

    /// Returns the manager's class ID, 0xebfb0402.
    pub fn get_gzclsid(&self) -> u32 {
        DISASTER_MANAGER_TOXIC_CLSID
    }

    /// Returns the ID 0xebfb0404, the same as the instance.
    pub fn get_id(&self) -> i32 {
        DISASTER_TOXIC_ID.cast_signed()
    }

    /// If the list is non-empty, returns its front instance, obtained by querying the instance's interface ID, which takes a reference. Otherwise allocates a new 112-byte instance, initializes it (which registers it with this manager through the layer) and takes a reference.
    pub fn get_instance(&self) -> Option<Rc<DisasterInstanceToxic>> {
        let front = self.base.instances.borrow().first().cloned();
        if let Some(front) = front {
            let r = DisasterInstanceToxic::concrete_of(&front);
            if let Some(r) = &r {
                framework::refcount::add_ref(&**r); // Takes a reference on the instance handed out.
            }
            return r;
        }
        let inst = DisasterInstanceToxic::new();
        inst.init();
        framework::refcount::add_ref(&*inst); // Takes a reference on the instance handed out.
        Some(inst)
    }

    /// Returns 0 when there is no instance. Otherwise gets the instance, takes a reference, returns its occupant count (a null instance would crash), then releases the reference.
    pub fn get_toxic_count_in_cell_rect(&self, r: &GridRect<i32>) -> i32 {
        if self.base.instances.borrow().is_empty() {
            return 0;
        }
        let inst = self.get_instance();
        if let Some(i) = &inst {
            framework::refcount::add_ref(&**i); // Takes a reference on the instance.
        }
        let i = inst.expect("GetToxicCountInCellRect: null instance");
        let n = i.get_toxic_count_in_cell_rect(r);
        framework::refcount::release(&*i); // Releases the reference on the instance.
        n
    }

    /// Returns 0 when there is no instance. Otherwise returns the instance's occupant count, which is the size of its list. A null instance would read an invalid address.
    pub fn get_toxic_count(&self) -> i32 {
        if self.base.instances.borrow().is_empty() {
            return 0;
        }
        let i = self.get_instance().expect("GetToxicCount: null instance (read of 0x68)");
        framework::refcount::add_ref(&*i); // Takes a reference on the instance.
        let n = i.toxics.borrow().len().trunc::<i32>();
        framework::refcount::release(&*i); // Releases the reference.
        n
    }

    /// Attempts to start a toxic spill at (x, z) with an amount of 120. Takes a reference on the manager instance around the call, without checking it for null. Always returns false.
    pub fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        let inst = self.get_instance();
        if let Some(i) = &inst {
            framework::refcount::add_ref(&**i); // Takes a reference on the instance.
        }
        let i = inst.expect("AttemptDisasterStart: null instance");
        i.spill_toxic_waste(x, z, ATTEMPT_SPILL_AMOUNT);
        framework::refcount::release(&*i); // Releases the reference taken above.
        false
    }

    /// Initialises the base disaster manager, then registers the "`ToxicSpill`" command on the command server along with its matching notification.
    pub fn init(&self) -> bool {
        let r = self.base.init();
        command_server().register_command(CMD_TOXIC_SPILL, "ToxicSpill", None);
        let ms2 = sl_ms2().expect("cSC4DisasterManagerToxic::Init: SL::spMS2 null");
        if let Some(t) = self.me.upgrade().map(|m| m as TargetRef) {
            ms2.subscribe::<msg::CmdToxicSpill>(&t);
        }
        r
    }

    /// Removes the command and the notification, then shuts down the base disaster manager.
    pub fn shutdown(&self) -> bool {
        command_server().unregister_command(CMD_TOXIC_SPILL);
        let ms2 = sl_ms2().expect("cSC4DisasterManagerToxic::Shutdown: SL::spMS2 null");
        if let Some(t) = self.me.upgrade().map(|m| m as TargetRef) {
            ms2.unsubscribe::<msg::CmdToxicSpill>(&t);
        }
        self.base.shutdown()
    }

    /// Handles the "`ToxicSpill`" command. Reads parameters 0, 1 and 2 as signed 32-bit x, z and amount, takes a reference on the manager instance, spills toxic waste at that position, and releases the reference. Returns true.
    pub fn on_standard_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::CmdToxicSpill(_) => {}
            _ => return true,
        });
        let params = cmd_params(msg);
        let arg = |k: u32| params.get_parameter(k).expect("ToxicSpill: missing parameter").get_val_sint32_2();
        let x = arg(0);
        let z = arg(1);
        let amount = arg(2);
        let inst = self.get_instance();
        if let Some(i) = &inst {
            framework::refcount::add_ref(&**i); // Takes a reference on the instance.
        }
        let i = inst.expect("ToxicSpill: null instance");
        i.spill_toxic_waste(x, z, amount);
        framework::refcount::release(&*i); // Releases the reference.
        true
    }
}

impl Object for DisasterManagerToxic {
    // Interface lookup uses the defaults. The interface lookup returns an embedded sub-object for interface `0x4c1e8345` and otherwise defers to the base manager's implementation. AddRef and Release have no side effects.
    framework::interfaces! { DisasterManagerToxic {
        dyn DisasterManagerToxicInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerToxic {
    fn as_toxic_manager(self: Rc<Self>) -> Option<Rc<dyn DisasterManagerToxicInterface>> {
        Some(self)
    }
    fn init(&self) -> bool {
        DisasterManagerToxic::init(self)
    }
    fn shutdown(&self) -> bool {
        DisasterManagerToxic::shutdown(self)
    }
    fn get_id(&self) -> i32 {
        DisasterManagerToxic::get_id(self)
    }
    fn attempt_disaster_start(&self) -> bool {
        DisasterManagerToxic::attempt_disaster_start(self)
    }
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        DisasterManagerToxic::attempt_disaster_start_at(self, x, z)
    }
    framework::delegate! { to self.base;
        fn add_instance_to_list(&self, instance: Option<&Rc<dyn DisasterInstance>>);
        fn remove_instance_from_list(&self, inst: Option<&Rc<dyn DisasterInstance>>) -> bool;
        fn get_active_instance_count(&self) -> i32;
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl DisasterManagerToxicInterface for DisasterManagerToxic {
    fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        DisasterManagerToxic::as_disaster_manager(self)
    }
    fn get_toxic_count_in_cell_rect(&self, r: &GridRect<i32>) -> i32 {
        DisasterManagerToxic::get_toxic_count_in_cell_rect(self, r)
    }
    fn get_toxic_count(&self) -> i32 {
        DisasterManagerToxic::get_toxic_count(self)
    }
}

impl MessageTarget2Interface for DisasterManagerToxic {
    /// Messages are handled by the base manager's dispatch, together with this class's standard-message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

#[cfg(test)]
mod tests_toxic_spill;
