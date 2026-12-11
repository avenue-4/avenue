//! The My Sim who gets around by car, bus, train... through the city (the `My Street Sim`): follows an automaton and feeds the trip's Lua table with what is around it.
//! The base `MySim` is its own `Rc<MySim>` (`sim`), built with `Rc::new_cyclic` so it knows its own `me`, so it cannot be embedded by value. Virtual calls the code makes on `this` go to this type's overrides; calls the base makes on `this` go to the base, since `MySim` has no trait of virtuals for a derived type to hook into.
//! The automaton pointer lives in the base's `f1a0` (see [`MyStreetSim::automaton`]).
//! The message target given to the automaton's add and remove callback is one adapter, created in the constructor (`target`), so the identity matches between add and remove.
//! The Lua string (created in the constructor, never replaced) is `Option<EngineString>`; each `SetTableString` pushes a copy.
//! The IID for the `MySim` class returns the base's `Rc<MySim>`, not the derived object.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::TimerStream;
use av_iface::*;
use framework::match_msg;
use framework::message2::MessageRef;

use crate::my_sim::{DISASTER_ID_FIRE, DISASTER_ID_RIOT, LANDMARK_BUDGET_PURPOSE, LANDMARK_GROUP, MySim};
use crate::my_sim_dispatch::Location;
use crate::my_street_sim_input_control::{MyStreetSimInputControl, VIEW_INPUT_CONTROL_ID};

/// The IID that returns the whole object.
pub const IID_MY_STREET_SIM: u32 = 0x0bf6_069f;
pub const CLSID_MY_STREET_SIM: u32 = 0x0bf6_06a5;
/// The bitmap ID the constructor writes: 200946462.
pub const STREET_SIM_BITMAP_ID: i32 = 200_946_462;
/// Message handling: the tick that updates the trip, the update request (data: the My Street Sim interface) and the state change that releases the automaton.
pub const MSG_STREET_SIM_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
pub const MSG_STREET_SIM_UPDATE: u32 = <msg::MySimUpdate as MessageId>::ID;
pub const MSG_STREET_SIM_DETACH: u32 = <msg::AutomatonCallback as MessageId>::ID;
/// The data (`GetData2` <= 5) that release the automaton: bits of `0x2c` (2, 3 and 5).
const DETACH_DATA_MASK: u64 = 0x2c;
/// Setting the automata flag (`0x0200_0000`) to true attaches the automaton.
const AUTOMATA_FLAG_STREET_SIM: u32 = 0x0200_0000;
/// The wealth value written to the Lua table when an automaton is attached: 2.0.
const STREET_SIM_WEALTH: f64 = 2.0;
/// The `travel_type` used when there is no transport type: 9.
const TRAVEL_TYPE_NONE: i32 = 9;
/// The automaton's behavior that turns on "`trip_idle`" when on foot.
const BEHAVIOR_IDLE: u32 = 7;
/// The tracker type used when tracking a My Sim occupant: 3.
const TRACKER_TYPE_MY_SIM: u32 = 3;

pub struct MyStreetSim {
    me: Weak<MyStreetSim>,
    /// Holds the base `MySim` state, which the fields below extend.
    pub sim: Rc<MySim>,
    /// The trip's transport type (traffic simulator travel type; 9 = none).
    pub travel_type: Cell<i32>,
    /// An empty string, used as the "`trip_landmark_name`" when no landmark is nearby.
    pub empty_landmark_name: RefCell<Option<EngineString>>,
    /// The current target, as a message target (see the header).
    target: RefCell<Option<Rc<StreetSimTarget>>>,
}

/// Restart reads the tick clock once and leaves the timer running (reset then start), as in `my_sim.rs`.
fn timer_restart(t: &mut dyn TimerStream) {
    t.reset();
    t.start();
}

use framework::cast::*;
use framework::x86::cvttss2si as cvttss2si32;

/// The state of a My Street Sim in transport is 5 or 4: 5 if a uniform random u32 from the advisor system is below 0x7fffffff, otherwise 4.
pub fn street_sim_state(r: u32) -> i32 {
    i32::from(r < 0x7fff_ffff) | 4
}

/// Pushes a string key and a number value onto the Lua stack, then sets them as a table entry.
fn set_num(lua: &dyn LuaInterface, k: &str, v: f64) {
    lua.push_string(k);
    lua.push_number(v);
    lua.set_table(-3);
}

/// Sets a string in the Lua table under `name`: pushes the string, takes an extra reference, pushes user data tagged with the advisor system's data tag 1, then sets the table entry.
/// The string goes to Lua as a leaked `Box<EngineString>` (the extra reference), as in `my_sim.rs`.
/// The only caller is the trip landmark name, so the name is folded into `trip_landmark_name`.
pub fn set_table_string(lua: &dyn LuaInterface, name: &str, s: &EngineString) {
    lua.push_string(name);
    let p = Box::into_raw(Box::new(EngineString::from_str(s.as_str()))).cast::<c_void>();
    let city = ctx().city();
    let sys = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
    lua.push_user_data(p, sys.get_data_tag(1));
    lua.set_table(-3);
}

impl MyStreetSim {
    /// Constructs the base `MySim` with its timers injected, then sets the bitmap ID to 200946462, the track handle to -1 (none), and the Lua string to a new empty `EngineString`. The transport type is not written here, so it starts at 0.
    /// Factory: builds the object with real timers (period 5) and returns it whole.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new(crate::my_sim::new_rz_timers())
    }

    pub fn new(timers: [Box<dyn TimerStream>; 3]) -> Rc<Self> {
        let sim = MySim::new(timers);
        sim.bitmap_id.set(STREET_SIM_BITMAP_ID);
        sim.put_track_handle(-1);
        let s = Rc::new_cyclic(|me: &Weak<MyStreetSim>| MyStreetSim {
            me: me.clone(),
            sim,
            travel_type: Cell::new(0),
            empty_landmark_name: RefCell::new(Some(EngineString::new())),
            target: RefCell::new(None),
        });
        s.install_target();
        s.sim.publish_behind(&s);
        s
    }

    /// Creates the message target and hands it to the base: the base's balloon init and advisor init register it for notifications, so the message server's subscriber is the whole My Street Sim, not the embedded base.
    fn install_target(&self) {
        let target = Rc::new(StreetSimTarget { sim: self.me.clone() });
        let as_ms2: Rc<dyn framework::message2::MessageTarget2Interface> = target.clone();
        self.sim.set_outer_target(Rc::downgrade(&as_ms2));
        *self.target.borrow_mut() = Some(target);
    }

    /// The followed automaton, read from the base `sim`'s followed automaton.
    pub fn automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.sim.followed_automaton.borrow().clone()
    }

    /// Stores the followed automaton; the caller is responsible for releasing the old one.
    fn set_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> Option<Rc<dyn AutomatonInterface>> {
        std::mem::replace(&mut *self.sim.followed_automaton.borrow_mut(), a.cloned())
    }

    /// `this + 0x20` as MessageTarget2Interface.
    fn message_target(&self) -> Option<Rc<dyn MessageTarget2Interface>> {
        self.target.borrow().clone().map(|t| t as Rc<dyn MessageTarget2Interface>)
    }

    /// Initializes the base and returns false if that fails. Creates the Lua table if none exists yet, then returns true.
    pub fn init(&self, a: i32) -> bool {
        if !AdvisorInterface::init(&*self.sim, a) {
            return false;
        }
        if self.sim.lua_table_ref() == 0 {
            self.sim.create_lua_table();
        }
        true
    }

    /// Shuts down by delegating to the base.
    pub fn shutdown(&self) -> bool {
        AdvisorInterface::shutdown(&*self.sim)
    }

    /// Writes through the base and succeeds only if the stream reports no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        self.sim.write(s);
        !s.get_error()
    }

    /// Reads through the base and succeeds only if the stream reports no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        Serializable::read(&*self.sim, s);
        !s.get_error()
    }

    /// Returns the class's CLSID: `0x0bf6_06a5`.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_MY_STREET_SIM
    }

    /// Returns the track handle (-1 when none is tracked).
    pub fn get_track_handle(&self) -> i32 {
        self.sim.track_handle()
    }

    /// Does nothing without an automaton. Otherwise activates the Lua context and runs balloon simulation with `false`.
    pub fn simulate_day(&self) {
        if self.sim.followed_automaton.borrow().is_none() {
            return;
        }
        MySimInterface::activate_lua_context(self);
        self.sim.simulate_balloons(false);
    }

    /// Does nothing without an automaton. Otherwise activates the Lua context and runs the base's daily events.
    pub fn simulate_day_events(&self) {
        if self.sim.followed_automaton.borrow().is_none() {
            return;
        }
        MySimInterface::activate_lua_context(self);
        self.sim.simulate_day_events();
    }

    /// Does nothing without an automaton. Otherwise runs the base's monthly simulation.
    pub fn simulate_month(&self) {
        if self.sim.followed_automaton.borrow().is_none() {
            return;
        }
        self.sim.simulate_month();
    }

    /// Handles a message by its type, and always then passes it to the base's handler:
    /// Type 0x86ad10ee (tick): when the state field marks the sim active, the simulator exists and is paused, and the timer's elapsed time is at least 3 (unsigned 32-bit), it updates trip variables, simulates balloons with `true`, and restarts the timer.
    /// Type 0x4bc42c48: if the message's object is this very street sim (compared by address), it updates trip variables and simulates balloons with `true`.
    /// Type 0x09d92fc3: if the message's second data value (64-bit) is at most 5 and bit 0x2c is set, it detaches the automaton.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::AnimationTick(_) => {
                if self.sim.state.get() != 0
                    && let Some(sim) = ctx().try_simulator()
                    && sim.is_any_paused()
                {
                    let t = self.sim.timer_3f8.borrow().get_elapsed_time().trunc::<u32>();
                    if t >= 3 {
                        self.update_trip_variables();
                        self.sim.simulate_balloons(true);
                        timer_restart(&mut **self.sim.timer_3f8.borrow_mut());
                    }
                }
            }
            msg::MySimUpdate(_) => {
                let obj = msg.get_unknown();
                let me = std::ptr::from_ref::<MyStreetSim>(self).cast::<u8>();
                if obj.as_ref().is_some_and(|o| Rc::as_ptr(o).cast::<u8>() == me) {
                    self.update_trip_variables();
                    self.sim.simulate_balloons(true);
                }
            }
            msg::AutomatonCallback(_) => {
                let d = msg.get_data(2);
                if d <= 5 && (DETACH_DATA_MASK >> d) & 1 != 0 {
                    MyStreetSimInterface::detach_automaton(self);
                }
            }
            _ => {}
        });
        self.sim.do_message(msg)
    }

    /// Does nothing without an automaton occupant. Otherwise fetches the trip's Lua table and sets its location from the occupant. If the traffic, pollution or crime simulator is missing, it stops there; the table stays on the stack and the pop happens inside that block.
    /// At the position it sets `trip_traffic_congestion` (u8), `trip_time_ratio` (the travel time ratio for the cell and transport type, truncated to int), `trip_wait_length` = 0, air, water and garbage pollution (i16), `trip_crime` (u8), `trip_mayor_rating` (i8; the aura simulator is used without a test), and `trip_eq` and `trip_hq` (float, truncated to int).
    /// It also looks at the zoning developer's lots in a square of the configured side length, taken from the end of the list. It sets the percentages n * (1 / (count + 0.0001)) * 100 (truncated to int), the first milestone (group 0x150a) with its name (or the stored default string) and its funding, and the disasters in the square. Then it pops the table.
    pub fn update_trip_variables(&self) {
        let Some(lua) = self.sim.lua.borrow().clone() else { return };
        lua.get_ref(self.sim.lua_table_ref());
        let mut l208 = Location::new();
        let a = self.automaton().expect("cSC4MyStreetSim +0x1a0 null: the original does not test");
        let occ = a.as_occupant();
        l208.set_by_occupant(occ.as_ref());
        drop(occ);
        let Some(ts) = ctx().try_traffic_sim() else { return };
        let Some(ps) = ctx().try_pollution_sim() else { return };
        let Some(cs) = ctx().try_crime_sim() else { return };
        let aura = ctx().try_aura_sim();
        let rs = ctx().try_residential_sim();
        let (cx, cz) = (l208.cell_x, l208.cell_z);
        let area = self.sim.local_area_size();
        let lua = &*lua;
        let tract = |g: &dyn Fn(f32, f32, &mut i32, &mut i32)| {
            let (mut tx, mut tz) = (0i32, 0i32);
            g(l208.x, l208.z, &mut tx, &mut tz);
            (tx, tz)
        };
        let g = ts.get_congestion_map().expect("GetCongestionMap: the original does not test");
        let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
        let v = g.get_tract_value(tx, tz);
        set_num(lua, "trip_traffic_congestion", f64::from(v));
        let ratio =
            ts.get_travel_time_ratio(cx, cz, TrafficSimulator_TravelType(self.travel_type.get().cast_unsigned()));
        set_num(lua, "trip_time_ratio", f64::from(cvttss2si32(ratio)));
        set_num(lua, "trip_wait_length", f64::from(0.0f32));
        for (i, key) in ["trip_pollution_air", "trip_pollution_water", "trip_pollution_garbage"].into_iter().enumerate()
        {
            let g = ps
                .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                .expect("GetPollutionGrid: the original does not test");
            let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
            set_num(lua, key, f64::from(g.get_tract_value(tx, tz)));
        }
        let g = cs.get_crime_grid().expect("GetCrimeGrid: the original does not test");
        let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
        set_num(lua, "trip_crime", f64::from(g.get_tract_value(tx, tz)));
        let g = aura
            .expect("SL::spAuraSim: the original does not test")
            .get_aura_grid()
            .expect("GetAuraGrid: the original does not test");
        let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
        set_num(lua, "trip_mayor_rating", f64::from(g.get_tract_value(tx, tz)));
        let rs = rs.expect("SL::spResidentialSim: the original does not test");
        let mut l128 = None;
        rs.get_average_eq_grid(&mut l128, None, None);
        let eq = l128.clone().expect("GetAverageEQGrid: the original does not test");
        let (tx, tz) = tract(&|x, z, a, b| eq.position_to_tract(x, z, a, b));
        set_num(lua, "trip_eq", f64::from(cvttss2si32(eq.get_tract_value(tx, tz))));
        let mut l120 = None;
        rs.get_average_hq_grid(&mut l120, None, None);
        let hq = l120.clone().expect("GetAverageHQGrid: the original does not test");
        let (tx, tz) = tract(&|x, z, a, b| hq.position_to_tract(x, z, a, b));
        set_num(lua, "trip_hq", f64::from(cvttss2si32(hq.get_tract_value(tx, tz))));
        let zd = ctx().zone_developer();
        let lm = zd.as_lot_manager();
        // `unsigned v69 = v8 / 2` (sar: signed division) and the corners.
        let half = area / 2;
        let z1 = cz.wrapping_sub(half);
        let x2 = half.wrapping_add(cx);
        let x1 = cx.wrapping_sub(half);
        let z2 = half.wrapping_add(cz);
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        lm.as_ref()
            .expect("InterfaceLookup(cISC4LotManager) failed: the original does not test")
            .get_lots_in_cell_rect(&mut lots, x1, z1, x2, z2, false);
        let (mut d1, mut d2, mut d3, mut wl, mut wm, mut wh, mut count) = (0i32, 0i32, 0i32, 0i32, 0i32, 0i32, 0i32);
        let mut landmark: Option<Rc<dyn BuildingOccupantInterface>> = None;
        // pop_back until empty (the last first).
        while let Some(lot) = lots.pop() {
            let Some(b) = lot.get_building() else { continue };
            let cond = lot.get_condition().0.cast_signed();
            if cond >= 4 {
                d3 += 1;
            } else if cond == 3 {
                d2 += 1;
            } else {
                d1 += i32::from(cond > 1);
            }
            let w = lot.get_occupant_wealth().0.cast_signed();
            if w >= 3 {
                wh += 1;
            } else if w == 2 {
                wm += 1;
            } else {
                wl += i32::from(w > 0);
            }
            let is_landmark = b.as_occupant().is_occupant_group(LANDMARK_GROUP);
            count += 1;
            if landmark.is_none() && is_landmark {
                landmark = Some(b);
            }
        }
        let inv = (1.0f64 / (f64::from(count) + 0.0001)).to_f32_lossy();
        let pct = |n: i32| f64::from(cvttss2si32(n.to_f32_lossy() * inv * 100.0f32));
        set_num(lua, "trip_distress1_p", pct(d1));
        set_num(lua, "trip_distress2_p", pct(d2));
        set_num(lua, "trip_distress3_p", pct(d3));
        set_num(lua, "trip_wealth_low_p", pct(wl));
        set_num(lua, "trip_wealth_med_p", pct(wm));
        set_num(lua, "trip_wealth_high_p", pct(wh));
        set_num(lua, "trip_landmark_nearby", if landmark.is_some() { 1.0 } else { 0.0 });
        match &landmark {
            None => {
                let empty = self.empty_landmark_name.borrow().as_ref().map(|s| EngineString::from_str(s.as_str()));
                set_table_string(lua, "trip_landmark_name", &empty.expect("+0x440 null: the original does not test"));
                set_num(lua, "trip_landmark_funding_p", f64::from(0.0f32));
            }
            Some(b) => {
                let name = b.get_building_name();
                set_table_string(lua, "trip_landmark_name", &EngineString::from_str(name.as_str()));
                let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
                let bs = ctx().budget_sim();
                let ph = b.as_occupant().as_property_holder();
                bs.get_budget_item_for_purpose(ph.as_ref(), LANDMARK_BUDGET_PURPOSE, &mut item);
                set_num(lua, "trip_landmark_funding_p", f64::from(cvttss2si32(item.local_funding * 100.0f32)));
            }
        }
        let dl = ctx().disaster_layer();
        let n = dl.get_disaster_location_count().trunc::<i32>();
        let (mut fire, mut riot, mut any) = (false, false, false);
        let mut i = 0;
        while i < n {
            let mut inst: Option<Rc<dyn DisasterInstance>> = None;
            let (mut x, mut z) = (0i32, 0i32);
            dl.get_disaster_location_by_index(i, &mut inst, Some(&mut x), Some(&mut z));
            if z2 >= z && x2 >= x && x1 <= x && z1 <= z {
                let di =
                    inst.as_ref().expect("GetDisasterLocationByIndex without instance: the original does not test");
                if !riot {
                    riot = di.get_id().cast_unsigned() == DISASTER_ID_RIOT;
                }
                if !fire {
                    fire = di.get_id().cast_unsigned() == DISASTER_ID_FIRE;
                }
                any = true;
            }
            drop(inst);
            if any && fire && riot {
                break;
            }
            i += 1;
        }
        set_num(lua, "trip_fire_nearby", f64::from(u8::from(fire)));
        set_num(lua, "trip_riot_nearby", f64::from(u8::from(riot)));
        set_num(lua, "trip_any_disaster_nearby", f64::from(u8::from(any)));
        lua.pop(1);
        drop(landmark);
        drop(lm);
        drop(l120);
        drop(l128);
    }

    /// If there is no automaton or no occupant data, returns true without attaching. Otherwise it first detaches any existing automaton, then swaps in the new one (the new one takes a reference, the old one is released).
    /// If the automaton is a traffic automaton: sets its cell lifespan to 255, sets the automata flag true, registers the message target as a callback, and takes a reference to the Lua table.
    /// Sets `wealth` = 2 and `trip_in_transit` = 1; `trip_at_location`, `trip_at_transit_switch`, `trip_idle` and `trip_approaching_location` = 0; the occupant data from the automaton; `trip_on_*` and `trip_in_car` = 0; the transport type = 9 (none).
    /// Then, by the occupant's group, checked in this order: 0x4001 on foot (`trip_on_foot` set, state 6, transport type 0; if the behavior is 7, `trip_idle` is set to 1); 0x420b car (1); 0x4200 bus (2); 0x4201 and 0x4215 train (3); 0x422c and 0x422d elevated train (7); 0x422e and 0x422f monorail (8). For transport groups the `trip_*` flag is set to 1, the state is 5 or 4 (see above), and the transport type is the group's type. With no matching group, the state and transport type stay as set.
    /// Finally it sets `state` from the state field, pops the table, updates trip variables, tracks the occupant in the dispatch view as a My Sim (bitmap ID, no extra data), sets the attached flag to 1, and returns true.
    pub fn attach_automaton(&self, new_automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        MyStreetSimInterface::detach_automaton(self);
        let lua = self.sim.lua.borrow().clone();
        let (Some(new_automaton), Some(lua)) = (new_automaton, lua) else { return true };
        let prev_automaton = self.automaton();
        let same = prev_automaton.as_ref().is_some_and(|v| std::ptr::addr_eq(Rc::as_ptr(v), Rc::as_ptr(new_automaton)));
        if !same {
            let old = self.set_automaton(Some(new_automaton));
            drop(old);
        }
        let automaton = self.automaton().expect("+0x1a0");
        // the TrafficAutomaton face is the class trait (its embedded class is `traffic()`)
        let l48 = ::av_automata::traffic_automata::traffic_class_of(&automaton);
        if let Some(t) = l48.as_ref().map(|c| c.traffic()) {
            t.set_cell_lifespan(255);
            t.base.set_automata_flag(AUTOMATA_FLAG_STREET_SIM, true);
        }
        let target = self.message_target();
        automaton.add_callback(target.as_ref());
        let lua = &*lua;
        lua.get_ref(self.sim.lua_table_ref());
        set_num(lua, "wealth", STREET_SIM_WEALTH);
        set_num(lua, "trip_in_transit", 1.0);
        for k in ["trip_at_location", "trip_at_transit_switch", "trip_idle", "trip_approaching_location"] {
            set_num(lua, k, f64::from(0.0f32));
        }
        let occupant = new_automaton.as_occupant().expect("AsOccupant: the original does not test");
        for k in [
            "trip_on_bus",
            "trip_on_foot",
            "trip_on_subway",
            "trip_in_car",
            "trip_on_train",
            "trip_on_elevated_train",
            "trip_on_monorail",
        ] {
            set_num(lua, k, f64::from(0.0f32));
        }
        self.travel_type.set(TRAVEL_TYPE_NONE);
        let transit = |key: &str, ty: i32| {
            set_num(lua, key, 1.0);
            let sys = ctx().advisor_system();
            let r = sys.get_random().borrow_mut().random_uint32_uniform_raw();
            self.sim.state.set(street_sim_state(r));
            self.travel_type.set(ty);
        };
        if occupant.is_occupant_group(0x4001) {
            set_num(lua, "trip_on_foot", 1.0);
            self.sim.state.set(6);
            self.travel_type.set(0);
            let a = self.automaton().expect("+0x1a0");
            if a.get_behavior() == BEHAVIOR_IDLE {
                set_num(lua, "trip_idle", 1.0);
            }
        } else if occupant.is_occupant_group(0x420b) {
            transit("trip_in_car", 1);
        } else if occupant.is_occupant_group(0x4200) {
            transit("trip_on_bus", 2);
        } else if occupant.is_occupant_group(0x4201) || occupant.is_occupant_group(0x4215) {
            transit("trip_on_train", 3);
        } else if occupant.is_occupant_group(0x422c) || occupant.is_occupant_group(0x422d) {
            transit("trip_on_elevated_train", 7);
        } else if occupant.is_occupant_group(0x422e) || occupant.is_occupant_group(0x422f) {
            transit("trip_on_monorail", 8);
        }
        set_num(lua, "state", f64::from(self.sim.state.get()));
        lua.pop(1);
        self.update_trip_variables();
        let dm = ctx().dispatch_manager();
        let view = dm.get_dispatch_vehicle_view().expect("GetDispatchVehicleView: the original does not test");
        let occ = self.automaton().expect("+0x1a0").as_occupant();
        let h = view.track_occupant(
            occ.as_ref(),
            DispatchVehicleView_TrackerType(TRACKER_TYPE_MY_SIM),
            self.sim.bitmap_id.get().cast_unsigned(),
            None,
        );
        self.sim.put_track_handle(h.cast_signed());
        self.sim.put_balloons_on(true);
        drop(l48);
        true
    }

    /// With an automaton: checks it is a traffic automaton, removes the callback, releases the automaton and clears the state to 0.
    /// If a track handle is held (not -1), untracks it from the dispatch view and resets it to -1.
    /// Sets state to 0 and the attached flag to 0, then returns true.
    pub fn detach_automaton(&self) -> bool {
        if let Some(automaton) = self.automaton() {
            let l24 = ::av_automata::traffic_automata::traffic_class_of(&automaton);
            let target = self.message_target();
            self.automaton().expect("+0x1a0").remove_callback(target.as_ref());
            drop(automaton);
            let old = self.set_automaton(None);
            drop(old);
            self.sim.state.set(0);
            drop(l24);
        }
        if self.sim.track_handle() != -1 {
            let dm = ctx().dispatch_manager();
            let view = dm.get_dispatch_vehicle_view().expect("GetDispatchVehicleView: the original does not test");
            view.untrack_occupant(self.sim.track_handle().cast_unsigned(), false);
            self.sim.put_track_handle(-1);
        }
        self.sim.state.set(0);
        self.sim.put_balloons_on(false);
        true
    }

    /// Does nothing without an automaton. Otherwise it keeps a reference to the automaton and detaches it. If the view's current input control is the tool (ID 0xcc23d564), that control is removed from the view. The automaton is then put back in the stored slot without callback or tracking, and the temporary references are released.
    pub fn hide_location(&self) {
        let Some(automaton) = self.automaton() else { return };
        MyStreetSimInterface::detach_automaton(self);
        let view = crate::advice_apiui::view3d().expect("SL::spView3D: the original does not test");
        let input_control = view.get_current_view_input_control();
        if let Some(c) = input_control.as_ref()
            && c.get_id() == VIEW_INPUT_CONTROL_ID
        {
            view.remove_current_view_input_control(false);
        }
        let current = self.automaton();
        let same = current.as_ref().is_some_and(|v| std::ptr::addr_eq(Rc::as_ptr(v), Rc::as_ptr(&automaton)));
        if !same {
            let old = self.set_automaton(Some(&automaton));
            drop(old);
        }
        drop(input_control);
        drop(automaton);
    }

    /// Does nothing without an automaton. Otherwise re-attaches it, holding a local reference during the call.
    pub fn show_location(&self) {
        let Some(automaton) = self.automaton() else { return };
        self.attach_automaton(Some(&automaton));
        drop(automaton);
    }

    /// Creates the My Street Sim input control and initializes it with this object; if that fails, returns false.
    /// Otherwise sets the control as the 3D view's current input control (mode 2; the result is ignored) and returns true. The local reference to the control is released.
    pub fn create_my_street_sim_tool(&self) -> bool {
        let ctl = MyStreetSimInputControl::new().into_rc();
        let me = self.me.upgrade().map(|m| m as Rc<dyn MyStreetSimInterface>);
        let ok = ctl.init_with(me.as_ref());
        if ok {
            view3d_set_my_street_sim_tool(&ctl);
        }
        drop(ctl);
        ok
    }
}

/// Sets the 3D view's current input control to the tool (mode 2). It does not test the view for null.
fn view3d_set_my_street_sim_tool(ctl: &Rc<MyStreetSimInputControl>) {
    let v = ctx().view3d();
    let c: Rc<dyn ViewInputControlInterface> = ctl.clone();
    v.set_current_view_input_control(Some(&c), View3DWin_ViewInputControlStackOperation(2));
}

/// The message target subobject: its reference counting and the interface lookup forward to the whole object.
pub struct StreetSimTarget {
    sim: Weak<MyStreetSim>,
}

impl Object for StreetSimTarget {
    /// The interface lookup is forwarded to the whole object. `AddRef` and Release belong to the base and have no side effect, so they use the defaults.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.sim.upgrade()?.by_id(iid)
    }
}

impl MessageTarget2Interface for StreetSimTarget {
    /// Non-virtual entry to the message handler. The automaton's callback arrives as a legacy message (type and data 1..3). It is copied into a standard message (the three marked data, without the unknown interface pointer) and handled by `do_message`, as the city situation manager does.
    fn do_message(&mut self, msg: &dyn Message2) -> bool {
        let Some(sim) = self.sim.upgrade() else { return false };
        let m = old_message_to_ref(msg);
        sim.do_message(&m)
    }
}

/// The message server 2 subscriber. The base registers the whole object's target, so messages sent to it are routed to the My Street Sim's handler.
impl framework::message2::MessageTarget2Interface for StreetSimTarget {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match self.sim.upgrade() {
            Some(sim) => sim.do_message(msg),
            None => false,
        }
    }
}

/// The old `framework::message::Message2` (type and data 1..3) as StandardMessage.
pub(crate) fn old_message_to_ref(msg: &dyn Message2) -> MessageRef {
    use framework::message2::Message2 as _;
    let m = framework::message2::StandardMessage::with_type(msg.get_type());
    m.set_data(1, msg.get_data1());
    m.set_data(2, msg.get_data2());
    m.set_data(3, msg.get_data3());
    m
}

/// The concrete face 0x0bf6069f (the C pattern of ARCHITECTURE.md "Type-safe seams").
impl framework::object::InterfaceId for MyStreetSim {
    const IID: u32 = IID_MY_STREET_SIM;
}
framework::role_slot!(MyStreetSim);

impl Object for MyStreetSim {
    // Answers the object's own IID and the My Street Sim interface with this object's subobjects. Other IIDs are delegated to the base's query-interface. The base's `Rc<MySim>` is answered for the `MySim` IID.
    framework::interfaces! { MyStreetSim {
        struct MyStreetSim,
        dyn MyStreetSimInterface,
        struct MySim => |o| o.sim.clone(),
        dyn MySimInterface,
        // the message target: a member whose message handler takes the automaton's callbacks
        dyn framework::message2::MessageTarget2Interface => |o| o
            .target
            .borrow()
            .clone()
            .map(|t| t as Rc<dyn framework::message2::MessageTarget2Interface>),
        dyn Serializable,
        dyn AdvisorInterface,
        dyn Object,
    } }
    // AddRef and Release belong to the base and have no side effect, so they use the defaults.
}

impl Drop for MyStreetSim {
    /// Releases the Lua string, then drops the base (its `Rc`).
    fn drop(&mut self) {
        drop(self.empty_landmark_name.get_mut().take());
    }
}

impl MyStreetSimInterface for MyStreetSim {
    fn attach_automaton(&self, building_automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        MyStreetSim::attach_automaton(self, building_automaton)
    }
    fn detach_automaton(&self) -> bool {
        MyStreetSim::detach_automaton(self)
    }
    fn create_my_street_sim_tool(&self) -> bool {
        MyStreetSim::create_my_street_sim_tool(self)
    }
}

impl Serializable for MyStreetSim {
    fn write(&self, ostream: &dyn OStream) -> bool {
        MyStreetSim::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        MyStreetSim::read(self, istream)
    }
    fn get_gzclsid(&self) -> u32 {
        MyStreetSim::get_gzclsid(self)
    }
}

impl AdvisorInterface for MyStreetSim {
    fn as_my_sim(&self) -> Option<Rc<dyn MySimInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MySimInterface>)
    }
    fn as_my_street_sim(&self) -> Option<Rc<dyn MyStreetSimInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MyStreetSimInterface>)
    }
    fn init(&self, index: i32) -> bool {
        MyStreetSim::init(self, index)
    }
    fn shutdown(&self) -> bool {
        MyStreetSim::shutdown(self)
    }
    fn get_id(&self) -> i32 {
        AdvisorInterface::get_id(&*self.sim)
    }
    fn get_name(&self) -> EngineString {
        AdvisorInterface::get_name(&*self.sim)
    }
    fn set_name(&self, name: &EngineString) {
        AdvisorInterface::set_name(&*self.sim, name);
    }
    fn get_personal_name(&self) -> EngineString {
        AdvisorInterface::get_personal_name(&*self.sim)
    }
    fn set_personal_name(&self, name: &EngineString) {
        AdvisorInterface::set_personal_name(&*self.sim, name);
    }
    fn get_current_advices(&self) -> CurrentAdvices {
        AdvisorInterface::get_current_advices(&*self.sim)
    }
    fn get_current_advices_nonconst(&self) -> CurrentAdvices {
        AdvisorInterface::get_current_advices_nonconst(&*self.sim)
    }
    fn get_advice_by_guid(&self, guid: i32) -> Option<Rc<dyn AdviceInterface>> {
        AdvisorInterface::get_advice_by_guid(&*self.sim, guid)
    }
    fn get_advice_by_session_id(&self, id: i32) -> Option<Rc<dyn AdviceInterface>> {
        AdvisorInterface::get_advice_by_session_id(&*self.sim, id)
    }
    fn simulate(&self, kind: i32) -> bool {
        AdvisorInterface::simulate(&*self.sim, kind)
    }
    fn get_head_anim_count(&self, male: bool) -> usize {
        AdvisorInterface::get_head_anim_count(&*self.sim, male)
    }
    fn set_head_anim(&self, male: bool, index: i32) -> bool {
        AdvisorInterface::set_head_anim(&*self.sim, male, index)
    }
    fn get_head_anim_id(&self, field: i32) -> i32 {
        AdvisorInterface::get_head_anim_id(&*self.sim, field)
    }
    fn push_event(&self, id: i32, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        AdvisorInterface::push_event(&*self.sim, id, subject)
    }
    fn command_would_trigger(&self, command: u32) -> bool {
        AdvisorInterface::command_would_trigger(&*self.sim, command)
    }
    fn retire_advice(&self, advice: Option<&Rc<dyn AdviceInterface>>) -> bool {
        AdvisorInterface::retire_advice(&*self.sim, advice)
    }
}

impl MySimInterface for MyStreetSim {
    fn show_location(&self) {
        MyStreetSim::show_location(self);
    }
    /// The trait's slot for hiding a location returns a bool, so this implementation always returns true.
    fn hide_location(&self) -> bool {
        MyStreetSim::hide_location(self);
        true
    }
    /// Returns the whole object as an advisor, using the derived view at offset 0x10 from the object base.
    fn as_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
        Some(self.me.upgrade()? as Rc<dyn AdvisorInterface>)
    }
    fn move_in(
        &self,
        sim_kind: u8,
        out_name: &mut EngineString,
        is_male: bool,
        sign: u8,
        out_family_name: &mut EngineString,
        money: u32,
        out_given_name: &mut EngineString,
    ) {
        MySimInterface::move_in(&*self.sim, sim_kind, out_name, is_male, sign, out_family_name, money, out_given_name);
    }
    fn find_new_residence(&self) -> bool {
        MySimInterface::find_new_residence(&*self.sim)
    }
    fn change_residence(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        MySimInterface::change_residence(&*self.sim, building_occupant)
    }
    fn test_for_residence(
        &self,
        occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        strict: bool,
        allow_vacant: bool,
    ) -> bool {
        MySimInterface::test_for_residence(&*self.sim, occupant, strict, allow_vacant)
    }
    fn change_job(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        MySimInterface::change_job(&*self.sim, building_occupant)
    }
    fn delete_from_game(&self) -> bool {
        MySimInterface::delete_from_game(&*self.sim)
    }
    fn get_slot(&self) -> i32 {
        MySimInterface::get_slot(&*self.sim)
    }
    fn get_residence(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        MySimInterface::get_residence(&*self.sim)
    }
    fn get_job(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        MySimInterface::get_job(&*self.sim)
    }
    fn set_residence(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        MySimInterface::set_residence(&*self.sim, building_occupant);
    }
    fn get_location(&self, out_location: &mut [f32; 3]) -> bool {
        MySimInterface::get_location(&*self.sim, out_location)
    }
    fn get_vehicle_key(&self) -> PersistResourceKey {
        MySimInterface::get_vehicle_key(&*self.sim)
    }
    fn get_sign(&self) -> i32 {
        MySimInterface::get_sign(&*self.sim)
    }
    fn get_age(&self) -> i32 {
        MySimInterface::get_age(&*self.sim)
    }
    fn is_male(&self) -> bool {
        MySimInterface::is_male(&*self.sim)
    }
    fn get_wealth(&self) -> i32 {
        MySimInterface::get_wealth(&*self.sim)
    }
    fn is_active(&self) -> bool {
        MySimInterface::is_active(&*self.sim)
    }
    fn get_bio(&self) -> EngineString {
        MySimInterface::get_bio(&*self.sim)
    }
    fn get_bitmap_id(&self) -> i32 {
        MySimInterface::get_bitmap_id(&*self.sim)
    }
    fn get_bitmap_file(&self) -> EngineString {
        MySimInterface::get_bitmap_file(&*self.sim)
    }
    fn get_bitmap_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        MySimInterface::get_bitmap_buffer(&*self.sim)
    }
    fn get_home_name(&self) -> EngineString {
        MySimInterface::get_home_name(&*self.sim)
    }
    fn get_job_name(&self) -> EngineString {
        MySimInterface::get_job_name(&*self.sim)
    }
    fn get_job_title(&self) -> EngineString {
        MySimInterface::get_job_title(&*self.sim)
    }
    fn get_eq_as_text(&self, out_string: &mut EngineString) -> bool {
        MySimInterface::get_eq_as_text(&*self.sim, out_string)
    }
    fn get_hq_as_text(&self, out_string: &mut EngineString) -> bool {
        MySimInterface::get_hq_as_text(&*self.sim, out_string)
    }
    fn find(&self) {
        MySimInterface::find(&*self.sim);
    }
    fn show_residence(&self) {
        MySimInterface::show_residence(&*self.sim);
    }
    fn hide_residence(&self) {
        MySimInterface::hide_residence(&*self.sim);
    }
    fn set_pylon_visibility(&self, pylon_visibility: bool) {
        MySimInterface::set_pylon_visibility(&*self.sim, pylon_visibility);
    }
    fn update_residence(&self) {
        MySimInterface::update_residence(&*self.sim);
    }
    fn leave_for_work(&self) {
        MySimInterface::leave_for_work(&*self.sim);
    }
    fn return_home(&self) {
        MySimInterface::return_home(&*self.sim);
    }
    fn announce_move_in(&self) {
        MySimInterface::announce_move_in(&*self.sim);
    }
    fn do_script_command(&self, value: i32) {
        MySimInterface::do_script_command(&*self.sim, value);
    }
    fn do_building_added(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        MySimInterface::do_building_added(&*self.sim, building_occupant);
    }
    fn do_building_changed(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        MySimInterface::do_building_changed(&*self.sim, building_occupant);
    }
    fn do_building_removed(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>, disaster: u32) {
        MySimInterface::do_building_removed(&*self.sim, building_occupant, disaster);
    }
    fn do_fire_added(&self, x: f32, z: f32) {
        MySimInterface::do_fire_added(&*self.sim, x, z);
    }
    fn do_pipe_burst(&self, x: f32, z: f32) {
        MySimInterface::do_pipe_burst(&*self.sim, x, z);
    }
    fn do_tornado(&self, x: f32, z: f32) {
        MySimInterface::do_tornado(&*self.sim, x, z);
    }
    fn do_disaster(&self, disaster_type: u32, x: i32, z: i32) {
        MySimInterface::do_disaster(&*self.sim, disaster_type, x, z);
    }
    fn do_neighbor_connection_removed(&self, x: i32, z: i32) {
        MySimInterface::do_neighbor_connection_removed(&*self.sim, x, z);
    }
    fn distance_to_closest(&self, id: u32) -> i32 {
        MySimInterface::distance_to_closest(&*self.sim, id)
    }
    fn distance_to_closest_special(&self, id: u32) -> u32 {
        MySimInterface::distance_to_closest_special(&*self.sim, id)
    }
    fn local_school_grade(&self, id: u32) -> f32 {
        MySimInterface::local_school_grade(&*self.sim, id)
    }
    fn local_hospital_grade(&self, id: u32) -> f32 {
        MySimInterface::local_hospital_grade(&*self.sim, id)
    }
    fn play_night_sound(&self) {
        MySimInterface::play_night_sound(&*self.sim);
    }
    fn get_current_screen_location_xy(&self, out_x: &mut i32, out_y: &mut i32) -> bool {
        MySimInterface::get_current_screen_location_xy(&*self.sim, out_x, out_y)
    }
    fn get_job_title_for_building(
        &self,
        building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        out_string: &mut EngineString,
    ) {
        MySimInterface::get_job_title_for_building(&*self.sim, building_occupant, out_string);
    }
    fn request_to_play_sound(&self) -> bool {
        MySimInterface::request_to_play_sound(&*self.sim)
    }
    fn set_car(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        MySimInterface::set_car(&*self.sim, res_exemplar)
    }
    fn set_pedestrian(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        MySimInterface::set_pedestrian(&*self.sim, res_exemplar)
    }
    fn get_model_button_bitmap_id(&self, include_flag: bool) -> i32 {
        MySimInterface::get_model_button_bitmap_id(&*self.sim, include_flag)
    }
    fn get_next_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySimInterface::get_next_balloon_advice(&*self.sim)
    }
    fn get_next_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySimInterface::get_next_balloon_event_advice(&*self.sim)
    }
    fn get_current_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySimInterface::get_current_balloon_advice(&*self.sim)
    }
    fn get_current_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySimInterface::get_current_balloon_event_advice(&*self.sim)
    }
    fn can_u_drive_it(&self) -> bool {
        MySimInterface::can_u_drive_it(&*self.sim)
    }
    fn enter_u_drive_it(&self) -> bool {
        MySimInterface::enter_u_drive_it(&*self.sim)
    }
    fn exit_u_drive_it(&self) -> bool {
        MySimInterface::exit_u_drive_it(&*self.sim)
    }
    fn create_dispatch_tool(&self) -> bool {
        MySimInterface::create_dispatch_tool(&*self.sim)
    }
    fn activate_lua_context(&self) -> bool {
        MySimInterface::activate_lua_context(&*self.sim)
    }
}

#[cfg(test)]
mod tests_census;

#[cfg(test)]
mod tests_basic;
