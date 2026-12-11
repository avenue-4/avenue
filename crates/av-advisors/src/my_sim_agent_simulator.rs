//! Simulator that tracks the six "my sims": slots 0..4 hold the sims, and slot 5 holds the sim whose `GetID` is 30.
//! Also holds the type of the last disaster, the cached city, the message server, and the panel's active sim (-1 when none). Some fields are zeroed on construction but never read.
//! Reference counting is handled by the `Rc`s in the vector. Calls into a sim clone its `Rc` first, because the sim may call back into this object.
//! The `Do*` functions return `()` because they have no meaningful result.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;
use framework::message2::{
    MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, Subscriptions, TargetRef,
};
use framework::{match_msg, subscriptions};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

/// Class ID of the sim-agent simulator component.
pub const CLSID_MY_SIM_AGENT_SIMULATOR: u32 = 0x29e3_7dec;
/// Interface ID of the `MessageTarget2Interface` face.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// The sim vector always has six slots.
pub const SIM_SLOTS: usize = 6;
/// `GetID()` of the advisor that goes to entry 5 (Init: `v10 == 30`).
pub const STREET_SIM_ADVISOR_ID: i32 = 30;

/// Messages that Init registers on spMS2 (in this order) and `DoMessage` handles.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_CHANGED: u32 = <msg::OccupantChanged as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_UPDATE_RESIDENCE_A: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_UPDATE_RESIDENCE_B: u32 = <msg::ViewRotated as MessageId>::ID;
pub const MSG_HOUR_CHANGE: u32 = <msg::HourChanged as MessageId>::ID;
pub const MSG_MY_SIM_SCRIPT_COMMAND: u32 = <msg::AdvisorCommand as MessageId>::ID;
pub const MSG_DISASTER_STARTED: u32 = <msg::DisasterBegun as MessageId>::ID;
pub const MSG_PIPE_BURST: u32 = <msg::PipeBurst as MessageId>::ID;
pub const MSG_TORNADO: u32 = <msg::Tornado as MessageId>::ID;
pub const MSG_NEIGHBOR_CONNECTION_REMOVED: u32 = <msg::ConnectionDeleted as MessageId>::ID;
pub const REGISTERED_MESSAGES: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantChanged,
    msg::OccupantRemoved,
    msg::ViewChanged,
    msg::ViewRotated,
    msg::HourChanged,
    msg::AdvisorCommand,
    msg::DisasterBegun,
    msg::PipeBurst,
    msg::Tornado,
    msg::ConnectionDeleted,
];
/// The cheat (Init does not register it), with `GetData1` 0xeb6f3c97.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
pub const CHEAT_MY_SIM: u32 = 0xeb6f_3c97;
/// Messages the cheat posts (MessagePost(msg, false)): "print" without data; "newjob", "newhouse"
/// and "dispatch" with SetData1(AtoUint32HexA(value of the switch)).
pub const MSG_CHEAT_PRINT: u32 = <msg::CheatPrint as MessageId>::ID;
pub const MSG_CHEAT_NEW_JOB: u32 = <msg::CheatNewJob as MessageId>::ID;
pub const MSG_CHEAT_NEW_HOUSE: u32 = <msg::CheatNewHouse as MessageId>::ID;
pub const MSG_CHEAT_DISPATCH: u32 = <msg::CheatDispatch as MessageId>::ID;
/// `GetData3` of the 0x99ef114x: building / fire occupant type.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
pub const OCCUPANT_TYPE_FIRE: u32 = 0x69d2_5c5f;
/// `DoBuildingRemoved`: with reason 4 and a disaster ongoing, the disaster type goes along.
pub const REMOVE_REASON_DISASTER: u32 = 4;

/// SysServPtr<GameDataRegistryInterface, 0xebe0e860, 0xe898ed03>: `GetSystemService(0xebe0e860,
/// 0xe898ed03)`; None is the null framework / unknown service path.
fn game_data_registry() -> Option<Rc<dyn GameDataRegistryInterface>> {
    ctx().try_game_data_registry()
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn thin<T: ?Sized>(p: Option<&Rc<T>>) -> *const () {
    p.map_or(std::ptr::null(), |r| Rc::as_ptr(r).cast::<()>())
}

fn variant_sint32(v: i32) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_sint32(v).into_rc()
}

fn variant_unknown(v: Option<Rc<dyn Object>>) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_unknown(v).into_rc()
}

/// Command-line parser used for cheat commands. It checks whether a switch is present, with or without a value.
struct CheatCmdLine(framework::cmdline::CmdLine);

impl CheatCmdLine {
    /// Builds the parser from the raw command-line text.
    fn new(s: &str) -> Self {
        CheatCmdLine(framework::cmdline::CmdLine::from_command_line(s))
    }
    framework::delegate! { to self.0;
        fn is_switch_present_value(&self, key: &str, value: &mut String, strip_quotes: bool) -> bool;
        fn is_switch_present(&self, key: &str) -> bool;
    }
}

pub struct MySimAgentSimulator {
    me: Weak<Self>,
    /// Whether Init has already run.
    initialized: Cell<bool>,
    /// Reference count.
    ref_count: framework::refcount::RefCount,
    /// The 6 sims, as a list of shared references to `MySimInterface` objects.
    sims: RefCell<Vec<Option<Rc<dyn MySimInterface>>>>,
    /// Type of the last disaster, taken from the data of the `DoDisasterStarted` message.
    disaster_type: Cell<u32>,
    /// The city, shared with the simulator, taken from `SL::spCity` when Init runs.
    city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server, shared with the simulator, taken from `SL::spMS2` when Init runs.
    ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// Index of the panel's sim (set by `SetActiveUIPanelSim`), -1 for none.
    active_ui_panel_sim: Cell<i32>,
}

impl MySimAgentSimulator {
    /// Starts with all fields zeroed, the panel's active sim set to -1 (none), and the vector resized to six empty slots.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|w| Self {
            me: w.clone(),
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            sims: RefCell::new(vec![None; SIM_SLOTS]),
            disaster_type: Cell::new(0),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            active_ui_panel_sim: Cell::new(-1),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4MySimAgentSimulator outside the Rc") as TargetRef
    }

    fn unknown(&self) -> Rc<dyn Object> {
        self.me.upgrade().expect("cSC4MySimAgentSimulator outside the Rc") as Rc<dyn Object>
    }

    fn sim(&self, i: usize) -> Option<Rc<dyn MySimInterface>> {
        self.sims.borrow()[i].clone()
    }

    fn city(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("this+0x48 (cISC4City) null: the original does not test")
    }

    /// Installs a sim at entry `i` of the `sims` list (what Init does with the advisors).
    pub fn set_sim(&self, i: usize, s: Option<Rc<dyn MySimInterface>>) {
        self.sims.borrow_mut()[i] = s;
    }

    /// Copy of the `sims` list.
    pub fn sims(&self) -> Vec<Option<Rc<dyn MySimInterface>>> {
        self.sims.borrow().clone()
    }

    /// Type of the ongoing disaster.
    pub fn disaster_type(&self) -> u32 {
        self.disaster_type.get()
    }

    /// Installs the city. Init takes it from `SL::spCity` if it is null.
    pub fn set_city(&self, c: Option<Rc<dyn CityInterface>>) {
        *self.city.borrow_mut() = c;
    }

    /// Command handler that finds a sim by index. The context of the entry for `key` must be this simulator, and the index is read from the entry's first parameter as a signed 32-bit value.
    /// If the index is in range, the sim is written to output parameter 1 as a variant. Returns true if a sim was found.
    pub fn s_get_sim(
        key: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        let ctx = reg.get_entry_context(reg.get_entry_id_value(key));
        let sim = if ctx.is_null() {
            None
        } else {
            // SAFETY: the context is the `this` that Init passed to AddValue; Shutdown removes the entry.
            let me = unsafe { &*(ctx as *const MySimAgentSimulator) };
            let input = input.expect("input cIGZCommandParameterSet null (the original does not test)");
            match input.get_parameter(input.get_first_parameter_id()) {
                None => None,
                Some(p) => {
                    let i = p.get_val_sint32_2();
                    let sims = me.sims.borrow();
                    // A negative index is rejected before the unsigned length comparison.
                    if i >= 0 && sims.len() > i.wrap::<usize>() { sims[i.wrap::<usize>()].clone() } else { None }
                }
            }
        };
        let v = variant_unknown(sim.clone().map(|s| s as Rc<dyn Object>));
        output.expect("output cIGZCommandParameterSet null (the original does not test)").set_parameter(1, &*v);
        sim.is_some()
    }

    /// Command handler that returns the number of sim slots (always six after construction), or 0 without a context.
    /// Writes the count to output parameter 1 and returns true if it is positive.
    pub fn s_get_sim_count(
        key: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        let ctx = reg.get_entry_context(reg.get_entry_id_value(key));
        let n = if ctx.is_null() {
            0
        } else {
            // SAFETY: as in s_get_sim.
            let me = unsafe { &*(ctx as *const MySimAgentSimulator) };
            me.sims.borrow().len().trunc::<i32>()
        };
        let v = variant_sint32(n);
        output.expect("output cIGZCommandParameterSet null (the original does not test)").set_parameter(1, &*v);
        n > 0
    }

    fn init_impl(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        if self.city.borrow().is_none()
            && let Some(c) = av_iface::prelude::ctx().try_city()
        {
            *self.city.borrow_mut() = Some(c);
        }
        let city = self.city();
        let advisor_system = city.get_advisor_system();
        if let Some(asys) = advisor_system.as_ref() {
            // The advisors in key order; those that answer MySimInterface go into entries
            // 0, 1, 2... and the one with GetID 30 into 5. Unlike the original game, the limit is tested
            // here: an out-of-range index panics, instead of writing outside the list.
            let mut next = 0usize;
            for (_, adv) in asys.get_advisors() {
                let Some(s) = adv.as_my_sim() else { continue };
                if adv.get_id() == STREET_SIM_ADVISOR_ID {
                    self.sims.borrow_mut()[5] = Some(s);
                } else {
                    let i = next;
                    next += 1;
                    self.sims.borrow_mut()[i] = Some(s);
                }
            }
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let t = self.target();
            REGISTERED_MESSAGES.add(&*ms2, &t);
        }
        let me = self.unknown();
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_my_sim_agent_simulator(
            Self::s_get_sim as *mut c_void,
            "get_sim",
            Self::s_get_sim,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_my_sim_agent_simulator(
            Self::s_get_sim_count as *mut c_void,
            "get_count",
            Self::s_get_sim_count,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        drop(advisor_system);
        true
    }

    fn shutdown_impl(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        if let Some(reg) = game_data_registry() {
            // Removes this object's child entry from the registry, then releases it.
            let me = self.unknown();
            reg.remove_child_entry(Some(&me));
        }
        self.initialized.set(false);
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            let t = self.target();
            REGISTERED_MESSAGES.remove(&*ms2, &t);
            self.ms2.borrow_mut().take();
        }
        self.city.borrow_mut().take();
        for i in 0..SIM_SLOTS {
            let old = self.sims.borrow_mut()[i].take();
            drop(old);
        }
        true
    }

    /// Casts the occupant to a building occupant and forwards it to sims 0..4 via `DoBuildingAdded`, if the cast succeeds.
    pub fn do_building_added(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        let occ = occ.expect("cISC4Occupant null (the original does not test)");
        let Some(bo) = occ.as_building_occupant() else { return };
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_building_added(Some(&bo));
            }
        }
    }

    /// Takes the occupant's position and passes its x and z to the fire handler of sims 0..4.
    pub fn do_fire_added(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        let occ = occ.expect("cISC4Occupant null (the original does not test)");
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_fire_added(pos[0], pos[2]);
            }
        }
    }

    /// Like `do_building_added`, but forwards a building-changed notification.
    pub fn do_building_changed(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        let occ = occ.expect("cISC4Occupant null (the original does not test)");
        let Some(bo) = occ.as_building_occupant() else { return };
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_building_changed(Some(&bo));
            }
        }
    }

    /// Casts the occupant to a building occupant and forwards it to sims 0..4 with a type.
    /// The type is the last disaster's type when the reason is 4 and a disaster is ongoing in the city's disaster layer. Otherwise it is 0.
    pub fn do_building_removed(&self, occ: Option<&Rc<dyn OccupantInterface>>, reason: u32) {
        let disaster = if reason == REMOVE_REASON_DISASTER {
            let layer = self.city().get_disaster_layer().expect("GetDisasterLayer null (the original does not test)");
            if layer.is_a_disaster_ongoing() { self.disaster_type.get() } else { 0 }
        } else {
            0
        };
        let occ = occ.expect("cISC4Occupant null (the original does not test)");
        let Some(bo) = occ.as_building_occupant() else { return };
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_building_removed(Some(&bo), disaster);
            }
        }
    }

    /// At hour 8 each sim leaves for work, at hour 17 returns home, and at hour 22 plays the night sound. Applies to sims 0..4.
    pub fn do_hour_change(&self, hour: u32) {
        if !matches!(hour, 8 | 17 | 22) {
            return;
        }
        for i in 0..5 {
            let Some(s) = self.sim(i) else { continue };
            match hour {
                8 => s.leave_for_work(),
                22 => s.play_night_sound(),
                _ => s.return_home(),
            }
        }
    }

    /// Reads data 2, 3 and 4 of the message. Data 4 is stored as the last disaster type, and data 2 and 3 are passed along with it to sims 0..4 via `DoDisaster`.
    pub fn do_disaster_started(&self, msg: &MessageRef) {
        let d2 = msg.get_data(2).trunc::<i32>();
        let d3 = msg.get_data(3).trunc::<i32>();
        self.disaster_type.set(msg.get_data(4).trunc::<u32>());
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_disaster(self.disaster_type.get(), d2, d3);
            }
        }
    }

    /// Converts the cell coordinates to a position using the city's cell-center mapping, then passes the result to sims 0..4 for pipe-burst handling.
    pub fn do_pipe_burst(&self, x: i32, z: i32) {
        let (mut fx, mut fz) = (0f32, 0f32);
        self.city().cell_center_to_position(x, z, &mut fx, &mut fz);
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_pipe_burst(fx, fz);
            }
        }
    }

    /// Like `do_pipe_burst`, but forwards to tornado handling.
    pub fn do_tornado(&self, x: i32, z: i32) {
        let (mut fx, mut fz) = (0f32, 0f32);
        self.city().cell_center_to_position(x, z, &mut fx, &mut fz);
        for i in 0..5 {
            if let Some(s) = self.sim(i) {
                s.do_tornado(fx, fz);
            }
        }
    }

    /// Parses the message's string as a command line. `print` posts the print message type.
    /// `newjob`, `newhouse` and `dispatch` post their message type with data 1 set from the value parsed as hex.
    /// `dispatch` checks for a switch without a value and reuses the value left from the previous commands.
    fn do_cheat(&self, msg: &MessageRef) {
        let text = msg.get_string().unwrap_or_default();
        let cmd = CheatCmdLine::new(&text);
        let mut value = String::new();
        let hex = |v: &str| av_win::controls::grid::script::ato_uint32_hex_a(v.as_bytes());
        let ms2 = || sl_ms2().expect("SL::spMS2 null (the original does not test)");
        if cmd.is_switch_present_value("print", &mut value, true) {
            ms2().post(&msg::CheatPrint {}, false);
        } else if cmd.is_switch_present_value("newjob", &mut value, true) {
            ms2().post(&msg::CheatNewJob { value: hex(&value) }, false);
        } else if cmd.is_switch_present_value("newhouse", &mut value, true) {
            ms2().post(&msg::CheatNewHouse { value: hex(&value) }, false);
        } else if cmd.is_switch_present("dispatch") {
            ms2().post(&msg::CheatDispatch { value: hex(&value) }, false);
        }
    }

    /// Whether one of the sims the occupant notifications are forwarded to (slots 0..4) has moved in.
    fn any_forwarded_sim_active(&self) -> bool {
        self.sims.borrow().iter().take(5).flatten().any(|s| s.is_active())
    }

    /// Always returns true. Message 0x99ef1142 also falls through to the 0x99ef1145 case, so an inserted building also gets building-changed handling.
    fn do_message_impl(&self, msg: &MessageRef) -> bool {
        // Occupant notifications only end up in the occupant handlers of sims 0..4, and a sim that has not moved
        // in returns from each of them at once; the steps before the hand-over only read the occupant. With no
        // active sim they are therefore dropped before their data is read: every occupant event of the city
        // reaches this simulator.
        let t = msg.get_type();
        if !framework::clock::deterministic()
            && (t == MSG_OCCUPANT_INSERTED || t == MSG_OCCUPANT_CHANGED || t == MSG_OCCUPANT_REMOVED)
            && !self.any_forwarded_sim_active()
        {
            return true;
        }
        match_msg!(msg {
            msg::OccupantRemoved(d) => {
                if d.occupant_type == OCCUPANT_TYPE_BUILDING {
                    self.do_building_removed(d.occupant.as_ref(), d.data);
                }
                return true;
            }
            msg::PipeBurst(d) => {
                self.do_pipe_burst(d.x, d.z);
                return true;
            }
            msg::ViewChanged(_) | msg::ViewRotated(_) => {
                for i in 0..5 {
                    if let Some(s) = self.sim(i) {
                        s.update_residence();
                    }
                }
                return true;
            }
            msg::HourChanged(d) => {
                self.do_hour_change(d.hour);
                return true;
            }
            msg::AdvisorCommand(d) => {
                let unk = d.advisor.expect("GetIGZUnknown is null (the original does not test it)");
                if let Some(s) = unk.as_my_sim() {
                    s.do_script_command(msg.get_data(1).trunc::<i32>());
                }
                return true;
            }
            msg::DisasterBegun(_) => {
                self.do_disaster_started(msg);
                return true;
            }
            msg::Tornado(_) => {
                self.do_tornado(msg.get_data(2).trunc::<i32>(), msg.get_data(3).trunc::<i32>());
                return true;
            }
            msg::OccupantInserted(d) => {
                if d.occupant_type == OCCUPANT_TYPE_FIRE {
                    self.do_fire_added(d.occupant.as_ref());
                } else if d.occupant_type == OCCUPANT_TYPE_BUILDING {
                    self.do_building_added(d.occupant.as_ref());
                }
                // An inserted occupant also gets the occupant-changed handling below.
            }
            msg::ConnectionDeleted(d) => {
                for i in 0..5 {
                    if let Some(s) = self.sim(i) {
                        s.do_neighbor_connection_removed(d.x, d.z);
                    }
                }
                return true;
            }
            msg::Cheat(d) => {
                if d.cheat_id == CHEAT_MY_SIM {
                    self.do_cheat(msg);
                }
                return true;
            }
            msg::OccupantChanged(_) => {}
            _ => return true,
        });
        if msg.get_data(3).trunc::<u32>() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        let occ = <msg::OccupantChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().occupant;
        // Reads data 4 of the message but ignores the result.
        let _ = msg.get_data(4);
        self.do_building_changed(occ.as_ref());
        true
    }
}

impl Drop for MySimAgentSimulator {
    /// Releases the cached city and message server references, then drops the sim vector.
    fn drop(&mut self) {
        self.ms2.get_mut().take();
        self.city.get_mut().take();
        self.sims.get_mut().clear();
    }
}

impl Object for MySimAgentSimulator {
    // Resolves interface IDs to the matching face: serializable, message target, simulator, or unknown.
    // Releasing while the count is 2 or more just decrements it. Releasing the last reference shuts the object down and frees it.
    framework::interfaces! { MySimAgentSimulator [ref_count signed => MySimAgentSimulator::shutdown_impl] {
        dyn MySimAgentSimulatorInterface,
        dyn Serializable,
        dyn Object,
        dyn framework::message2::MessageTarget2Interface,
    } }
}

impl Serializable for MySimAgentSimulator {
    /// Serialises the object by writing version 1 as a 16-bit value. Succeeds if the stream reports no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        !s.get_error()
    }
    /// Reads a 16-bit version, and only version 1 is accepted. Succeeds if the stream reports no error.
    /// The version starts at 0, so a failed read leaves it at 0 and is rejected rather than read as garbage.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v != 1 {
            return false;
        }
        !s.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID of this simulator.
        return CLSID_MY_SIM_AGENT_SIMULATOR
    }
}

impl MessageTarget2Interface for MySimAgentSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl MySimAgentSimulatorInterface for MySimAgentSimulator {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Clears `out`, then fills it with the active sims from slots 0..4. Returns true if any were added.
    fn get_active_my_sims(&self, out: &mut Vec<Rc<dyn MySimInterface>>) -> bool {
        while let Some(old) = out.pop() {
            drop(old);
        }
        let mut none = true;
        for i in 0..5 {
            if let Some(s) = self.sim(i)
                && s.is_active()
            {
                out.push(s);
                none = false;
            }
        }
        !none
    }
    /// Gives the first inactive sim in slots 0..4 the move-in request, with the last argument moved to the front.
    fn move_in(
        &self,
        out_name: &mut EngineString,
        is_male: bool,
        sign: u8,
        out_surname: &mut EngineString,
        id: u32,
        out_title: &mut EngineString,
        kind: u8,
    ) {
        for i in 0..5 {
            if let Some(s) = self.sim(i)
                && !s.is_active()
            {
                s.move_in(kind, out_name, is_male, sign, out_surname, id, out_title);
                return;
            }
        }
    }
    /// For each of the six slots, the residence and location are shown when `sim` is None or is that slot's sim, and hidden otherwise. Pylon visibility follows the same choice.
    fn track_location(&self, sim: Option<&Rc<dyn MySimInterface>>) {
        let target = thin(sim);
        for i in 0..SIM_SLOTS {
            let Some(s) = self.sim(i) else { continue };
            let show = sim.is_none() || thin(Some(&s)) == target;
            if show {
                s.show_residence();
                s.show_location();
            } else {
                s.hide_residence();
                s.hide_location();
            }
            s.set_pylon_visibility(show);
        }
    }
    /// Hides the residence and location markers for all six slots and turns the pylons off.
    fn hide_location(&self) {
        for i in 0..SIM_SLOTS {
            if let Some(s) = self.sim(i) {
                s.hide_residence();
                s.hide_location();
                s.set_pylon_visibility(false);
            }
        }
    }
    /// Returns the first sim in slots 0..4 whose residence is this building. A null building matches sims with no residence.
    fn my_sim_lives_here(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> Option<Rc<dyn MySimInterface>> {
        let target = thin(b);
        for i in 0..5 {
            if let Some(s) = self.sim(i)
                && thin(s.get_residence().as_ref()) == target
            {
                return Some(s);
            }
        }
        None
    }
    /// Cancels a pending move-in by forwarding the request to the sim's view-input cancel.
    fn cancel_move_in(&self) {
        crate::my_sim::MySim::cancel_view_input();
    }
    /// Sets the active UI panel to the first of the four panel slots whose stored slot byte equals `slot`.
    /// If no slot matches, the active panel index is set to -1.
    fn set_active_ui_panel_sim(&self, slot: i32) {
        let mut found = -1;
        for i in 0..5 {
            if let Some(s) = self.sim(i)
                && i32::from(s.get_slot().trunc::<u8>()) == slot
            {
                found = i.trunc::<i32>();
                break;
            }
        }
        self.active_ui_panel_sim.set(found);
    }
    /// Returns the active UI panel sim and writes its index to `out`.
    /// If the active index is negative or outside the vector, returns `None` and leaves `out` unchanged.
    fn get_active_ui_panel_sim(&self, out: &mut i32) -> Option<Rc<dyn MySimInterface>> {
        let i = self.active_ui_panel_sim.get();
        let sims = self.sims.borrow();
        if i < 0 || sims.len() <= i.wrap::<usize>() {
            return None;
        }
        *out = i;
        sims[i.wrap::<usize>()].clone()
    }
}

#[cfg(test)]
mod tests_occupant_messages;
