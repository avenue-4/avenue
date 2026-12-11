//! Keeps the two commercial proximity maps: one grid for developer type 0x3320 and one for 0x3330. Both are rebuilt by flood fill from the building map, one step per idle message. A state field drives the steps and a "dirty" flag tracks when a rebuild is needed.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::map_utilities::MapUtilities;
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::cast::*;
use framework::message2::{Message2 as Msg2, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// The interface lookup compares against the message target interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// The interface lookup compares against the serializable interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Object.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
pub const COMMERCIAL_SIMULATOR_CLSID: u32 = 0x8990_c080;
/// The IID Read asks `ReadSerializable` for (-910322790, SimGridInterface<unsigned char>).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_SIM_GRID_U8_READ: u32 = (-910_322_790i32) as u32;
/// Occupant inserted / removed (Init's `AddNotification`, `DoMessage`).
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// The two messages that run `DoIdle`.
pub const MSG_IDLE_A: u32 = <msg::Idle as MessageId>::ID;
pub const MSG_IDLE_B: u32 = <msg::Daily as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::OccupantInserted, msg::OccupantRemoved];
/// Occupant type value identifying a building.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// The two demands Init asks for (GetDemand(id, 0)).
pub const DEMAND_COMMERCIAL_A: u32 = 0x3000;
pub const DEMAND_COMMERCIAL_B: u32 = 0x3800;
/// `GetProximityMap`'s developer types.
pub const DEVELOPER_TYPE_A: u32 = 0x3320;
pub const DEVELOPER_TYPE_B: u32 = 0x3330;
/// Instance IDs of the two proximity grids (Init).
pub const PROXIMITY_MAP_A_INSTANCE: u32 = 0x89d5_b788;
pub const PROXIMITY_MAP_B_INSTANCE: u32 = 0x89d5_b6ef;
/// The agent name Init registers (EngineString built inline, 23 chars).
pub const AGENT_NAME: &str = "cSC4CommercialSimulator";

thread_local! {
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Building profile purpose check: the first int of the building profile (`f0` of the record) equals 3.
fn building_profile_first_int(p: &BuildingOccupant_BuildingProfile) -> i32 {
    p.purpose.cast_signed()
}

/// The simulator struct, which carries its interface vtables.
pub struct CommercialSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The building development simulator, held with a reference added.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// The city, held with a reference added.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server, held with a reference added.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// Set when a building of purpose 3 is placed; the idle cycle restarts from state 3.
    pub dirty: Cell<bool>,
    /// Current state of the idle cycle.
    pub idle_state: Cell<i32>,
    /// The two demands for purposes 0x3000 and 0x3800, held with a reference added.
    pub demand_a: RefCell<Option<Rc<dyn DemandInterface>>>,
    pub demand_b: RefCell<Option<Rc<dyn DemandInterface>>>,
    /// Tract size of the proximity grids, as set by the constructor.
    pub tract_size: Cell<u8>,
    /// The two proximity maps.
    pub proximity_a: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub proximity_b: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
}

framework::concrete_slot!(CommercialSimulator);

impl CommercialSimulator {
    /// Default constructor: all fields zero, except the dirty flag set to 1, the state set to 3 and the tract size set to 1. `new(tract_size)` is kept for the existing tests and other callers.
    pub fn new_default() -> Rc<Self> {
        let s = Self::new(1);
        s.dirty.set(true);
        s.idle_state.set(3);
        s
    }

    /// Zeroed object with `tract_size` (the constructor is another sheet's).
    pub fn new(tract_size: u8) -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                initialized: Cell::new(false),
                ref_count: framework::refcount::RefCount::new(0),
                building_development_sim: RefCell::new(None),
                city: RefCell::new(None),
                ms2: RefCell::new(None),
                dirty: Cell::new(false),
                idle_state: Cell::new(0),
                demand_a: RefCell::new(None),
                demand_b: RefCell::new(None),
                tract_size: Cell::new(tract_size),
                proximity_a: RefCell::new(None),
                proximity_b: RefCell::new(None),
            });
            CommercialSimulator::publish_concrete(&rc);
            rc
        }
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// The proximity grid built inline by Init: a new grid is allocated, its interface vtables,
    /// CLSID, reference count and Init flag are set to 1, the tract size is set from `tract_size`,
    /// then the instance ID is set.
    fn new_proximity_grid(&self, instance: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g: Rc<dyn SimGridInterface<u8>> = SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the grid. Releasing the last reference shuts it down.
        g.init();
        g.set_tract_size(i32::from(self.tract_size.get()));
        g.set_instance_id(instance);
        g
    }

    /// Initialises the simulator on the first call only. It sets the initialised flag and registers this agent with the simulator at message IDs 0, 10, 4 and 6, with value 2. Then, for each service still unset, it subscribes to notifications 0x99ef1142 and 0x99ef1143 on the MS2 service and obtains the city and building development simulator.
    /// The city's demand simulator supplies demands 0x3000 and 0x3800, each acquired with a reference. When both are available, the two proximity grids are created if missing (instance 0x89d5b6ef for 0x3330, 0x89d5b788 for 0x3320) and the result is true. A missing simulator or demand gives false.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        STATIC_INITIALIZED.with(|s| {
            if !s.get() {
                s.set(true);
            }
        });
        let target = self.as_target();
        let name = EngineString::from(AGENT_NAME);
        if self.ms2.borrow().is_none() {
            let Some(ms2) = sl_ms2() else {
                return false;
            };
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = target.as_ref() {
                SUBSCRIPTIONS.add(&*ms2, t);
            }
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.building_development_sim.borrow().is_none() {
            *self.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
        }
        let city = self.city.borrow().clone().expect("+0x28");
        let Some(demand_sim) = city.get_demand_simulator() else {
            return false;
        };
        let a = demand_sim.get_demand(DEMAND_COMMERCIAL_A, 0);
        *self.demand_a.borrow_mut() = a.clone();
        if a.is_none() {
            return false;
        }
        let b = demand_sim.get_demand(DEMAND_COMMERCIAL_B, 0);
        *self.demand_b.borrow_mut() = b.clone();
        if b.is_none() {
            return false;
        }
        if self.proximity_b.borrow().is_none() {
            let g = self.new_proximity_grid(PROXIMITY_MAP_B_INSTANCE);
            *self.proximity_b.borrow_mut() = Some(g);
        }
        if self.proximity_a.borrow().is_none() {
            let g = self.new_proximity_grid(PROXIMITY_MAP_A_INSTANCE);
            *self.proximity_a.borrow_mut() = Some(g);
        }
        // The agent is registered last, once every service it uses is in place, and the flag is set only on success.
        self.initialized.set(true);
        let sim = ctx().simulator();
        sim.add_agent(target.as_ref(), 0, &name, 2);
        sim.add_agent(target.as_ref(), 10, &name, 2);
        sim.add_agent(target.as_ref(), 4, &name, 2);
        sim.add_agent(target.as_ref(), 6, &name, 2);
        true
    }

    /// Shuts the simulator down and returns true. It clears the initialised flag, shuts down and releases the 0x3330 grid, then the 0x3320 grid, and releases the city and development simulator. It removes both notifications and releases MS2, releases the demands, then removes this agent from the city's simulator.
    pub fn shutdown(&self) -> bool {
        let partial = self.ms2.borrow().is_some() || self.city.borrow().is_some();
        if !self.initialized.get() && !partial {
            return true;
        }
        self.initialized.set(false);
        if let Some(g) = self.proximity_b.borrow_mut().take() {
            g.shutdown();
            framework::refcount::release(&*g);
        }
        if let Some(g) = self.proximity_a.borrow_mut().take() {
            g.shutdown();
            framework::refcount::release(&*g);
        }
        self.city.borrow_mut().take();
        self.building_development_sim.borrow_mut().take();
        let target = self.as_target();
        if let Some(ms2) = self.ms2.borrow_mut().take()
            && let Some(t) = target.as_ref()
        {
            SUBSCRIPTIONS.remove(&*ms2, t);
        }
        self.demand_a.borrow_mut().take();
        self.demand_b.borrow_mut().take();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(target.as_ref());
        }
        true
    }

    /// Writes the state: a 16-bit version of 1, then a byte that is 1 when the dirty flag is set or the state is not 3, then both proximity grids. Returns true if no stream error occurred.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let v = if self.dirty.get() { true } else { self.idle_state.get() != 3 };
        s.set_uint8(u8::from(v));
        let su = s;
        let a = self.proximity_a.borrow().clone();
        write_serializable_rc(su, a.as_ref());
        let b = self.proximity_b.borrow().clone();
        write_serializable_rc(su, b.as_ref());
        !s.get_error()
    }

    /// Reads the state back. The 16-bit version must be 1. A byte sets the dirty flag (non-zero means true), and both proximity grids are read in without adding a reference. Returns true if no stream error occurred.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut flag = 0u8;
        s.get_uint8(&mut flag);
        self.dirty.set(flag != 0);
        let su = s;
        let a: Option<Rc<dyn SimGridInterface<u8>>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.proximity_a.borrow_mut() = a;
        let b: Option<Rc<dyn SimGridInterface<u8>>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.proximity_b.borrow_mut() = b;
        !s.get_error()
    }

    /// A timer started here is never read. Its start only has the side effect of a clock read ([`crate::land_value_simulator::idle_rz_timer_start`]).
    /// State 0 moves to 1 and falls through to state 1: it flood-fills the 0x3320 grid from the building map using key `GetBuildingMapKey(3, 2)`, then moves to 2. State 2 does the same for the 0x3330 grid with key `(3, 3)` and moves to 3. State 3, when the dirty flag is set, clears it and returns to 0.
    pub fn do_idle(&self) {
        if !self.initialized.get() {
            return;
        }
        crate::land_value_simulator::idle_rz_timer_start();
        let mut state = self.idle_state.get();
        if state == 0 {
            self.idle_state.set(1);
            state = 1;
        }
        match state {
            1 | 2 => {
                let (dst, wealth, next) = if state == 1 {
                    (self.proximity_a.borrow().clone(), 2, 2)
                } else {
                    (self.proximity_b.borrow().clone(), 3, 3)
                };
                let Some(bds) = self.building_development_sim.borrow().clone() else {
                    return;
                };
                let map = bds.get_building_map();
                let key = bds
                    .get_building_map_key_by_type(BuildingOccupant_PurposeType(3), BuildingOccupant_WealthType(wealth));
                MapUtilities::flood_fill_distance_grid(dst.as_deref(), map.as_deref(), key.trunc::<u8>());
                self.idle_state.set(next);
            }
            3 if self.dirty.get() => {
                self.dirty.set(false);
                self.idle_state.set(0);
            }
            _ => {}
        }
    }

    /// Handles occupant inserted or removed messages. The message's third data value must be a building type (0x278128a0). Its void1 value is queried for the building occupant interface, and if its building profile's first int is 3, the dirty flag is set. Messages 0x6695681a (which also reads and discards a data value) and 0x66956814 run `DoIdle`. Always returns true.
    pub fn do_message_impl(&self, msg: &dyn Msg2) -> bool {
        let t = msg.get_type();
        if t.wrapping_sub(MSG_OCCUPANT_INSERTED) >= 2 {
            if t == MSG_IDLE_A {
                msg.get_data(3);
            } else if t != MSG_IDLE_B {
                return true;
            }
            self.do_idle();
            return true;
        }
        if msg.get_data(3).trunc::<u32>() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        let Some(b) =
            framework::message2::take_unknown::<dyn OccupantInterface>(msg).and_then(|o| o.as_building_occupant())
        else {
            return true;
        };
        let profile = b.get_building_profile();
        if building_profile_first_int(&profile) == 3 {
            self.dirty.set(true);
        }
        true
    }

    /// Returns the proximity grid for developer type 0x3320 or 0x3330, or none for any other type.
    pub fn proximity_map(&self, t: u32) -> Option<Rc<dyn SimGridInterface<u8>>> {
        match t {
            DEVELOPER_TYPE_A => self.proximity_a.borrow().clone(),
            DEVELOPER_TYPE_B => self.proximity_b.borrow().clone(),
            _ => None,
        }
    }
}

// Destruction has no effect beyond restoring the vtables.

impl Object for CommercialSimulator {
    // Interface IDs are checked in a fixed order.
    // AddRef increments the reference count. Release decrements a count of 2 or more and returns it. Otherwise it shuts down, deletes the object, and returns 0.
    framework::interfaces! { CommercialSimulator [ref_count => CommercialSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn CommercialSimulatorInterface,
        struct CommercialSimulator,
    } }
}

/// Exists only in Avenue, not in the original binary: the IID of the concrete commercial simulator
/// interface. Code that reads the class's own state, which the original reaches through the concrete
/// pointer, asks for it by query.
pub const IID_PORT_COMMERCIAL_SIMULATOR: u32 = 0xffff_0d43;
impl framework::object::InterfaceId for CommercialSimulator {
    const IID: u32 = IID_PORT_COMMERCIAL_SIMULATOR;
}
framework::role_slot!(CommercialSimulator);

impl CommercialSimulatorInterface for CommercialSimulator {
    fn init(&self) -> bool {
        CommercialSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        CommercialSimulator::shutdown(self)
    }
    /// See `proximity_map`.
    fn get_proximity_map(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
    ) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.proximity_map(developer_type.0)
    }
}

impl Serializable for CommercialSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        CommercialSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        CommercialSimulator::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class ID 0x8990c080.
        return COMMERCIAL_SIMULATOR_CLSID
    }
}

impl framework::message2::MessageTarget2Interface for CommercialSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

#[cfg(test)]
mod tests_behaviour;
