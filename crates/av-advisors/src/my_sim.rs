//! Occupant filter that finds buildings ready for a My Sim to live or work in, plus the module constants.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
#[cfg(test)]
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;

/// One hundred percent is `1.0f` (bit pattern 0x3f800000); zero percent is `0`.
pub const K_PERCENTAGE_ONE_HUNDRED: f32 = 1.0;
pub const K_PERCENTAGE_ZERO: f32 = 0.0;
/// Default car exemplar key, as a type/group/instance triple: {0x6534284a, 0x096e6739, 0x10e70000}.
pub const K_DEFAULT_CAR_EXEMPLAR_KEY: [u32; 3] = [0x6534284a, 0x096e6739, 0x10e70000];
/// Default pedestrian exemplar key: `[0x6534284a, 0xc96e6806, 0xac0c8dad]`.
pub const K_DEFAULT_PED_EXEMPLAR_KEY: [u32; 3] = [0x6534284a, 0xc96e6806, 0xac0c8dad];
/// The occupant type value that identifies buildings: `0x278128a0`.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;

thread_local! {
    /// The shared view input control handle starts out empty and its destructor runs at exit.
    /// The other constants of this module (`k_zero`, `k_one`, colours) live in av_scene3d and are not repeated here.
    pub static MSP_VIEW_INPUT_CONTROL: RefCell<Option<Rc<dyn ViewInputControlInterface>>> = const { RefCell::new(None) };
}

/// The global initialiser clears the view input control handle; the constants above are `const` here.
pub fn global_init_my_sim() {
    MSP_VIEW_INPUT_CONTROL.with(|m| *m.borrow_mut() = None);
}

/// Filter that accepts only buildings, with an optional flag that also requires profile 1.
/// It wraps the base occupant filter, which holds the serializable interface and refcount.
/// The methods it does not override (the interface lookup and the reference count, `IsOccupantTypeIncluded`, `IsPropertyHolderIncluded`, Write, Read, `GetCLSID`) forward to `::av_lib::occupant_filter::OccupantFilter`.
pub struct MySimBuildingFilter {
    /// The occupant filter this struct extends, which is reference counted.
    pub base: ::av_lib::occupant_filter::OccupantFilter,
    /// Read in `IsOccupantIncluded`; written by the owner, outside this card.
    pub only_profile_1: Cell<bool>,
}

impl MySimBuildingFilter {
    pub fn new(f14: bool) -> Rc<MySimBuildingFilter> {
        Rc::new(MySimBuildingFilter {
            base: ::av_lib::occupant_filter::OccupantFilter::new(),
            only_profile_1: Cell::new(f14),
        })
    }

    /// Accepts an occupant only if it is a building: its type must be the building type and it must expose the building interface.
    /// If the building has a lot, the lot's condition must be 3 or lower.
    /// The completion percentage must be at least `1.0`; a NaN value fails this check.
    /// The building profile is always fetched, and when the profile-1 flag is set its `purpose` field must be 1.
    /// The building reference is released afterwards.
    pub fn is_occupant_included_impl(&self, occ: &dyn OccupantInterface) -> bool {
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return false;
        }
        let Some(b) = occ.as_building_occupant() else {
            return false;
        };
        let lm = ctx().lot_manager();
        let as_occ = b.as_occupant();
        if let Some(lot) = lm.get_occupant_lot(Some(&as_occ))
            && (lot.get_condition().0.trunc::<u8>()) > 3
        {
            return false;
        }
        let pct = b.get_completion_percent().0;
        if !(pct >= K_PERCENTAGE_ONE_HUNDRED) {
            return false;
        }
        let profile = b.get_building_profile();
        // The profile's first field (`purpose`) must equal 1.
        !(self.only_profile_1.get() && profile.purpose != 1)
    }

    /// Nothing extra to clean up; the default drop handles it.
    pub fn destroy(self) {}
}

impl Object for MySimBuildingFilter {
    // Interface lookup answers the serializable, unknown and occupant-filter interfaces.
    // Reference counting has no side effect here.
    framework::interfaces! { MySimBuildingFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for MySimBuildingFilter {
    /// The occupant is dereferenced without a null check.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.is_occupant_included_impl(&**occupant.expect("cISC4Occupant* null (the original crashes)"))
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

impl Serializable for MySimBuildingFilter {
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

/// Class identifier for the My Sim advice.
pub const CLSID_MY_SIM_ADVICE: u32 = 0x6a93_35de;

/// MySimAdvice (sizeof 0x140): Advice with its own `DoLink` (card R3-O2-07).
pub struct MySimAdvice {
    pub advice: crate::advice::Advice,
}

impl MySimAdvice {
    pub const CLASS_ID: u32 = CLSID_MY_SIM_ADVICE;

    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &std::rc::Weak<Self>| {
            let v: std::rc::Weak<dyn crate::advice::AdviceVirt> = me.clone();
            Self { advice: crate::advice::Advice::with_vthis(v) }
        })
    }

    /// Initialisation is inherited from the base advice; not overridden here.
    pub fn init(&self, index: i32) -> bool {
        self.advice.init(index)
    }

    /// Trigger lookup is inherited from the base advice; not overridden here.
    pub fn get_trigger(&self) -> bool {
        self.advice.get_trigger()
    }

    /// Text update is inherited from the base advice; not overridden here.
    pub fn update_text(&self) -> bool {
        self.advice.vt().refresh_text()
    }

    /// Looks up the city's advisor system and the advisor for this advice's id.
    /// If the advisor exists, its Lua-context activation entry (`advisor_slot_2d8`) is called, then the base link runs.
    pub fn do_link(&self, s: &EngineString) -> bool {
        let city = ctx().city();
        let sys = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
        let id = self.advice.vt().get_advisor_id();
        let advisor = sys.get_advisor(id);
        advisor_slot_2d8(advisor);
        self.advice.do_link(s)
    }
}

/// Calls the advisor's Lua-context activation through the My Sim interface, which both advisor classes that serve this advice provide.
/// If the advisor is absent this panics via `expect` rather than calling into a missing object.
fn advisor_slot_2d8(advisor: Option<Rc<dyn AdvisorInterface>>) {
    let advisor = advisor.expect("GetAdvisor: the original calls slot +0x2d8 without testing");
    let sim = advisor.as_my_sim().expect("slot +0x2d8: the advisor of cSC4MySimAdvice is a cSC4MySim");
    sim.activate_lua_context();
}

crate::my_sim_balloon_advice::forward_sc4_advice!(MySimAdvice, advice);

/// Interface lookup and reference counting are inherited from the base advice.
/// The count has no side effect and uses the Object defaults.
impl Object for MySimAdvice {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.advice.base_face(iid)
    }
    // the base subobject answers through `vthis`, so the `&self` form needs no `Rc`
}

// Destruction runs the base advice cleanup, then drops the members.

// ---------------------------------------------------------------------------------------------
// Differences from the original game in this part:
// - Unlike the original game, the string fields are `Option<EngineString>`: the trait getters return a copy; an absent value returns an empty string.
// - Unlike the original game, the timers are `Box<dyn TimerStream>`: the concrete timer is not in the framework and av_advisors does not depend on avenue, so whoever builds the struct (the
//   constructor) injects it.
// - Unlike the original game, the My Sim dispatch object still has no struct and is held as `Rc<dyn Any>`.
// - Unlike the original game, the user data pushed to Lua by the Set* functions is a leaked `Box<Rc<...>>`; whoever reads it reverses this (`user_data_subject`).
// ---------------------------------------------------------------------------------------------

use std::collections::{BTreeMap, VecDeque};

use ::av_lib::load_save_help::TimerStream;
use framework::message2::{
    Message2, MessageRef, MessageServer2Ext, MessageServer2Interface, StandardMessage, Subscriptions,
};
use framework::{match_msg, subscriptions};

use crate::advisor::Advisor;
use crate::my_sim_balloon_ui::MySimBalloonWinProc;

/// The interface identifier that returns the whole object.
pub const IID_MY_SIM: u32 = 0x8bc0_1ffe;
/// Class identifier for the My Sim object.
pub const CLSID_MY_SIM: u32 = 0x4a1d_bbbf;
/// Class and interface identifiers for the advice subject's class object.
pub const CLSID_ADVICE_SUBJECT: u32 = 0x6a26_d049;
/// String group id for My Sim names and job titles.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MY_SIM_STRING_GROUP: u32 = (-366797162i32) as u32;
/// Colour type (8) used when the bitmap buffer loads from file.
pub const MY_SIM_BITMAP_FILE_COLOR_TYPE: i32 = 8;
/// Font style id for the residence balloon text.
pub const RESIDENCE_CALLOUT_TEXT_FONT: u32 = 0xa85f_1a83;
/// The background of the `ShowResidence` balloon (`0x46a006b0856ddbac`, instance 339829136).
pub const RESIDENCE_CALLOUT_BG_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: 0x1441_7990 };
/// Index of the boolean render property that Find reads (37).
pub const FIND_RENDER_PROPERTY_BOOL: u32 = 37;
/// Zoom level that Find sets (4.0).
pub const FIND_ZOOM: f32 = 4.0;
/// String id for the title of the Find out-of-town job dialog.
pub const FIND_DIALOG_TITLE: u32 = 0x2a78_77e7;
pub const FIND_DIALOG_TEXT: u32 = 0x0a78_77f2;
/// Jobless title ids for wealth levels 1 to 3.
pub const K_JOBLESS_TITLE_BY_WEALTH: [u32; 3] = [0x8a53_8a68, 0x8a53_8a69, 0x8a53_8a70];
/// Event id raised when a building is added.
pub const EVENT_BUILDING_ADDED: i32 = -900822650;
/// Message type sent when My Sims change.
pub const MSG_MY_SIMS_CHANGED: u32 = <msg::SimsChanged as MessageId>::ID;

/// Lua keys used by the tuning initialisation.
pub const K_BALLOON_FADE_DURATION: &str = "MYSIM_BALLOON_FADE_DURATION";
pub const K_BALLOON_SHOWN_DURATION: &str = "MYSIM_BALLOON_SHOWN_DURATION";
pub const K_BALLOON_HIDDEN_DURATION: &str = "MYSIM_BALLOON_HIDDEN_DURATION";
pub const K_TRIP_MIN_TIME_AT_LOCATION: &str = "MYSIM_TRIP_MIN_TIME_AT_LOCATION";
pub const K_TRIP_MIN_TIME_AT_SWITCH: &str = "MYSIM_TRIP_MIN_TIME_AT_TRANSIT_SWITCH";
pub const K_TRIP_MIN_TIME_IDLING: &str = "MYSIM_TRIP_MIN_TIME_IDLE";
pub const K_TRIP_MIN_LOCAL_AREA_SIZE: &str = "MYSIM_TRIP_LOCAL_AREA_SIZE";
pub const K_TRIP_DESTINATION_PROXIMITY_MIN: &str = "MYSIM_TRIP_DESTINATION_PROXIMITY_MIN";
pub const K_TRIP_DESTINATION_APPROACH_DISTANCE: &str = "MYSIM_TRIP_APPROACH_DISTANCE";
pub const K_TRIP_DEFAULT_CAR_MODEL_INSTANCE_ID: &str = "MYSIM_TRIP_DEFAULT_CAR_MODEL";

/// Null key.
const ZERO_KEY: PersistResourceKey = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };

/// Copy of an EngineString (the type is not Clone).
fn dup(s: &EngineString) -> EngineString {
    EngineString::from_str(s.as_str())
}

fn dup_opt(o: &RefCell<Option<EngineString>>) -> Option<EngineString> {
    o.borrow().as_ref().map(dup)
}

/// Balloon info record, 16 bytes, stored in the balloon vector.
#[derive(Clone)]
pub struct BalloonInfo {
    pub advice: Rc<dyn MySimBalloonAdviceInterface>,
    /// The day on which the balloon expires (`pop_balloon_queue`).
    pub expire_day: i32,
    /// Written by `push_balloon_queue`.
    pub queued_stamp: i32,
}

use framework::x86::cvttss2si64_low32;

use framework::x86::cvttss2si as cvttss2si32;

/// Planar (x/z) distance from the stored location to the given position, computed as sqrt(dz*dz + dx*dx).
fn planar_distance(loc: [f32; 3], pos: [f32; 3]) -> f32 {
    let dx = loc[0] - pos[0];
    let dz = loc[2] - pos[2];
    (dz * dz + dx * dx).sqrt()
}

/// `SL::spMS2` as `MessageServer2Interface` (the same thing advisor.rs does).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The user data of an AdviceSubjectInterface in Lua: leaked `Box<Rc<dyn AdviceSubjectInterface>>`.
fn leak_subject(s: &Rc<dyn AdviceSubjectInterface>) -> *mut c_void {
    Box::into_raw(Box::new(s.clone())).cast::<c_void>()
}

/// The inverse of [`leak_subject`] (with the `AddRef` that the original does when storing).
///
/// # Safety
/// `p` must have come from [`leak_subject`].
unsafe fn user_data_subject(p: *mut c_void) -> Option<Rc<dyn AdviceSubjectInterface>> {
    // SAFETY: `p` is non-null and, by this fn's contract, came from `leak_subject`: a leaked `Rc` that is still alive.
    if p.is_null() { None } else { Some(unsafe { &*(p as *const Rc<dyn AdviceSubjectInterface>) }.clone()) }
}

use std::ffi::c_void;

/// Name exchange callback. Looks up the entry context for the entry ID in `a1`. If there is no context or the exchange is a write, returns true. Otherwise sets the bool value to true and returns true.
pub fn s_sim_name_exch(
    entry_id: *mut c_void,
    v: &dyn VariantInterface,
    save: bool,
    reg: &dyn GameDataRegistryInterface,
) -> bool {
    let id = reg.get_entry_id_value(entry_id);
    let ctx = reg.get_entry_context(id);
    if ctx.is_null() || save {
        return true;
    }
    v.set_val_bool(true);
    true
}

/// Pushes the building name onto the Lua table. With no building, pushes a null user-data pair. Otherwise creates an advisor subject wrapping the building (adding a reference), tags it with the advisor system's tag 0, and stores it in the table.
pub fn set_table_building(lua: &dyn LuaInterface, name: &str, b: Option<&Rc<dyn BuildingOccupantInterface>>) {
    lua.push_string(name);
    match b {
        None => {
            lua.push_user_data(std::ptr::null_mut(), 0);
        }
        Some(b) => {
            let subj = crate::advisor_hq::new_advice_subject();
            let unk = av_iface::occupant_handle(b.as_occupant());
            subj.set_object(Some(&unk));
            let city = ctx().city();
            let sys = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
            let tag = sys.get_data_tag(0);
            lua.push_user_data(leak_subject(&subj), tag);
        }
    }
    lua.set_table(-3);
}

/// Pushes the string onto the Lua table as user data tagged with the advisor system's tag 1, adding a reference to it. The string is handed to Lua as a leaked `Box<EngineString>`.
pub fn set_table_string(lua: &dyn LuaInterface, name: &str, s: &EngineString) {
    lua.push_string(name);
    let city = ctx().city();
    let sys = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
    // The AddRef: Lua owns its own `EngineString` (an owned `dup`, not the borrowed `&EngineString`), freed
    // by the tag-1 gc method as a `Box<EngineString>`, as `my_street_sim::set_table_string`.
    let p = Box::into_raw(Box::new(dup(s))).cast::<c_void>();
    lua.push_user_data(p, sys.get_data_tag(1));
    lua.set_table(-3);
}

/// Returns 0 when the traffic simulator reports zero capacity for cell (x, z). NaN does not count as zero. Otherwise returns the congestion map value at (x, z).
pub fn get_congestion(t: &dyn TrafficSimulatorInterface, x: i32, z: i32) -> i32 {
    let cap = t.get_capacity(TrafficSimulator_NetworkType(1), x, z);
    if cap == 0.0 {
        return 0;
    }
    let grid = t.get_congestion_map().expect("GetCongestionMap: the original does not test");
    i32::from(grid.get_cell_value(x, z))
}

/// Stores the occupant under the `destination_subject` key. If the slot is empty, creates a new advisor subject tagged with the advisor system's tag 0 and stores it there. If the slot holds user data, uses that subject instead. Then attaches the occupant to the subject.
/// Note: `ISCLua::to_user_tag` returns u32, so the tag is read through `to_user_data`, which differs from that API.
pub fn set_table_occupant_subject(lua: &dyn LuaInterface, occ: Option<&Rc<dyn OccupantInterface>>) {
    lua.push_string("destination_subject");
    lua.raw_get(-2);

    let ud = lua.to_user_data(-1);
    let subj: Option<Rc<dyn AdviceSubjectInterface>> = if ud.is_null() {
        lua.push_string("destination_subject");
        let s = crate::advisor_hq::new_advice_subject();
        let sys = ctx().advisor_system();
        let tag = sys.get_data_tag(0);
        lua.push_user_tag(leak_subject(&s), tag);
        lua.raw_set(-4);
        Some(s)
    } else {
        // SAFETY: the user data of this field is always that of `leak_subject` (8 B pointer).
        let raw = unsafe { *(ud as *const *mut c_void) };
        // SAFETY: `raw` is the pointer `leak_subject` stored there.
        unsafe { user_data_subject(raw) }
    };
    lua.pop(1);
    if let Some(s) = subj {
        let unk: Option<Rc<dyn Object>> = occ.map(|o| av_iface::occupant_handle(o.clone()));
        s.set_object(unk.as_ref());
    }
}

/// Sends the My Sims changed message (message type 0xaa25b67c) through the message system.
pub fn send_my_sims_changed_message() {
    sl_ms2().expect("SL::spMS2").send(&msg::SimsChanged {});
}

pub struct MySim {
    me: Weak<MySim>,
    /// Glue for when this struct is the base of a derived class (a My Street Sim).
    /// In that case the `outer_target` of the outermost object is the one passed to
    /// `AddNotification`,
    /// so the message server's subscriber is the My Street Sim. `None` means the My Sim itself.
    outer_target: RefCell<Option<Weak<dyn framework::message2::MessageTarget2Interface>>>,
    /// The advisor this struct extends.
    pub base: Advisor,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<MySimState>,
    /// Active, meaning the My Sim lives in the city.
    pub state: Cell<i32>,
    /// The house (casa).
    pub residence: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// Position (x, y, z).
    pub location: Cell<[f32; 3]>,
    /// The house's lot (`GetOccupantWealth` is used in `ChangeResidence`).
    pub home_lot: RefCell<Option<Rc<dyn LotInterface>>>,
    /// The job (emprego).
    pub job: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// Job outside the city (not null: has a job).
    pub neighbor_job_city: RefCell<Option<Rc<dyn RegionalCityInterface>>>,
    /// The followed automaton (a My Street Sim writes it; Shutdown removes it with Remove).
    pub followed_automaton: RefCell<Option<Rc<dyn AutomatonInterface>>>,
    /// The key of the vehicle, a persist resource key.
    pub vehicle_key: RefCell<PersistResourceKey>,
    pub is_male: Cell<bool>,
    /// The bio, a string.
    pub bio: RefCell<EngineString>,
    /// The age (idade).
    pub age: Cell<u8>,
    pub bitmap_id: Cell<i32>,
    /// The image file, a string.
    pub bitmap_file: RefCell<EngineString>,
    /// The callout box of the house.
    pub callout: RefCell<Option<Rc<dyn WinCalloutBoxInterface>>>,
    pub unknown_228: RefCell<Option<Rc<dyn Object>>>,
    /// The house name, a string.
    pub home_name: RefCell<Option<EngineString>>,
    /// The job name, a string.
    pub job_name: RefCell<Option<EngineString>>,
    /// The cargo.
    pub job_title: RefCell<Option<EngineString>>,
    pub job_city_name: RefCell<Option<EngineString>>,
    /// The personal name (nome pessoal) returned by `GetPersonalName`.
    pub personal_name: RefCell<Option<EngineString>>,
    /// The EQ value, as a float.
    pub eq: Cell<f32>,
    pub unknown_278: RefCell<Option<Rc<dyn Object>>>,
    pub unknown_280: RefCell<Option<Rc<dyn Object>>>,
    /// The effect (efeito) `MySimGhost`.
    pub ghost_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A random number generator, seeded by the constructor.
    pub random: RefCell<framework::random::Random>,
    /// A map from unsigned integers to integers, giving the distance to the nearest building per
    /// group.
    pub local_buildings: RefCell<Option<BTreeMap<u32, i32>>>,
    /// The house sound's prop.
    pub home_sound: RefCell<Option<Rc<dyn PropOccupantInterface>>>,
    /// The Lua scripting object.
    pub lua: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// Default names: one for a sim with no house, one for a sim with no job,
    /// and one for a retired sim.
    pub default_name: RefCell<Option<EngineString>>,
    pub jobless_name: RefCell<Option<EngineString>>,
    pub retired_name: RefCell<Option<EngineString>>,
    /// The dispatch object.
    pub dispatch: RefCell<Option<Rc<crate::my_sim_dispatch::MySimDispatch>>>,
    /// A list of `BalloonInfo` entries.
    pub balloons: RefCell<Vec<BalloonInfo>>,
    /// A multimap from event to balloon, kept in iteration order (`init_balloons`).
    pub event_balloons: RefCell<Vec<(i32, i32)>>,
    /// A list of integers: the queue of balloons.
    pub balloon_queue: RefCell<VecDeque<i32>>,
    /// A list of integers: the queue of event balloons.
    pub balloon_event_queue: RefCell<VecDeque<i32>>,
    /// The balloon window procedure.
    pub balloon_win_proc: RefCell<Option<Rc<MySimBalloonWinProc>>>,
    /// The pylon occupant of the dispatch tool.
    pub pylon: RefCell<Option<Rc<dyn PylonOccupantInterface>>>,
    pub key_3c0: RefCell<PersistResourceKey>,
    pub key_3cc: RefCell<PersistResourceKey>,
    /// Timers.
    pub timer_3e0: RefCell<Box<dyn TimerStream>>,
    pub timer_3f8: RefCell<Box<dyn TimerStream>>,
    /// A timer.
    pub timer_418: RefCell<Box<dyn TimerStream>>,
}

/// Plain-data members of [`MySim`].
#[derive(Clone, Debug)]
pub(crate) struct MySimState {
    /// Index of this My Sim, from 0 to 4.
    pub(crate) slot: u8,
    pub(crate) home_cell_x: u32,
    pub(crate) home_cell_z: u32,
    pub(crate) job_region_x: i32,
    pub(crate) job_region_z: i32,
    pub(crate) job_cell_x: i32,
    pub(crate) job_cell_z: i32,
    pub(crate) unemployed_days: u32,
    /// Wealth, from 1 to 3.
    pub(crate) wealth: i32,
    /// The name number used by `GetPersonalName`.
    pub(crate) generation: u16,
    /// The sign (signo).
    pub(crate) sign: u8,
    pub(crate) birth_month: u8,
    /// Whether the house is showing.
    pub(crate) residence_showing: bool,
    pub(crate) flag_221: bool,
    pub(crate) track_handle: i32,
    pub(crate) commute_time: u32,
    /// Retired (aposentado).
    pub(crate) retired: bool,
    pub(crate) last_local_disaster: u32,
    pub(crate) check_commute_pending: bool,
    pub(crate) lua_table_ref: i32,
    /// The HQ value, as a float.
    pub(crate) hq: f32,
    /// 6 floats.
    pub(crate) eq_ring: [f32; 6],
    /// 6 floats.
    pub(crate) hq_ring: [f32; 6],
    pub(crate) eq_ring_cursor: u8,
    pub(crate) hq_ring_cursor: u8,
    pub(crate) delta_eq: f32,
    pub(crate) delta_hq: f32,
    pub(crate) balloons_initialized: bool,
    pub(crate) balloon_stamp: i32,
    /// The image of the pedestrian button.
    pub(crate) ped_button_bitmap: i32,
    /// The image of the car button.
    pub(crate) car_button_bitmap: i32,
    /// Whether balloons are on.
    pub(crate) balloons_on: bool,
    pub(crate) balloon_cursor: i32,
    pub(crate) default_car_model: i32,
    pub(crate) local_area_size: i32,
    pub(crate) dispatch_tool_active: bool,
    pub(crate) pylon_locked: bool,
    pub(crate) last_trip_update_day: i32,
    pub(crate) last_player_trip_day: i32,
    /// The most recent request to play a sound (`RequestToPlaySound`).
    pub(crate) last_sound_request: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<MySimState>();
};

plain_state_accessors!(MySim, st, {
    /// Index of this My Sim, from 0 to 4.
    slot / put_slot: u8,
    home_cell_x / put_home_cell_x: u32,
    home_cell_z / put_home_cell_z: u32,
    job_region_x / put_job_region_x: i32,
    job_region_z / put_job_region_z: i32,
    job_cell_x / put_job_cell_x: i32,
    job_cell_z / put_job_cell_z: i32,
    unemployed_days / put_unemployed_days: u32,
    /// Wealth, from 1 to 3.
    wealth / put_wealth: i32,
    /// The name number used by `GetPersonalName`.
    generation / put_generation: u16,
    /// The sign (signo).
    sign / put_sign: u8,
    birth_month / put_birth_month: u8,
    /// Whether the house is showing.
    residence_showing / put_residence_showing: bool,
    flag_221 / put_flag_221: bool,
    track_handle / put_track_handle: i32,
    commute_time / put_commute_time: u32,
    /// Retired (aposentado).
    retired / put_retired: bool,
    last_local_disaster / put_last_local_disaster: u32,
    check_commute_pending / put_check_commute_pending: bool,
    lua_table_ref / put_lua_table_ref: i32,
    /// The HQ value, as a float.
    hq / put_hq: f32,
    /// 6 floats.
    eq_ring / put_eq_ring: [f32; 6],
    /// 6 floats.
    hq_ring / put_hq_ring: [f32; 6],
    eq_ring_cursor / put_eq_ring_cursor: u8,
    hq_ring_cursor / put_hq_ring_cursor: u8,
    delta_eq / put_delta_eq: f32,
    delta_hq / put_delta_hq: f32,
    balloons_initialized / put_balloons_initialized: bool,
    balloon_stamp / put_balloon_stamp: i32,
    /// The image of the pedestrian button.
    ped_button_bitmap / put_ped_button_bitmap: i32,
    /// The image of the car button.
    car_button_bitmap / put_car_button_bitmap: i32,
    /// Whether balloons are on.
    balloons_on / put_balloons_on: bool,
    balloon_cursor / put_balloon_cursor: i32,
    default_car_model / put_default_car_model: i32,
    local_area_size / put_local_area_size: i32,
    dispatch_tool_active / put_dispatch_tool_active: bool,
    pylon_locked / put_pylon_locked: bool,
    last_trip_update_day / put_last_trip_update_day: i32,
    last_player_trip_day / put_last_player_trip_day: i32,
    /// The most recent request to play a sound (`RequestToPlaySound`).
    last_sound_request / put_last_sound_request: u32,
});

impl MySim {
    /// Creates a state with every field zeroed or null, using the given timers. The full constructor lives elsewhere.
    pub fn blank(timers: [Box<dyn TimerStream>; 3]) -> Rc<Self> {
        let [t0, t1, t2] = timers;
        let sim = Rc::new_cyclic(|me| MySim {
            me: me.clone(),
            outer_target: RefCell::new(None),
            base: Advisor::new(),
            st: RefCell::new(MySimState {
                slot: 0,
                home_cell_x: 0,
                home_cell_z: 0,
                job_region_x: 0,
                job_region_z: 0,
                job_cell_x: 0,
                job_cell_z: 0,
                unemployed_days: 0,
                wealth: 0,
                generation: 0,
                sign: 0,
                birth_month: 0,
                residence_showing: false,
                flag_221: false,
                track_handle: 0,
                commute_time: 0,
                retired: false,
                last_local_disaster: 0,
                check_commute_pending: false,
                lua_table_ref: 0,
                hq: 0.0,
                eq_ring: [0.0; 6],
                hq_ring: [0.0; 6],
                eq_ring_cursor: 0,
                hq_ring_cursor: 0,
                delta_eq: 0.0,
                delta_hq: 0.0,
                balloons_initialized: false,
                balloon_stamp: 0,
                ped_button_bitmap: 0,
                car_button_bitmap: 0,
                balloons_on: false,
                balloon_cursor: 0,
                default_car_model: 0,
                local_area_size: 0,
                dispatch_tool_active: false,
                pylon_locked: false,
                last_trip_update_day: 0,
                last_player_trip_day: 0,
                last_sound_request: 0,
            }),
            state: Cell::new(0),
            residence: RefCell::new(None),
            location: Cell::new([0.0; 3]),
            home_lot: RefCell::new(None),
            job: RefCell::new(None),
            neighbor_job_city: RefCell::new(None),
            followed_automaton: RefCell::new(None),
            vehicle_key: RefCell::new(ZERO_KEY),
            is_male: Cell::new(false),
            bio: RefCell::new(EngineString::new()),
            age: Cell::new(0),
            bitmap_id: Cell::new(0),
            bitmap_file: RefCell::new(EngineString::new()),
            callout: RefCell::new(None),
            unknown_228: RefCell::new(None),
            home_name: RefCell::new(None),
            job_name: RefCell::new(None),
            job_title: RefCell::new(None),
            job_city_name: RefCell::new(None),
            personal_name: RefCell::new(None),
            eq: Cell::new(0.0),
            unknown_278: RefCell::new(None),
            unknown_280: RefCell::new(None),
            ghost_effect: RefCell::new(None),
            random: RefCell::new(framework::random::Random::new(0)),
            local_buildings: RefCell::new(None),
            home_sound: RefCell::new(None),
            lua: RefCell::new(None),
            default_name: RefCell::new(None),
            jobless_name: RefCell::new(None),
            retired_name: RefCell::new(None),
            dispatch: RefCell::new(None),
            balloons: RefCell::new(Vec::new()),
            event_balloons: RefCell::new(Vec::new()),
            balloon_queue: RefCell::new(VecDeque::new()),
            balloon_event_queue: RefCell::new(VecDeque::new()),
            balloon_win_proc: RefCell::new(None),
            pylon: RefCell::new(None),
            key_3c0: RefCell::new(ZERO_KEY),
            key_3cc: RefCell::new(ZERO_KEY),
            timer_3e0: RefCell::new(t0),
            timer_3f8: RefCell::new(t1),
            timer_418: RefCell::new(t2),
        });
        THREAD_STATE.with(|tls| tls.my_sims.publish(&sim));
        sim
    }

    /// The sim behind a sim interface handle, read from this crate's typed slot: the tools use sim
    /// state the interface does not carry. A street sim answers with the sim it embeds. None for a
    /// sim this crate did not create (a test double).
    pub fn concrete(sim: &Rc<dyn MySimInterface>) -> Option<Rc<MySim>> {
        THREAD_STATE.with(|tls| tls.my_sims.get(sim))
    }

    /// Makes `wrapper` (an object that embeds this sim and is the handle callers hold) stand for
    /// this sim in [`MySim::concrete`].
    pub(crate) fn publish_behind<W>(self: &Rc<Self>, wrapper: &Rc<W>) {
        THREAD_STATE.with(|tls| tls.my_sims.publish_as(Rc::as_ptr(wrapper).cast(), self));
    }

    /// Returns the button bitmap ID for the pedestrian model when `ped` is true, otherwise the vehicle model's ID.
    pub fn get_model_button_bitmap_id(&self, ped: bool) -> i32 {
        if ped { self.ped_button_bitmap() } else { self.car_button_bitmap() }
    }

    /// Tears down the My Sim state, releasing owned resources in this order: the three timers, the references, the lists, the map and balloon vector, the remaining fields and strings, then the base advisor.
    pub fn drop_d2(&self) {
        *self.pylon.borrow_mut() = None;
        *self.balloon_win_proc.borrow_mut() = None;
        self.balloon_event_queue.borrow_mut().clear();
        self.balloon_queue.borrow_mut().clear();
        self.event_balloons.borrow_mut().clear();
        self.balloons.borrow_mut().clear();
        *self.dispatch.borrow_mut() = None;
        *self.retired_name.borrow_mut() = None;
        *self.jobless_name.borrow_mut() = None;
        *self.default_name.borrow_mut() = None;
        *self.lua.borrow_mut() = None;
        *self.home_sound.borrow_mut() = None;
        *self.ghost_effect.borrow_mut() = None;
        *self.unknown_280.borrow_mut() = None;
        *self.unknown_278.borrow_mut() = None;
        *self.personal_name.borrow_mut() = None;
        *self.job_city_name.borrow_mut() = None;
        *self.job_title.borrow_mut() = None;
        *self.job_name.borrow_mut() = None;
        *self.home_name.borrow_mut() = None;
        *self.unknown_228.borrow_mut() = None;
        *self.callout.borrow_mut() = None;
        *self.followed_automaton.borrow_mut() = None;
        *self.neighbor_job_city.borrow_mut() = None;
        *self.job.borrow_mut() = None;
        *self.home_lot.borrow_mut() = None;
        *self.residence.borrow_mut() = None;
        self.base.drop_d2();
    }

    /// Reads the `tuning_constants` table and applies each value. Missing keys fall back to defaults: fade time 300, shown time 1500, hidden time 300. Other numeric settings default to 1, 1, 1, 10, 10, 10 and 0. Always returns true.
    pub fn init_from_tuning(&self) -> bool {
        let lua = self.lua.borrow().clone().expect("+0x2f8 cISCLua null: the original does not test");
        let r = crate::advisor_system::TablePropertyReader::new(lua, "tuning_constants", 0);
        let num = |k: &str, d: i32| if r.has_field(k) { r.get_number_str(k) } else { d };
        let wp = self.balloon_win_proc.borrow().clone().expect("+0x3a0 null: the original does not test");
        wp.set_fade_duration(num(K_BALLOON_FADE_DURATION, 300));
        wp.set_shown_duration(num(K_BALLOON_SHOWN_DURATION, 1500));
        wp.set_hidden_duration(num(K_BALLOON_HIDDEN_DURATION, 300));
        // The original re-reads the dispatch before each write, without testing for null.
        let d = || self.dispatch.borrow().clone().expect("+0x328 null: the original does not test");
        d().put_param_min_dwell(num(K_TRIP_MIN_TIME_AT_LOCATION, 1));
        d().put_param_transit_wait(num(K_TRIP_MIN_TIME_AT_SWITCH, 1));
        d().put_param_wait_time(num(K_TRIP_MIN_TIME_IDLING, 1));
        d().put_param_far_dist(num(K_TRIP_DESTINATION_PROXIMITY_MIN, 10));
        self.put_local_area_size(num(K_TRIP_MIN_LOCAL_AREA_SIZE, 10));
        d().put_param_near_dist(num(K_TRIP_DESTINATION_APPROACH_DISTANCE, 10));
        self.put_default_car_model(num(K_TRIP_DEFAULT_CAR_MODEL_INSTANCE_ID, 0));
        true
    }

    /// If the home sound prop is set and flagged as occupant-backed, removes it from the prop manager when one exists. Then releases the prop and clears the reference.
    pub fn remove_home_sound(&self) {
        let Some(p) = self.home_sound.borrow().clone() else { return };
        let occ = p.as_occupant().expect("AsOccupant");
        if occ.is_flag_set(1)
            && let Some(pm) = ctx().try_prop_manager()
        {
            let o = p.as_occupant();
            pm.remove_prop_a(o.as_ref());
        }
        *self.home_sound.borrow_mut() = None;
    }

    /// If the 3D view's current input control is this My Sim's view input control, removes it from the view. Then releases the stored control reference. Does nothing if no control is held. The comparison is by object identity.
    pub fn cancel_view_input() {
        if let Some(view) = crate::advice_apiui::view3d() {
            let Some(msp) = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow().clone()) else { return };
            let cur = view.get_current_view_input_control();
            let same = same_control(cur.as_ref(), Some(&msp));
            drop(msp);
            if same {
                view.remove_current_view_input_control(false);
            }
        }
        let old = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow_mut().take());
        drop(old);
    }

    /// Returns the base name for numbers 1 and below. Otherwise uses a cache. On first use, looks up a localized suffix for numbers up to 10. If the suffix is non-empty, returns 'base name' + ' ' + suffix. If it is empty, or the number is above 10, returns 'name number'.
    pub fn get_personal_name(&self) -> EngineString {
        let n = self.generation();
        if n <= 1 {
            return self.base.get_personal_name();
        }
        if let Some(s) = self.personal_name.borrow().as_ref() {
            return dup(s);
        }
        *self.personal_name.borrow_mut() = Some(EngineString::new());
        let base = self.base.get_personal_name();
        if n <= 10 {
            let sl = ::av_lib::sl_string::SLString::from_ids(
                MY_SIM_STRING_GROUP,
                u32::from(n).wrapping_add(1784030350),
                true,
            );
            let loaded = sl.string.as_str().to_string();
            if !loaded.is_empty() {
                let mut s = base.as_str().to_string();
                s.push(' ');
                s.push_str(&loaded);
                let s = EngineString::from_str(&s);
                *self.personal_name.borrow_mut() = Some(dup(&s));
                return s;
            }
        }
        let s = EngineString::from_str(&format!("{} {}", base.as_str(), n));
        *self.personal_name.borrow_mut() = Some(dup(&s));
        s
    }

    /// Writes version 17, the active flag and, if active, the My Sim fields. Then writes the base advisor data.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(17);
        let active = self.state.get();
        s.set_uint8(active.trunc::<u8>());
        if active != 0 {
            let ser = |o: Option<Rc<dyn Object>>| {
                ::av_lib::load_save::write_serializable_rc(s, o.as_ref());
            };
            s.set_uint8(self.slot());
            ser(self.residence.borrow().clone().map(|r| r as Rc<dyn Object>));
            s.set_uint32(self.home_cell_x());
            s.set_uint32(self.home_cell_z());
            ser(self.job.borrow().clone().map(|r| r as Rc<dyn Object>));
            s.set_sint32(self.job_region_x());
            s.set_sint32(self.job_region_z());
            s.set_sint32(self.job_cell_x());
            s.set_sint32(self.job_cell_z());
            s.set_uint32(self.unemployed_days());
            ::av_lib::load_save_help::write_resource_key(s, &self.vehicle_key.borrow());
            s.set_uint8(self.wealth().trunc::<u8>());
            s.set_uint16(self.generation());
            s.set_uint8(self.sign());
            s.set_uint8(u8::from(self.is_male.get()));
            s.set_gz_str(&self.bio.borrow());
            s.set_uint8(self.age.get());
            s.set_uint8(self.birth_month());
            s.set_uint32(self.bitmap_id.get().cast_unsigned());
            s.set_gz_str(&self.bitmap_file.borrow());
            s.set_uint32(self.commute_time());
            s.set_uint8(u8::from(self.retired()));
            s.set_uint32(self.last_local_disaster());
            for v in self.location.get() {
                s.set_float32(v);
            }
            s.set_uint8(self.eq_ring_cursor());
            s.set_float32(self.delta_eq());
            for v in self.eq_ring() {
                s.set_float32(v);
            }
            s.set_uint8(self.hq_ring_cursor());
            s.set_float32(self.delta_hq());
            for v in self.hq_ring() {
                s.set_float32(v);
            }
            ::av_lib::load_save_help::write_resource_key(s, &self.key_3c0.borrow());
            ::av_lib::load_save_help::write_resource_key(s, &self.key_3cc.borrow());
            s.set_sint32(self.ped_button_bitmap());
            s.set_sint32(self.car_button_bitmap());
            ser(self.dispatch_unknown());
            ::av_lib::load_save_help::write_rz_timer(s, &**self.timer_3e0.borrow());
            match self.pylon.borrow().clone() {
                None => {
                    s.set_uint8(0);
                }
                Some(p) => {
                    let drag = p.get_drag_state();
                    s.set_uint8(u8::from(!drag));
                    if !drag {
                        ser(Some(p as Rc<dyn Object>));
                    }
                }
            }
            s.set_uint8(u8::from(self.pylon_locked()));
            s.set_sint32(self.last_player_trip_day());
        }
        self.base.write(s)
    }

    /// The dispatch as an Object (for `WriteSerializable`).
    fn dispatch_unknown(&self) -> Option<Rc<dyn Object>> {
        let d = self.dispatch.borrow().clone()?;
        Some(d as Rc<dyn Object>)
    }

    /// The balloon queue for `kind` (1: events, `balloon_event_queue`; otherwise `balloon_queue`).
    fn queue(&self, kind: i32) -> std::cell::RefMut<'_, VecDeque<i32>> {
        if kind == 1 { self.balloon_event_queue.borrow_mut() } else { self.balloon_queue.borrow_mut() }
    }

    /// Removes the front balloon from the queue and returns true. Returns false if the queue is empty, the front index is invalid, or the status flags check fails.
    /// On success, records the next eligible day as the current day plus the advice frequency in days, clears status flag 7 and pops the front entry.
    pub fn pop_balloon_queue(&self, kind: i32, flags: i32) -> bool {
        let Some(&front) = self.queue(kind).front() else { return false };
        if front < 0 || self.balloons.borrow().len() <= front.wrap::<usize>() {
            return false;
        }
        let adv = self.balloons.borrow()[front.wrap::<usize>()].advice.clone();
        if !adv.check_status_flags(flags) {
            return false;
        }
        let day = self.base.day();
        let a = adv.as_advice().expect("AsISC4Advice");
        let days = a.get_frequency_in_days();
        self.balloons.borrow_mut()[front.wrap::<usize>()].expire_day = days.wrapping_add(day);
        adv.set_status_flags(7, false);
        self.queue(kind).pop_front();
        true
    }

    /// Does nothing if the index is negative, balloons are switched off, or the index is past the balloon list. Otherwise appends a queue entry for the balloon with its kind set from the balloon and its counter reset to 0, then sets status flag 1.
    pub fn push_balloon_queue(&self, kind: i32, idx: i32) {
        if idx < 0 || !self.balloons_on() {
            return;
        }
        let i = idx.wrap::<usize>();
        let adv = {
            let mut b = self.balloons.borrow_mut();
            if b.len() <= i {
                return;
            }
            b[i].queued_stamp = self.balloon_stamp();
            b[i].expire_day = 0;
            b[i].advice.clone()
        };
        adv.set_status_flags(1, true);
        self.queue(kind).push_back(idx);
    }

    /// Returns the balloon advice at the front of the queue, without checking the index.
    pub fn get_current_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        let f = *self.balloon_queue.borrow().front()?;
        Some(self.balloons.borrow()[f.wrap::<usize>()].advice.clone())
    }

    /// Returns the balloon event advice at the front of its queue, without checking the index.
    pub fn get_current_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        let f = *self.balloon_event_queue.borrow().front()?;
        Some(self.balloons.borrow()[f.wrap::<usize>()].advice.clone())
    }

    /// Returns false unless a pylon is present and enabled. Otherwise returns true if the location's occupant matches the pylon's occupant or the pylon's source occupant.
    pub fn is_pylon_location(&self, loc_occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(p) = self.pylon.borrow().clone() else { return false };
        if !self.pylon_locked() {
            return false;
        }
        let addr = |o: Option<&Rc<dyn OccupantInterface>>| o.map_or(std::ptr::null(), |o| Rc::as_ptr(o).cast::<u8>());
        let me = addr(loc_occupant);
        if me == addr(p.as_occupant().as_ref()) {
            return true;
        }
        me == addr(p.get_source_occupant().as_ref())
    }

    /// Does nothing without a job title slot. With no outside job, sets the title from the current job if there is one. With an outside job, a wealth level of 1 to 3 selects a localized title string.
    pub fn update_job_title(&self) {
        if self.job_title.borrow().is_none() {
            return;
        }
        if self.neighbor_job_city.borrow().is_none() {
            let Some(job) = self.job.borrow().clone() else { return };
            let mut t = dup_opt(&self.job_title).unwrap();
            self.get_job_title_for_building(Some(&job), &mut t);
            *self.job_title.borrow_mut() = Some(t);
            return;
        }
        let v = self.wealth().wrapping_sub(1);
        if (v.cast_unsigned()) <= 2 {
            let mut t = dup_opt(&self.job_title).unwrap();
            ::av_lib::sl_string::load_string(
                &mut t,
                MY_SIM_STRING_GROUP,
                K_JOBLESS_TITLE_BY_WEALTH[v.wrap::<usize>()],
                None,
            );
            *self.job_title.borrow_mut() = Some(t);
        }
    }

    /// Returns -1 if inactive or if there is no distance map. Otherwise returns the stored distance for the group when the key matches exactly, and -1 if not.
    pub fn distance_to_closest(&self, group: u32) -> i32 {
        if self.state.get() == 0 {
            return -1;
        }
        match self.local_buildings.borrow().as_ref() {
            None => -1,
            Some(m) => m.get(&group).copied().unwrap_or(-1),
        }
    }

    /// Scans the city's special buildings for occupants of the given building type and returns the smallest x/z distance, truncated to an integer. Returns 0xffffffff if none are found.
    pub fn distance_to_closest_special(&self, ty: u32) -> u32 {
        let city = ctx().city();
        let bds = city.get_building_development_simulator().expect("GetBuildingDevelopmentSimulator");
        let list = bds.get_special_buildings();
        let mut best = u32::MAX;
        for occ in &list {
            // The interface lookup's AddRef and the Release below are the face's `Rc`
            let Some(b) = occ.as_building_occupant() else {
                continue;
            };
            if b.get_building_type().cast_unsigned() == ty {
                let mut pos = [0.0f32; 3];
                occ.get_position(&mut pos);
                let d = cvttss2si64_low32(planar_distance(self.location.get(), pos));
                if best > d {
                    best = d;
                }
            }
        }
        best
    }

    /// Finds the closest school or hospital building in the group, by truncated distance, and returns its grade. Returns kPercentageZero if there is none.
    fn local_grade(&self, group: u32, hospital: bool) -> f32 {
        let rs = ctx().residential_sim();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if hospital {
            rs.get_hospital_buildings(&mut list, None);
        } else {
            rs.get_school_buildings(&mut list, None);
        }
        let mut grade = K_PERCENTAGE_ZERO;
        let mut best = u32::MAX;
        for occ in &list {
            if occ.is_occupant_group(group) {
                let mut pos = [0.0f32; 3];
                occ.get_position(&mut pos);
                let d = cvttss2si64_low32(planar_distance(self.location.get(), pos));
                if best > d {
                    let mut qd = new_query_data();
                    if hospital {
                        rs.get_hospital_query_data(Some(occ), &mut qd)
                    } else {
                        rs.get_school_query_data(Some(occ), &mut qd)
                    };
                    grade = qd.float_property_3c;
                    best = d;
                }
            }
        }
        grade
    }

    /// Grade of the closest school in the group.
    pub fn local_school_grade(&self, group: u32) -> f32 {
        self.local_grade(group, false)
    }

    /// Grade of the closest hospital in the group.
    pub fn local_hospital_grade(&self, group: u32) -> f32 {
        self.local_grade(group, true)
    }

    /// Returns false if the building is the current house. If `same_wealth` is set and a lot is present, the lot's wealth must match the required value. Returns false if a My Sim already lives there. Otherwise returns true when `filter` is off, and otherwise the residence filter decides.
    pub fn test_for_residence(&self, b: &Rc<dyn BuildingOccupantInterface>, filter: bool, same_wealth: bool) -> bool {
        let city = ctx().city();
        let agents = city.get_my_sim_agent_simulator();
        if let Some(r) = self.residence.borrow().as_ref()
            && Rc::as_ptr(r).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
        {
            return false;
        }
        let lm = ctx().lot_manager();
        let lot = lm.get_occupant_lot(Some(&b.as_occupant()));
        if let Some(lot) = lot
            && same_wealth
            && lot.get_occupant_wealth().0.cast_signed() != self.wealth()
        {
            return false;
        }
        let agents = agents.expect("GetMySimAgentSimulator: the original does not test");
        if agents.my_sim_lives_here(Some(b)).is_some() {
            return false;
        }
        if !filter {
            return true;
        }
        let f = MySimBuildingFilter::new(true);
        f.is_occupant_included(Some(&b.as_occupant()))
    }

    /// Looks up the job title from the building's purpose and wealth level, then loads it as a localized string. Leaves the output unchanged when wealth is outside 1 to 3.
    pub fn get_job_title_for_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>, s: &mut EngineString) {
        let Some(b) = b else { return };
        let p = b.get_building_profile().purpose;
        let office = p.wrapping_sub(5) <= 3;
        let two = u32::from(p == 2);
        let id = match self.wealth() {
            1 => {
                if office {
                    0x8a53_8a5e | u32::from(p == 5)
                } else {
                    0x8a53_8a61 - two
                }
            }
            2 => {
                if office {
                    0x8a53_8a62
                } else {
                    0x8a53_8a64 - two
                }
            }
            3 => {
                if office {
                    0x8a53_8a65
                } else {
                    0x8a53_8a67 - two
                }
            }
            _ => return,
        };
        ::av_lib::sl_string::load_string(s, MY_SIM_STRING_GROUP, id, None);
    }

    /// Returns a copy of the stored vehicle key.
    pub fn get_vehicle_key(&self) -> PersistResourceKey {
        *self.vehicle_key.borrow()
    }

    /// Returns the bitmap buffer for this My Sim, with a reference added, or None.
    /// With no image ID, loads from the bitmap file through the image factory and ignores the load result. Returns None if the file name is empty or no factory is available.
    /// With an image ID, fetches the resource from the resource manager and gets its buffer. Returns None if the resource is not found.
    pub fn get_bitmap_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        let mut buffer: Option<Rc<dyn BufferInterface>> = None;
        if self.bitmap_id.get() == 0 {
            let file = EngineString::from_str(self.bitmap_file.borrow().as_str());
            if file.as_str().is_empty() {
                return None;
            }
            // COM()->GetClassObject(GimexFactory 0xa2ffb5d3, GimexFactoryInterface 0x02ffbb60).
            let gf =
                ctx().create::<dyn ::av_iface::gz::GimexFactoryInterface>(::av_iface::gz::CLSID_GZ_GIMEX_FACTORY)?;
            gf.load_from_file_2(&file, &mut buffer, MY_SIM_BITMAP_FILE_COLOR_TYPE);
        } else {
            let key = PersistResourceKey {
                type_id: ::av_lib::sl_buffer::TYPE_PNG,
                group_id: ::av_lib::pylon_occupant::MY_SIM_PICTURE_GROUP,
                instance_id: self.bitmap_id.get().cast_unsigned(),
            };
            let rm = ctx().rm_buffer();
            let mut res = None;
            if !rm.get_resource(&key, ::av_lib::sl_buffer::IID_BUFFER_RESOURCE, &mut res, 0) {
                return None;
            }
            // Queries the resource for the buffer interface. This is the same object the resource's buffer accessor returns.
            buffer = res.expect("GetResource true without resource").get_buffer();
        }
        buffer
    }

    /// Returns the home name, or the fallback name if none is set.
    pub fn get_home_name(&self) -> EngineString {
        dup_opt(&self.home_name).or_else(|| dup_opt(&self.default_name)).unwrap_or_default()
    }

    /// Shared helper for job name and job title. Returns the retired-job string if the job is retired. With no job and no outside job, returns the no-job string. Otherwise returns the cached string, or the default string if it is not cached.
    fn job_string(&self, s: &RefCell<Option<EngineString>>) -> EngineString {
        let pick = if self.retired() {
            dup_opt(&self.retired_name)
        } else if self.job.borrow().is_none() && self.neighbor_job_city.borrow().is_none() {
            dup_opt(&self.jobless_name)
        } else {
            dup_opt(s).or_else(|| dup_opt(&self.default_name))
        };
        pick.unwrap_or_default()
    }

    /// Returns the job name via the shared job string helper.
    pub fn get_job_name(&self) -> EngineString {
        self.job_string(&self.job_name)
    }

    /// Returns the job title via the shared job string helper.
    pub fn get_job_title(&self) -> EngineString {
        self.job_string(&self.job_title)
    }

    /// Writes the EQ value, truncated to an integer, into the string as decimal text.
    pub fn get_eq_as_text(&self, s: &mut EngineString) -> bool {
        *s = EngineString::from_str(&format!("{}", cvttss2si32(self.eq.get())));
        true
    }

    /// Returns false if inactive. Otherwise picks a localized HQ string: below 50, below 100, or otherwise a third string. Sets the text and returns true. Ordered comparisons mean NaN falls to the last string.
    pub fn get_hq_as_text(&self, s: &mut EngineString) -> bool {
        if self.state.get() == 0 {
            return false;
        }
        let hq = self.hq();
        let (g, i) = if hq < 50.0 {
            ((-363518741i32).cast_unsigned(), 174056159u32)
        } else if hq < 100.0 {
            (1780686506u32, (-1439599808i32).cast_unsigned())
        } else {
            ((-363518741i32).cast_unsigned(), 1784668820u32)
        };
        ::av_lib::sl_string::load_string(s, g, i, None);
        true
    }

    /// Returns true when the active value is non-zero.
    pub fn is_active(&self) -> bool {
        self.state.get() != 0
    }

    /// Does nothing if inactive or without a house. If no callout balloon exists, creates one and adds it to the 3D view window. Updates the residence, sets its text to the localized residence label with the personal name, shows it, sends it to the back and marks the balloon as shown.
    pub fn show_residence(&self) {
        if self.state.get() == 0 || self.residence.borrow().is_none() {
            return;
        }
        if self.callout.borrow().is_none() {
            let c: Rc<dyn WinCalloutBoxInterface> = crate::win_callout_box::WinCalloutBox::new();
            *self.callout.borrow_mut() = Some(c.clone());
            c.set_text_font_style(RESIDENCE_CALLOUT_TEXT_FONT);
            c.set_icon(None);
            let bg = ::av_lib::sl_buffer::SLBuffer::from_key(&RESIDENCE_CALLOUT_BG_KEY, 1, false);
            if let Some(b) = bg.buffer.as_ref() {
                c.set_background_image(Some(b), -1, -1);
            }
            let view = ctx().view3d_win();
            let w = c.as_igz_win().expect("AsIGZWin");
            view.child_add(&w);
            drop(bg);
        }
        self.update_residence();
        let fmt = ::av_lib::sl_string::SLString::from_ids(MY_SIM_STRING_GROUP, (-364898093i32).cast_unsigned(), true);
        let name = self.get_personal_name();
        let text = EngineString::from_str(&fmt.string.as_str().replacen("%s", name.as_str(), 1));
        let c = self.callout.borrow().clone().unwrap();
        c.set_text(&text);
        let w = c.as_igz_win().expect("AsIGZWin");
        w.show_window();
        let w = c.as_igz_win().expect("AsIGZWin");
        w.send_to_back();
        self.put_residence_showing(true);
    }

    /// Returns false unless the Lua context flag is set. Creates the Lua table if none exists yet, and returns false if the table reference is still invalid (<= 0). Otherwise fetches the table by reference, publishes it as the global `mysim`, and returns true.
    pub fn activate_lua_context(&self) -> bool {
        if self.lua.borrow().is_none() {
            return false;
        }
        if self.lua_table_ref() == 0 {
            self.create_lua_table();
        }
        if self.lua_table_ref() <= 0 {
            return false;
        }
        let lua = self.lua.borrow().clone().unwrap();
        lua.get_ref(self.lua_table_ref());
        lua.set_global("mysim");
        true
    }

    /// Hides the balloon window and resets the associated field to zero.
    pub fn hide_residence(&self) {
        if let Some(c) = self.callout.borrow().clone() {
            c.as_igz_win().expect("AsIGZWin").hide_window();
        }
        self.put_residence_showing(false);
    }

    /// Sets the pylon's visibility to `v` through its occupant interface.
    pub fn set_pylon_visibility(&self, v: bool) {
        let Some(p) = self.pylon.borrow().clone() else { return };
        p.as_occupant().expect("AsOccupant").set_visibility(v, true);
    }

    /// Returns false if the sim is inactive. Otherwise activates the Lua context and asks the base advisor whether the command would trigger.
    pub fn command_would_trigger(&self, cmd: u32) -> bool {
        if self.state.get() == 0 {
            return false;
        }
        self.activate_lua_context();
        self.base.command_would_trigger(cmd)
    }

    /// Reads the sim's timer as a 32-bit elapsed time. If the sim is active and at least 5 time units have passed since the last sound request (unsigned arithmetic), records the current time and returns true.
    pub fn request_to_play_sound(&self) -> bool {
        let t = self.timer_418.borrow().get_elapsed_time().trunc::<u32>();
        if self.state.get() != 0 && t.wrapping_sub(self.last_sound_request()) >= 5 {
            self.put_last_sound_request(t);
            return true;
        }
        false
    }

    /// If the sim is active and has a residence, builds an advice subject for the added building, storing the building as its object and the truncated distance as its first data value, then pushes the advice event.
    pub fn do_building_added(&self, b: &dyn BuildingOccupantInterface) {
        if self.state.get() == 0 || self.residence.borrow().is_none() {
            return;
        }
        let subj = crate::advisor_hq::new_advice_subject();
        let mut pos = [0.0f32; 3];
        b.as_occupant().get_position(&mut pos);
        let loc = self.location.get();
        let dx = loc[0] - pos[0];
        let dz = loc[2] - pos[2];
        let unk = av_iface::occupant_handle(b.as_occupant());
        subj.set_object(Some(&unk));
        let d = (dx * dx + dz * dz).sqrt();
        subj.set_data1(cvttss2si64_low32(d));
        self.base.push_event(EVENT_BUILDING_ADDED, Some(&subj));
    }

    /// Releases any existing ghost effect, then creates a visual effect named `MySimGhost`. If created, sets its transform to identity rotation at the sim's position with scale 1.0, then starts it.
    pub fn start_ghost_effect(&self) -> bool {
        let em = ctx().effects_manager();
        *self.ghost_effect.borrow_mut() = None;
        let mut e = None;
        if !em.create_visual_effect_by_name("MySimGhost", &mut e) {
            *self.ghost_effect.borrow_mut() = e;
            return false;
        }
        *self.ghost_effect.borrow_mut() = e.clone();
        let loc = self.location.get();
        let v = |x, y, z| Vector3 { x, y, z };
        let t = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
            trans_scale: [loc[0], loc[1], loc[2], 1.0],
        };
        let e = e.expect("CreateVisualEffectByName true without effect");
        e.set_effect_transform(&t);
        e.start(VisualEffectTransitionType(0));
        false
    }
}

/// Returns a zeroed query-data struct; fields the getter calls do not fill stay zero.
fn new_query_data() -> ResidentialSimulatorQueryData {
    ResidentialSimulatorQueryData {
        name: EngineString::new(),
        f20: 0,
        property_a_28: 0,
        property_b_2c: 0,
        tract_quotient_30: 0,
        tract_ceil_quotient_34: 0,
        property_c_38: 0,
        float_property_3c: 0.0,
        budget_factor_40: 0.0,
        budget_value_44: 0,
        budget_factor_48: 0.0,
        budget_value_4c: 0,
    }
}

impl Object for MySim {
    // Answers interface queries for this class's own ID and for the sim interface, then delegates to the advisor base. AddRef and Release come from the advisor base and have no side effect of their own.
    framework::interfaces! { MySim {
        struct MySim,
        dyn MySimInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn Serializable,
        dyn AdvisorInterface,
        dyn Object,
    } }
}

/// The concrete face 0x8bc01ffe (the C pattern of ARCHITECTURE.md "Type-safe seams").
impl framework::object::InterfaceId for MySim {
    const IID: u32 = IID_MY_SIM;
}
framework::role_slot!(MySim);

impl crate::advisor::AdvisorThis for MySim {
    fn advisor_base(&self) -> &Advisor {
        &self.base
    }
    fn as_advisor_class(&self) -> &dyn crate::advisor::AdvisorClass {
        self
    }
    fn this_unknown(&self) -> Option<Rc<dyn Object>> {
        self.me.upgrade().map(|r| r as Rc<dyn Object>)
    }
    fn this_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn AdvisorInterface>)
    }
    fn this_target(&self) -> Option<framework::message2::TargetRef> {
        self.target()
    }
}

impl MySimInterface for MySim {
    /// Returns the advisor sub-object embedded in this sim.
    fn as_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
        MySim::as_advisor(self)
    }
    fn move_in(
        &self,
        building_type: u8,
        out_name: &mut EngineString,
        is_new: bool,
        age: u8,
        out_address: &mut EngineString,
        household_id: u32,
        out_reason: &mut EngineString,
    ) {
        MySim::move_in(self, building_type, out_name, is_new, age, out_address, household_id, out_reason);
    }
    fn find_new_residence(&self) -> bool {
        MySim::find_new_residence(self)
    }
    fn change_residence(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        MySim::change_residence(self, building_occupant)
    }
    /// The building is dereferenced without a null check.
    fn test_for_residence(
        &self,
        occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        include_vacant: bool,
        include_abandoned: bool,
    ) -> bool {
        self.test_for_residence(
            occupant.expect("cISC4BuildingOccupant* null (the original crashes)"),
            include_vacant,
            include_abandoned,
        )
    }
    fn change_job(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        MySim::change_job(self, building_occupant)
    }
    fn delete_from_game(&self) -> bool {
        MySim::delete_from_game(self)
    }
    /// Returns the slot, stored as an unsigned byte.
    fn get_slot(&self) -> i32 {
        i32::from(self.slot())
    }
    /// Returns the stored residence.
    fn get_residence(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.residence.borrow().clone()
    }
    /// Returns the stored job.
    fn get_job(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.job.borrow().clone()
    }
    fn set_residence(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        MySim::set_residence(self, building_occupant);
    }
    fn get_location(&self, out_location: &mut [f32; 3]) -> bool {
        MySim::get_location(self, out_location)
    }
    fn get_vehicle_key(&self) -> PersistResourceKey {
        MySim::get_vehicle_key(self)
    }
    /// Returns the sign, stored as an unsigned byte.
    fn get_sign(&self) -> i32 {
        i32::from(self.sign())
    }
    /// Returns the stored age, held as an unsigned byte.
    fn get_age(&self) -> i32 {
        i32::from(self.age.get())
    }
    fn is_male(&self) -> bool {
        self.is_male.get()
    }
    /// Returns the stored wealth.
    fn get_wealth(&self) -> i32 {
        self.wealth()
    }
    fn is_active(&self) -> bool {
        MySim::is_active(self)
    }
    /// Returns the stored bio string.
    fn get_bio(&self) -> EngineString {
        dup(&self.bio.borrow())
    }
    /// Returns the stored bitmap ID.
    fn get_bitmap_id(&self) -> i32 {
        self.bitmap_id.get()
    }
    /// Returns the stored bitmap file name.
    fn get_bitmap_file(&self) -> EngineString {
        dup(&self.bitmap_file.borrow())
    }
    fn get_bitmap_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        MySim::get_bitmap_buffer(self)
    }
    fn get_home_name(&self) -> EngineString {
        MySim::get_home_name(self)
    }
    fn get_job_name(&self) -> EngineString {
        MySim::get_job_name(self)
    }
    fn get_job_title(&self) -> EngineString {
        MySim::get_job_title(self)
    }
    fn get_eq_as_text(&self, out_string: &mut EngineString) -> bool {
        MySim::get_eq_as_text(self, out_string)
    }
    fn get_hq_as_text(&self, out_string: &mut EngineString) -> bool {
        MySim::get_hq_as_text(self, out_string)
    }
    fn find(&self) {
        MySim::find(self);
    }
    fn show_residence(&self) {
        MySim::show_residence(self);
    }
    /// Hides the balloon window and resets the associated field to zero.
    fn hide_residence(&self) {
        MySim::hide_residence(self);
    }
    fn show_location(&self) {
        MySim::show_location(self);
    }
    fn hide_location(&self) -> bool {
        MySim::hide_location(self)
    }
    /// Sets the pylon's visibility to `a0` through its occupant interface.
    fn set_pylon_visibility(&self, pylon_visibility: bool) {
        MySim::set_pylon_visibility(self, pylon_visibility);
    }
    fn update_residence(&self) {
        MySim::update_residence(self);
    }
    fn leave_for_work(&self) {
        MySim::leave_for_work(self);
    }
    fn return_home(&self) {
        MySim::return_home(self);
    }
    fn announce_move_in(&self) {
        MySim::announce_move_in(self);
    }
    fn do_script_command(&self, value: i32) {
        MySim::do_script_command(self, value);
    }
    /// Does not check the occupant for null before calling `AsOccupant`, so a null argument crashes unless the sim is inactive or has no house.
    fn do_building_added(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        if self.state.get() == 0 || self.residence.borrow().is_none() {
            return;
        }
        MySim::do_building_added(
            self,
            &**building_occupant.expect("cISC4BuildingOccupant* null (the original crashes)"),
        );
    }
    fn do_building_changed(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
        MySim::do_building_changed(self, building_occupant);
    }
    fn do_building_removed(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>, disaster_type: u32) {
        MySim::do_building_removed(self, building_occupant, disaster_type);
    }
    fn do_fire_added(&self, x: f32, z: f32) {
        MySim::do_fire_added(self, x, z);
    }
    fn do_pipe_burst(&self, x: f32, z: f32) {
        MySim::do_pipe_burst(self, x, z);
    }
    fn do_tornado(&self, x: f32, z: f32) {
        MySim::do_tornado(self, x, z);
    }
    fn do_disaster(&self, disaster_type: u32, x: i32, z: i32) {
        MySim::do_disaster(self, disaster_type, x, z);
    }
    fn do_neighbor_connection_removed(&self, x: i32, z: i32) {
        MySim::do_neighbor_connection_removed(self, x, z);
    }
    fn distance_to_closest(&self, value: u32) -> i32 {
        MySim::distance_to_closest(self, value)
    }
    fn distance_to_closest_special(&self, value: u32) -> u32 {
        MySim::distance_to_closest_special(self, value)
    }
    fn local_school_grade(&self, value: u32) -> f32 {
        MySim::local_school_grade(self, value)
    }
    fn local_hospital_grade(&self, value: u32) -> f32 {
        MySim::local_hospital_grade(self, value)
    }
    fn play_night_sound(&self) {
        MySim::play_night_sound(self);
    }
    fn get_current_screen_location_xy(&self, out_x: &mut i32, out_y: &mut i32) -> bool {
        MySim::get_current_screen_location_xy(self, out_x, out_y)
    }
    fn get_job_title_for_building(
        &self,
        building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        out_string: &mut EngineString,
    ) {
        MySim::get_job_title_for_building(self, building_occupant, out_string);
    }
    fn request_to_play_sound(&self) -> bool {
        MySim::request_to_play_sound(self)
    }
    fn set_car(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        MySim::set_car(self, res_exemplar)
    }
    fn set_pedestrian(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        MySim::set_pedestrian(self, res_exemplar)
    }
    fn get_model_button_bitmap_id(&self, include_hidden: bool) -> i32 {
        MySim::get_model_button_bitmap_id(self, include_hidden)
    }
    fn get_next_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySim::get_next_balloon_advice(self)
    }
    fn get_next_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySim::get_next_balloon_event_advice(self)
    }
    fn get_current_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySim::get_current_balloon_advice(self)
    }
    fn get_current_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        MySim::get_current_balloon_event_advice(self)
    }
    fn can_u_drive_it(&self) -> bool {
        MySim::can_u_drive_it(self)
    }
    fn enter_u_drive_it(&self) -> bool {
        MySim::enter_u_drive_it(self)
    }
    fn exit_u_drive_it(&self) -> bool {
        MySim::exit_u_drive_it(self)
    }
    fn create_dispatch_tool(&self) -> bool {
        MySim::create_dispatch_tool(self)
    }
    fn activate_lua_context(&self) -> bool {
        MySim::activate_lua_context(self)
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-02b: disaster events, dispatch tool and U-Drive-It of the sim.
//
// Differences from the original game in this part:
// - Unlike the original game, the advice subject of the Do* functions comes from
//   `advisor_hq::new_advice_subject`,
// which does not fail (the class belongs to the crate); the original's "GetClassObject failed" branch
// does not happen.
// - The pieces that depend on something not yet existing stay in helpers with `todo!`: the automaton's model
//   resource key lookup, the 3D view setup and the services of the tools' Init.

/// Event code pushed when a fire is added.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const EVENT_FIRE_ADDED: i32 = 0xea5e_4e89_u32 as i32;
/// Event code pushed when a pipe bursts.
pub const EVENT_PIPE_BURST: i32 = 0x6a5e_598c;
/// Event code pushed when a tornado occurs.
pub const EVENT_TORNADO: i32 = 0x0a5e_8243;
/// The two disaster kinds accepted by `do_disaster`.
pub const DISASTER_A: u32 = 0xca38_0b06;
pub const DISASTER_B: u32 = 0xc4c9_0997;
/// Event code pushed for disaster A is 0x8ac11a9b; for disaster B it is 0x2ac14492.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const EVENT_DISASTER_A: i32 = 0x8ac1_1a9b_u32 as i32;
pub const EVENT_DISASTER_B: i32 = 0x2ac1_4492;
/// Random-walk pedestrians are created in group `0x4149`, with creation type 2, at position `{0, -100, 0}` and byte `0xff`.
pub const RANDOM_WALK_GROUP: u32 = 0x4149;
pub const RANDOM_WALK_POS: Vector3 = Vector3 { x: 0.0, y: -100.0, z: 0.0 };

impl MySim {
    /// Shared body of the fire, pipe-burst and tornado notifications, which differ only in the event pushed.
    /// Does nothing when the sim is inactive. Otherwise it creates an advice subject, sets its data1 to the distance from the reference point (x0, z0) to (x, z), truncated to an integer, pushes the event, and releases the subject.
    /// The distance is sqrt((z - z0)^2 + (x - x0)^2).
    fn push_distance_event(&self, x: f32, z: f32, event: i32) {
        if self.state.get() == 0 {
            return;
        }
        let subj = crate::advisor_hq::new_advice_subject();
        let loc = self.location.get();
        let dx = x - loc[0];
        let dz = z - loc[2];
        let dx2 = dx * dx;
        let d = (dz * dz + dx2).sqrt();
        subj.set_data1(cvttss2si64_low32(d));
        self.base.push_event(event, Some(&subj));
    }

    /// Fire-added notification; pushes event 0xea5e4e89.
    pub fn do_fire_added(&self, x: f32, z: f32) {
        self.push_distance_event(x, z, EVENT_FIRE_ADDED);
    }

    /// Pipe-burst notification; pushes event 0x6a5e598c.
    pub fn do_pipe_burst(&self, x: f32, z: f32) {
        self.push_distance_event(x, z, EVENT_PIPE_BURST);
    }

    /// Tornado notification; pushes event 0x0a5e8243.
    pub fn do_tornado(&self, x: f32, z: f32) {
        self.push_distance_event(x, z, EVENT_TORNADO);
    }

    /// Only acts when the sim is active and the kind is 0xca380b06 or 0xc4c90997.
    /// Creates an advice subject located at (x, z), converts the cell coordinates to a world position using the city's cell-centre mapping, and sets data1 to the truncated distance from the reference point (x0, z0) to that position.
    /// Pushes the disaster event and releases the subject.
    pub fn do_disaster(&self, kind: u32, x: i32, z: i32) {
        if self.state.get() == 0 || (kind != DISASTER_A && kind != DISASTER_B) {
            return;
        }
        let subj = crate::advisor_hq::new_advice_subject();
        subj.set_location(x.to_f32_lossy(), z.to_f32_lossy());
        let city = ctx().city();
        let (mut px, mut pz) = (0.0f32, 0.0f32);
        city.cell_center_to_position(x, z, &mut px, &mut pz);
        let loc = self.location.get();
        let dx = px - loc[0];
        let dz = pz - loc[2];
        let d = (dx * dx + dz * dz).sqrt();
        subj.set_data1(cvttss2si64_low32(d));
        if kind == DISASTER_B {
            self.base.push_event(EVENT_DISASTER_B, Some(&subj));
        } else {
            self.base.push_event(EVENT_DISASTER_A, Some(&subj));
        }
    }

    /// Only acts when the sim is active and has a job outside the city, in which case it marks the sim.
    pub fn do_neighbor_connection_removed(&self, _x: i32, _z: i32) {
        if self.state.get() == 0 || self.neighbor_job_city.borrow().is_none() {
            return;
        }
        self.put_check_commute_pending(true);
    }

    /// Returns the dispatch tool's pylon-locked flag.
    pub fn dispatch_tool_is_pylon_locked(&self) -> bool {
        self.pylon_locked()
    }

    /// Returns the pylon occupant held by the dispatch tool.
    pub fn dispatch_tool_get_pylon(&self) -> Option<Rc<dyn PylonOccupantInterface>> {
        self.pylon.borrow().clone()
    }

    /// Sets the follow-camera flag of the dispatch; without a dispatch this crashes.
    pub fn dispatch_tool_set_follow_camera(&self, on: bool) {
        let d = self.dispatch.borrow();
        d.as_ref().expect("cSC4MySim +0x328 null").put_udi_grabbed(u8::from(on));
    }

    /// Returns false if there is no terrain. Otherwise returns true only if the terrain altitude at (x, z) is strictly above sea level.
    /// A NaN coordinate gives false.
    pub fn dispatch_tool_can_dispatch(&self, x: f32, z: f32) -> bool {
        let Some(t) = ctx().try_terrain() else { return false };
        let alt = t.get_altitude(x, z);
        let sea = t.get_sea_level();
        alt > sea
    }

    /// Starts from a zeroed key. If the city's pedestrian manager is available, creates a random-walk pedestrian (group `0x4149`, creation type 2, position `{0, -100, 0}`, byte `0xff`).
    /// If the pedestrian was created, the answer becomes its model resource key at index 0. The pedestrian is then removed and released.
    pub fn get_random_walk_model_key(&self) -> PersistResourceKey {
        let mut key = ZERO_KEY;
        let city = ctx().city();
        let Some(pm) = city.get_pedestrian_manager() else { return key };
        let Some(a) = pm.create_automaton(RANDOM_WALK_GROUP, &RANDOM_WALK_POS, 2, &key, None, 0xff, None) else {
            return key;
        };
        let a = a.clone();
        key = automaton_model_resource_key(&a, 0);
        a.remove(true);
        drop(a);
        key
    }

    /// Creates a change-house input tool bound to this sim. If creation fails, returns false.
    /// Otherwise installs the tool via [`install_my_sim_tool`] and returns true. The local reference is dropped at the end.
    pub fn create_change_house_tool(&self) -> bool {
        let ctl = crate::my_sim_input_contro_change_house::MySimInputControlChangeHouse::new().into_rc();
        let me: Rc<dyn MySimInterface> = self.me.upgrade().expect("cSC4MySim vivo");
        if !with_my_sim_tool_services(|svc| ctl.init_with(Some(&me), svc)) {
            return false;
        }
        install_my_sim_tool(ctl)
    }

    /// Same as `CreateChangeHouseTool`, but installs the change-job input control.
    pub fn create_change_job_tool(&self) -> bool {
        let ctl = crate::my_sim_input_contro_change_job::MySimInputControlChangeJob::new().into_rc();
        let me: Rc<dyn MySimInterface> = self.me.upgrade().expect("cSC4MySim vivo");
        if !with_my_sim_tool_services(|svc| ctl.init_with(Some(&me), svc)) {
            return false;
        }
        install_my_sim_tool(ctl)
    }

    /// Returns the dispatch's track handle (`tracking_handle`) when a dispatch exists (`dispatch`),
    /// otherwise the fallback handle stored on the sim.
    pub fn get_track_handle(&self) -> i32 {
        match self.dispatch.borrow().as_ref() {
            Some(d) => d.tracking_handle(),
            None => self.track_handle(),
        }
    }

    /// Returns false when inactive; otherwise delegates to the dispatch's `CanUDriveIt`.
    pub fn can_u_drive_it(&self) -> bool {
        if self.state.get() == 0 {
            return false;
        }
        let d = self.dispatch.borrow().clone();
        d.expect("cSC4MySim +0x328 null").can_u_drive_it()
    }

    /// Requires `can_u_drive_it` to pass, then delegates entry to the dispatch's `EnterUDriveIt`.
    pub fn enter_u_drive_it(&self) -> bool {
        if !MySimInterface::can_u_drive_it(self) {
            return false;
        }
        let d = self.dispatch.borrow().clone();
        d.expect("cSC4MySim +0x328 null").enter_u_drive_it()
    }

    /// Returns false when inactive; otherwise delegates to the dispatch's `ExitUDriveIt`.
    pub fn exit_u_drive_it(&self) -> bool {
        if self.state.get() == 0 {
            return false;
        }
        let d = self.dispatch.borrow().clone();
        d.expect("cSC4MySim +0x328 null").exit_u_drive_it()
    }

    /// Returns this sim's `AdvisorInterface` base subobject (`this + 0x10`).
    pub fn as_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
        Some(self.me.upgrade()? as Rc<dyn AdvisorInterface>)
    }

    /// Returns true for every message type it handles; anything else goes to the advisor base's `DoMessage`.
    /// Tick: when active, with a simulator and not paused (checks `IsPaused`, `IsHiddenPaused`, `IsEmergencyPaused`,
    /// short-circuiting in that order), and `timer_3f8` >= 3: `simulate_balloons(true)` and restart the timer.
    /// 0xab6f3e2d / 0x4b6f3ebf: when `GetData1` equals the id or 0, `CancelViewInput`.
    /// 0x0bb04126: when active (`IsActive`), creates a new change-job input-control dispatch for this sim,
    /// initialises it, and installs it as the 3D view's current input control in mode 2.
    /// 0x0b6f3e27: reads `GetData1` only.
    /// 0x2ba06b99: handled by [`Self::do_dispatch_message`].
    /// 0x4bc42c48: when `GetUnknown` is this sim: `UpdateVariables` and `simulate_balloons(true)`.
    /// 0x26d31ec1: hides the residence and location and turns pylon visibility off.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::AnimationTick(_) => {
                if self.state.get() == 0 {
                    return true;
                }
                let Some(sim) = ctx().try_simulator() else { return true };
                if sim.is_paused() || sim.is_hidden_paused() || sim.is_emergency_paused() {
                    let elapsed = self.timer_3f8.borrow().get_elapsed_time().trunc::<u32>();
                    if elapsed >= 3 {
                        self.simulate_balloons(true);
                        timer_restart(&mut **self.timer_3f8.borrow_mut());
                    }
                }
                true
            }
            msg::CheatNewJob(_) | msg::CheatNewHouse(_) => {
                let d1 = msg.get_data(1).trunc::<i32>();
                if self.base.get_id() == d1 || d1 == 0 {
                    Self::cancel_view_input();
                }
                true
            }
            msg::CheatDispatch(_) => {
                if !MySimInterface::is_active(self) {
                    return true;
                }
                let ctl = new_input_control_dispatch(self);
                if !input_control_dispatch_init(&*ctl) {
                    return true;
                }
                view3d_set_current_view_input_control(&ctl, 2);
                true
            }
            msg::MySimData1Only(_) => {
                msg.get_data(1);
                true
            }
            msg::MySimDispatch(_) => self.do_dispatch_message(msg),
            msg::MySimUpdate(_) => {
                let me = msg.get_unknown();
                let mine = me
                    .as_ref()
                    .is_some_and(|u| Rc::as_ptr(u).cast::<u8>() == std::ptr::from_ref::<Self>(self).cast::<u8>());
                if mine {
                    self.update_variables();
                    self.simulate_balloons(true);
                }
                true
            }
            msg::CityPostInit(_) => {
                MySimInterface::hide_residence(self);
                MySimInterface::hide_location(self);
                MySimInterface::set_pylon_visibility(self, false);
                true
            }
            _ => self.base.do_message(self, msg),
        })
    }

    /// The dispatch subtype is `GetData1`.
    /// 0x2bac4f8f: with a pylon, restart `timer_3e0`. If the pylon-lock flag is set and the current destination is on the pylon, post 0x4bc42c48 to this sim and set dispatch state 1.
    /// 0x4bb33bc0 / 0x4bb33c20: update trip variables with (`GetData3`, `GetData2`, -1, -1, false) and (-1, -1, `GetData3`, `GetData2`, false) respectively; `GetData3` is read before `GetData2`.
    /// 0x4bb7857e: copies the current destination. If it equals the default, sets `state` to 5 unless it is already 1; otherwise sets 4 if it equals the work destination, else 6. Posts 0x4bc42c48.
    /// 0xeb9f4cd4: if the current location equals the default, state 1 becomes 2 with `AnnounceMoveIn` and `state` = 2; if it equals the work destination, state 3. With a pylon, the same as 0x2bac4f8f with state 4.
    /// 0xeb9f4cd0: `PickIdleOffset`.
    /// 0xeb9f4d12: with a pylon, restart `timer_3e0` and, if the pylon-lock flag is set and the destination is on the pylon, SetDispatchState(1). If the destination's flag is set, `FailCommute`; otherwise, if CheckFlags(0x80) holds and `state` == 1, state 2 and `AnnounceMoveIn`.
    /// 0xeb9f4cf4: the work destination. Without an occupant: looks up the neighbouring city through the region and `GetCity` with the stored pair, storing it in `neighbor_job_city` if found; if not found, nothing. Otherwise stores the pair in two fields and the cell in two more fields, zeroes another field, calls `UpdateVariables`, pushes event 0xaa3e6ab1 with 0, and releases the job. With an occupant: the building of the lot from the lot manager's `GetLot(cell, false)` (a null lot is not guarded) via `GetBuilding` becomes the job. If not null, sets the cell fields, zeroes another field, releases `neighbor_job_city`, and calls `UpdateVariables` and `PushEvent`.
    fn do_dispatch_message(&self, msg: &MessageRef) -> bool {
        let disp = || self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
        let sub = msg.get_data(1).trunc::<u32>();
        let pylon_tail = |state: u32, post: bool| {
            let Some(p) = self.pylon.borrow().clone() else { return };
            timer_restart(&mut **self.timer_3e0.borrow_mut());
            if !self.pylon_locked() {
                return;
            }
            let d = disp();
            let occ = d.get_current_destination().borrow().occupant.clone();
            if !self.is_pylon_location(occ.as_ref()) {
                return;
            }
            if post {
                self.post_message2(MSG_MY_SIM_UPDATE);
            }
            p.set_dispatch_state(DispatchManagerDispatchState(state));
        };
        match sub {
            DISPATCH_PYLON_ARRIVED => pylon_tail(1, true),
            DISPATCH_TRIP_STATE => {
                let a = msg.get_data(3).trunc::<i32>();
                let b = msg.get_data(2).trunc::<i32>();
                self.update_trip_variables(a, b, -1, -1, false);
            }
            DISPATCH_TRIP_TRAVEL => {
                let a = msg.get_data(3).trunc::<i32>();
                let b = msg.get_data(2).trunc::<i32>();
                self.update_trip_variables(-1, -1, a, b, false);
            }
            DISPATCH_DEPARTED => {
                let d = disp();
                let l = d.get_current_destination().borrow().clone();
                if l.eq_loc(&d.get_current_default_destination().borrow()) {
                    if self.state.get() != 1 {
                        self.state.set(5);
                    }
                } else {
                    let commute = l.eq_loc(&d.get_current_commute_destination().borrow());
                    self.state.set(if commute { 4 } else { 6 });
                }
                self.post_message2(MSG_MY_SIM_UPDATE);
                drop(l);
            }
            DISPATCH_ARRIVED => {
                let d = disp();
                let at_home = d.get_current_location().borrow().eq_loc(&d.get_current_default_destination().borrow());
                if at_home {
                    if self.state.get() == 1 {
                        self.state.set(2);
                        MySimInterface::announce_move_in(self);
                    }
                    self.state.set(2);
                } else if d.get_current_location().borrow().eq_loc(&d.get_current_commute_destination().borrow()) {
                    self.state.set(3);
                }
                pylon_tail(4, true);
            }
            DISPATCH_IDLE => {
                self.pick_idle_offset();
            }
            DISPATCH_FAILED => {
                pylon_tail(1, false);
                let d = disp();
                let f21 = d.get_current_destination().borrow().is_commute;
                if f21 == 0 {
                    if d.check_flags(0x80) && self.state.get() == 1 {
                        self.state.set(2);
                        MySimInterface::announce_move_in(self);
                    }
                } else {
                    self.fail_commute();
                }
            }
            DISPATCH_COMMUTE => {
                let d = disp();
                let l = d.get_current_commute_destination().borrow().clone();
                match l.occupant.clone() {
                    None => {
                        let (cx, cz, rx, rz) = (l.cell_x, l.cell_z, l.neighbor_city_x, l.neighbor_city_z);
                        let app = ctx().sc4();
                        let region = app.get_region().expect("GetRegion: the original does not test");
                        if let Some(city) = region.get_city(rx, rz) {
                            *self.neighbor_job_city.borrow_mut() = Some(city);
                        }
                        if self.neighbor_job_city.borrow().is_none() {
                            return true;
                        }
                        self.put_job_region_x(rx);
                        self.put_job_region_z(rz);
                        self.put_job_cell_x(cx);
                        self.put_job_cell_z(cz);
                        self.put_unemployed_days(0);
                        self.update_variables();
                        AdvisorInterface::push_event(self, EVENT_NEW_JOB, None);
                        let old = self.job.borrow_mut().take();
                        drop(old);
                    }
                    Some(occ) => {
                        let (cx, cz) = (l.cell_x, l.cell_z);
                        let lm = ctx().lot_manager();
                        let lot = lm.get_lot(cx, cz, false).expect("GetLot null: the original crashes");
                        let b = lot.get_building();
                        let old = std::mem::replace(&mut *self.job.borrow_mut(), b);
                        drop(old);
                        if self.job.borrow().is_some() {
                            self.put_job_cell_x(cx);
                            self.put_job_cell_z(cz);
                            self.put_unemployed_days(0);
                            let old = self.neighbor_job_city.borrow_mut().take();
                            drop(old);
                            self.update_variables();
                            AdvisorInterface::push_event(self, EVENT_NEW_JOB, None);
                        }
                        drop(occ);
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Restarts the timer `timer_3f8`. If the advisor base `Init` fails, returns false. Sets `lua` to the scripting context of the city's advisor system (from `ghost_effect`, `GetScriptingContext`).
    /// Creates the three strings (the first empty; the next two from the My Sim string group, ids 0xaa665d3e and 0x0a665d4c), only when they are null.
    /// When active: creates and initialises the dispatch if missing. With a house, the house's occupant lot is stored (`AsOccupant`). Without a job and with the pair set, `neighbor_job_city` becomes the neighbouring city (only if found) and a flag is set to 1; otherwise `neighbor_job_city` is released. If the dispatch was created just now, the house's location becomes the default destination and `ChangeJob` is called with the job.
    /// Calls `UpdateVariables` and `ActivateLuaContext`. Always calls `init_balloons` and `InitFromTuning`, then returns true.
    pub fn init(&self, index: i32) -> bool {
        timer_restart(&mut **self.timer_3f8.borrow_mut());
        if !self.base.init(self, index) {
            return false;
        }
        let city = ctx().city();
        let sys = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
        let lua = sys.get_scripting_context();
        *self.lua.borrow_mut() = lua;
        if self.default_name.borrow().is_none() {
            *self.default_name.borrow_mut() = Some(EngineString::new());
        }
        if self.jobless_name.borrow().is_none() {
            let mut s = EngineString::new();
            ::av_lib::sl_string::load_string(&mut s, MY_SIM_STRING_GROUP, STR_JOBLESS_NAME, None);
            *self.jobless_name.borrow_mut() = Some(s);
        }
        if self.retired_name.borrow().is_none() {
            let mut s = EngineString::new();
            ::av_lib::sl_string::load_string(&mut s, MY_SIM_STRING_GROUP, STR_RETIRED_NAME, None);
            *self.retired_name.borrow_mut() = Some(s);
        }
        if self.state.get() != 0 {
            let had = self.dispatch.borrow().is_some();
            if !had {
                let me = self.me.upgrade().expect("cSC4MySim vivo");
                let d = crate::my_sim_dispatch::MySimDispatch::new(Some(&me));
                let old = self.dispatch.borrow_mut().replace(d);
                drop(old);
                let d = self.dispatch.borrow().clone().expect("+0x328");
                d.init();
            }
            if let Some(r) = self.residence.borrow().clone() {
                let lm = ctx().lot_manager();
                let lot = lm.get_occupant_lot(Some(&r.as_occupant()));
                *self.home_lot.borrow_mut() = lot;
            }
            if self.job.borrow().is_some() || (self.job_region_x() == 0 && self.job_region_z() == 0) {
                let old = self.neighbor_job_city.borrow_mut().take();
                drop(old);
            } else {
                let app = ctx().sc4();
                let region = app.get_region().expect("GetRegion: the original does not test");
                if let Some(c) = region.get_city(self.job_region_x(), self.job_region_z()) {
                    *self.neighbor_job_city.borrow_mut() = Some(c);
                }
                self.put_check_commute_pending(true);
            }
            if !had {
                let mut l = crate::my_sim_dispatch::Location::new();
                if let Some(r) = self.residence.borrow().clone() {
                    l.set_by_occupant(Some(&r.as_occupant()));
                    let d = self.dispatch.borrow().clone().expect("+0x328");
                    d.set_default_destination(&l);
                }
                let job = self.job.borrow().clone();
                if let Some(j) = job {
                    MySimInterface::change_job(self, Some(&j));
                }
                drop(l);
            }
            self.update_variables();
            MySimInterface::activate_lua_context(self);
        }
        self.init_balloons();
        self.init_from_tuning();
        true
    }

    /// If the registry node is present: removes it from the game data registry, removes this from the tickable list, shuts down and releases the dispatch and the balloon window proc, removes the six notifications, and clears it.
    /// Then releases in order: the strings, house, the house occupant lot, job, `neighbor_job_city`; clears the pair.
    /// With a balloon, hides the residence and releases it; removes item 0 from `followed_automaton` (`Remove(0)`); releases `home_name`, `job_name`, `job_title`, two more fields and `personal_name`; calls `RemoveHomeSound`; unrefs the Lua table and clears it; clears another map field; releases two more fields; releases the strings again; releases `lua` and `ghost_effect` and the view input control.
    /// Sets `state` to 0. Shuts down, releases and clears the pylon, sets the pylon lock flag to 0, clears the two flags together as a u16, and runs the advisor base `Shutdown`.
    pub fn shutdown(&self) -> bool {
        if self.balloons_initialized() {
            self.unregister_game_data();
            if let Some(atm) = ::av_lib::sl_accessor::atm_typed() {
                atm.remove_tickable_object(self.target().as_ref(), 255);
            }
            let d = self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
            d.shutdown();
            drop(d);
            let old = self.dispatch.borrow_mut().take();
            drop(old);
            let w = self.balloon_win_proc.borrow().clone().expect("cSC4MySim +0x3a0 null: the original does not test");
            w.shutdown();
            drop(w);
            let old = self.balloon_win_proc.borrow_mut().take();
            drop(old);
            let ms2 = sl_ms2().expect("SL::spMS2: the original does not test");
            let t = self.target().expect("this+0x20");
            MY_SIM_MESSAGES.remove(&*ms2, &t);
            self.put_balloons_initialized(false);
        }
        for c in [&self.default_name, &self.jobless_name, &self.retired_name] {
            let old = c.borrow_mut().take();
            drop(old);
        }
        let old = self.residence.borrow_mut().take();
        drop(old);
        let old = self.home_lot.borrow_mut().take();
        drop(old);
        let old = self.job.borrow_mut().take();
        drop(old);
        let old = self.neighbor_job_city.borrow_mut().take();
        drop(old);
        self.put_job_region_x(0);
        self.put_job_region_z(0);
        if self.callout.borrow().is_some() {
            self.hide_residence();
            let old = self.callout.borrow_mut().take();
            drop(old);
        }
        // The borrow ends before the body releases the slot (if-let keeps it alive).
        let held = self.followed_automaton.borrow().clone();
        if let Some(e) = held {
            remove_f1a0(&*e);
            let old = self.followed_automaton.borrow_mut().take();
            drop(old);
        }
        for c in [&self.home_name, &self.job_name, &self.job_title, &self.job_city_name, &self.personal_name] {
            let old = c.borrow_mut().take();
            drop(old);
        }
        self.remove_home_sound();
        if self.lua_table_ref() != 0 {
            let lua = self.lua.borrow().clone().expect("+0x2f8 null: the original does not test");
            lua.unref(self.lua_table_ref());
            self.put_lua_table_ref(0);
        }
        let old = self.local_buildings.borrow_mut().take();
        drop(old);
        for c in [&self.unknown_278, &self.unknown_280] {
            let old = c.borrow_mut().take();
            drop(old);
        }
        for c in [&self.default_name, &self.retired_name, &self.jobless_name] {
            let old = c.borrow_mut().take();
            drop(old);
        }
        let old = self.lua.borrow_mut().take();
        drop(old);
        let old = self.ghost_effect.borrow_mut().take();
        drop(old);
        let old = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow_mut().take());
        drop(old);
        self.state.set(0);
        // The borrow ends before the body releases the slot (if-let keeps it alive).
        let held = self.pylon.borrow().clone();
        if let Some(p) = held {
            p.shutdown();
            let old = self.pylon.borrow_mut().take();
            drop(old);
            self.put_pylon_locked(false);
        }
        self.put_dispatch_tool_active(false);
        self.put_pylon_locked(false);
        self.base.shutdown(self)
    }

    /// Reads the version (u16) and the active flag (u8, into `state`). When active, reads the fields written by `write`, in order; the house and job are released first.
    /// Version fields: 11 to 14 discard five i32 values; 15 and later read the keys `key_3c0` and `key_3cc`; 17 and later read the bitmaps `ped_button_bitmap` and `car_button_bitmap`; 14 and later read the bool for the pylon lock flag; 16 and later read one more i32.
    /// 12 and later: read the dispatch (not null-checked). 13 and later: shut down and release the dispatch (released twice, the second time already null), then read the serializable 0xeb8b6f9a. 12 and later: read `timer_3e0` and a bool saying whether to read the pylon (serializable 0xc9b6d7d6, with the old one released first). Below 12, the dispatch is dropped.
    /// Always finishes with the advisor base's `Read`.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let su = s;
        let u8_ = |c: &dyn Fn(u8)| {
            let mut v = 0u8;
            s.get_uint8(&mut v);
            c(v);
        };
        let u32_ = |c: &dyn Fn(u32)| {
            let mut v = 0u32;
            s.get_uint32(&mut v);
            c(v);
        };
        let i32_ = |c: &dyn Fn(i32)| {
            let mut v = 0i32;
            s.get_sint32(&mut v);
            c(v);
        };
        let f32_ = |v: &mut f32| {
            s.get_float32(v);
        };
        let bool_ = |c: &dyn Fn(bool)| {
            let mut v = 0u8;
            s.get_uint8(&mut v);
            c(v != 0);
        };
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        let mut active = 0u8;
        s.get_uint8(&mut active);
        self.state.set(i32::from(active));
        if active != 0 {
            u8_(&|v| self.put_slot(v));
            let old = self.residence.borrow_mut().take();
            drop(old);
            let r = ::av_lib::load_save::read_serializable::<dyn BuildingOccupantInterface>(su, false).ok().flatten();
            *self.residence.borrow_mut() = r;
            u32_(&|v| self.put_home_cell_x(v));
            u32_(&|v| self.put_home_cell_z(v));
            let old = self.job.borrow_mut().take();
            drop(old);
            let j = ::av_lib::load_save::read_serializable::<dyn BuildingOccupantInterface>(su, false).ok().flatten();
            *self.job.borrow_mut() = j;
            i32_(&|v| self.put_job_region_x(v));
            i32_(&|v| self.put_job_region_z(v));
            i32_(&|v| self.put_job_cell_x(v));
            i32_(&|v| self.put_job_cell_z(v));
            u32_(&|v| self.put_unemployed_days(v));
            ::av_lib::load_save_help::read_resource_key(s, &mut self.vehicle_key.borrow_mut());
            let mut w = 0u8;
            s.get_uint8(&mut w);
            self.put_wealth(i32::from(w));
            let mut g = 0u16;
            s.get_uint16(&mut g);
            self.put_generation(g);
            u8_(&|v| self.put_sign(v));
            bool_(&|v| self.is_male.set(v));
            s.get_gz_str(&mut self.bio.borrow_mut());
            u8_(&|v| self.age.set(v));
            u8_(&|v| self.put_birth_month(v));
            let mut b = 0u32;
            s.get_uint32(&mut b);
            self.bitmap_id.set(b.cast_signed());
            s.get_gz_str(&mut self.bitmap_file.borrow_mut());
            u32_(&|v| self.put_commute_time(v));
            bool_(&|v| self.put_retired(v));
            u32_(&|v| self.put_last_local_disaster(v));
            let mut loc = self.location.get();
            loc.iter_mut().for_each(f32_);
            self.location.set(loc);
            u8_(&|v| self.put_eq_ring_cursor(v));
            let mut v = self.delta_eq();
            f32_(&mut v);
            self.put_delta_eq(v);
            let mut a = self.eq_ring();
            a.iter_mut().for_each(f32_);
            self.put_eq_ring(a);
            u8_(&|v| self.put_hq_ring_cursor(v));
            let mut v = self.delta_hq();
            f32_(&mut v);
            self.put_delta_hq(v);
            let mut a = self.hq_ring();
            a.iter_mut().for_each(f32_);
            self.put_hq_ring(a);
            if ver >= 11 {
                if ver <= 14 {
                    let mut tmp = 0i32;
                    for _ in 0..5 {
                        s.get_sint32(&mut tmp);
                    }
                } else {
                    ::av_lib::load_save_help::read_resource_key(s, &mut self.key_3c0.borrow_mut());
                    ::av_lib::load_save_help::read_resource_key(s, &mut self.key_3cc.borrow_mut());
                }
                if ver >= 17 {
                    i32_(&|v| self.put_ped_button_bitmap(v));
                    i32_(&|v| self.put_car_button_bitmap(v));
                }
                if ver >= 12 {
                    if ver == 12 {
                        let d =
                            self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
                        d.read(s);
                    } else {
                        // The borrow ends before the body releases the slot (if-let keeps it alive).
                        let held = self.dispatch.borrow().clone();
                        if let Some(d) = held {
                            d.shutdown();
                            let old = self.dispatch.borrow_mut().take();
                            drop(old);
                        }
                        let d = ::av_lib::load_save::read_serializable_as::<crate::my_sim_dispatch::MySimDispatch>(
                            su,
                            IID_MY_SIM_DISPATCH,
                            false,
                        )
                        .ok()
                        .flatten();
                        *self.dispatch.borrow_mut() = d;
                    }
                    ::av_lib::load_save_help::read_rz_timer(s, &mut **self.timer_3e0.borrow_mut());
                    let mut has = 0u8;
                    s.get_uint8(&mut has);
                    if has != 0 {
                        let old = self.pylon.borrow_mut().take();
                        drop(old);
                        let p = ::av_lib::load_save::read_serializable::<dyn PylonOccupantInterface>(su, false)
                            .ok()
                            .flatten();
                        *self.pylon.borrow_mut() = p;
                    }
                } else {
                    let old = self.dispatch.borrow_mut().take();
                    drop(old);
                }
            } else {
                let old = self.dispatch.borrow_mut().take();
                drop(old);
            }
            if ver >= 14 {
                bool_(&|v| self.put_pylon_locked(v));
                if ver >= 16 {
                    i32_(&|v| self.put_last_player_trip_day(v));
                }
            }
        }
        self.base.read(s)
    }

    /// Returns `outer_target` as a message target (the object itself, which answers messages).
    pub(crate) fn target(&self) -> Option<framework::message2::TargetRef> {
        if let Some(outer) = self.outer_target.borrow().as_ref() {
            return outer.upgrade();
        }
        Some(self.me.upgrade()? as framework::message2::TargetRef)
    }

    /// Sets the outer target of the derived class that embeds this base (see `outer_target`).
    pub fn set_outer_target(&self, t: Weak<dyn framework::message2::MessageTarget2Interface>) {
        *self.outer_target.borrow_mut() = Some(t);
    }

    /// Counterpart of `register_game_data`: during shutdown, fetches the game data registry service through the framework, then queries the interface on `this` and the registry's matching slot.
    fn unregister_game_data(&self) {
        if let Some(reg) = av_iface::services::ctx().try_game_data_registry() {
            let me: Option<Rc<dyn Object>> = self.me.upgrade().map(|m| m as Rc<dyn Object>);
            reg.remove_child_entry(me.as_ref());
        }
    }
}

/// Message-target interface implementation for this type; slot 3 is `DoMessage`.
impl framework::message2::MessageTarget2Interface for MySim {
    fn do_message(&self, msg: &MessageRef) -> bool {
        MySim::do_message(self, msg)
    }
}

/// During shutdown, calls `Remove(0)` on the automaton collection, which is the automaton's remove call.
fn remove_f1a0(e: &dyn AutomatonInterface) {
    e.remove(false);
}

/// Message types handled by `DoMessage` and sent during shutdown.
pub const MSG_MY_SIM_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
pub const MSG_MY_SIM_CANCEL_A: u32 = <msg::CheatNewJob as MessageId>::ID;
pub const MSG_MY_SIM_CANCEL_B: u32 = <msg::CheatNewHouse as MessageId>::ID;
pub const MSG_MY_SIM_DISPATCH_TOOL: u32 = <msg::CheatDispatch as MessageId>::ID;
pub const MSG_MY_SIM_DATA1_ONLY: u32 = <msg::MySimData1Only as MessageId>::ID;
pub const MSG_MY_SIM_DISPATCH_NOTIFY: u32 = <msg::MySimDispatch as MessageId>::ID;
pub const MSG_MY_SIM_UPDATE: u32 = <msg::MySimUpdate as MessageId>::ID;
pub const MSG_MY_SIM_HIDE: u32 = <msg::CityPostInit as MessageId>::ID;
/// The six message types the `MySim` subscribes to in `init_balloons` and cancels in Shutdown, in order.
pub const MY_SIM_MESSAGES: Subscriptions = subscriptions![
    msg::MySimData1Only,
    msg::CheatNewJob,
    msg::CheatNewHouse,
    msg::CheatDispatch,
    msg::MySimUpdate,
    msg::CityPostInit,
];
/// Subtypes (`GetData1`) of 0x2ba06b99 in `DoMessage`.
pub const DISPATCH_PYLON_ARRIVED: u32 = 732707215;
pub const DISPATCH_TRIP_STATE: u32 = 1270009792;
pub const DISPATCH_TRIP_TRAVEL: u32 = 1270009888;
pub const DISPATCH_DEPARTED: u32 = 1270291070;
pub const DISPATCH_ARRIVED: u32 = 3953159124;
pub const DISPATCH_IDLE: u32 = 3953159120;
pub const DISPATCH_FAILED: u32 = 3953159186;
pub const DISPATCH_COMMUTE: u32 = 3953159156;
/// Event id pushed from `DoMessage` when a new job arrives.
pub const EVENT_NEW_JOB: i32 = -1438721103;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const STR_JOBLESS_NAME: u32 = (-1436132034i32) as u32;
pub const STR_RETIRED_NAME: u32 = 174480716;
/// Interface id used by the read path to look up the dispatch object when reading serialized state.
pub const IID_MY_SIM_DISPATCH: u32 = 0xeb8b6f9a;

/// Model resource key of an automaton: returns the key at the given index if present, otherwise the zeroed key. No derived class overrides this, so the base behaviour applies, reached through the automaton's interface.
fn automaton_model_resource_key(a: &Rc<dyn AutomatonInterface>, idx: i32) -> PersistResourceKey {
    ::av_automata::automata::automaton_class(a).automaton().get_model_resource_key(idx)
}

/// Services needed by the tools' `Init` to create the script window: only the UI script service is required. Without it, creating the window from script fails.
fn with_my_sim_tool_services<R>(f: impl FnOnce(&::av_lib::utility::UtilityServices<'_>) -> R) -> R {
    let ui = ::av_lib::utility::ui_script_service();
    let svc = ::av_lib::utility::UtilityServices { ui_script: ui.as_deref(), ..Default::default() };
    f(&svc)
}

/// Common tail of the house and job tool creators: sets the view's current input control (result ignored). If the control differs from the sim's control, swaps them, adding a reference to the new one and releasing the old. Returns true.
fn install_my_sim_tool(ctl: Rc<dyn ViewInputControlInterface>) -> bool {
    view3d_set_current_view_input_control(&ctl, 2);
    let same = MSP_VIEW_INPUT_CONTROL.with(|m| same_control(m.borrow().as_ref(), Some(&ctl)));
    if !same {
        let old = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow_mut().replace(ctl));
        drop(old);
    }
    true
}

/// Sets the current view input control on the 3D view with the given op. Callers do not test for null.
fn view3d_set_current_view_input_control(ctl: &Rc<dyn ViewInputControlInterface>, op: u32) -> bool {
    let view = ctx().view3d();
    view.set_current_view_input_control(Some(ctl), View3DWin_ViewInputControlStackOperation(op))
}

/// `SL::spSC4` as the `AppUtil` of `GetPopupModalDialogsEnabled` and of AutoGamePause.
struct DialogApp(Rc<dyn ApplicationInterface>);
impl ::av_lib::utility::AppUtil for DialogApp {
    fn get_popup_dialogs_enabled(&self) -> bool {
        ::av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        ::av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}

/// `SL::spSimulator` as the `SimulatorPause` of AutoGamePause.
struct DialogSim(Rc<dyn SimulatorInterface>);
impl ::av_lib::utility::SimulatorPause for DialogSim {
    fn hidden_pause(&self) {
        ::av_lib::utility::SimulatorPause::hidden_pause(&*self.0);
    }
    fn hidden_resume(&self) {
        ::av_lib::utility::SimulatorPause::hidden_resume(&*self.0);
    }
}

/// Shows a generic notification dialog with the given title and text, using the sim, simulator, script and window-manager services. With popups disabled, returns false before asking for the window manager.
fn my_sim_notification_dialog(title: &EngineString, text: &EngineString) -> bool {
    let app = ctx().try_sc4().map(DialogApp);
    let sim = ctx().try_simulator().map(DialogSim);
    let ui = ::av_lib::utility::ui_script_service();
    let util = ::av_lib::utility::UtilityServices {
        ui_script: ui.as_deref(),
        sim: sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
        app: app.as_ref().map(|a| a as &dyn ::av_lib::utility::AppUtil),
        ..Default::default()
    };
    if !::av_lib::utility::get_popup_modal_dialogs_enabled(&util) {
        return false;
    }
    let wm = av_win::services::wm().expect("RZ::WM()");
    let svc = crate::n_ui::DialogServices { util, wm: &wm };
    crate::n_ui::generic_notification_dialog(&svc, title, text)
}

/// Pointer equality between two controls (null == null), like the original's `cmp`s.
fn same_control(a: Option<&Rc<dyn ViewInputControlInterface>>, b: Option<&Rc<dyn ViewInputControlInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

impl crate::advisor::AdvisorClass for MySim {
    /// Daily simulation step.
    fn simulate_day(&self) {
        MySim::simulate_day(self);
    }
    /// Monthly simulation step.
    fn simulate_month(&self) {
        MySim::simulate_month(self);
    }
    /// Day-event simulation step.
    fn simulate_day_events(&self) {
        MySim::simulate_day_events(self);
    }
}

impl AdvisorInterface for MySim {
    fn as_my_sim(&self) -> Option<Rc<dyn MySimInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MySimInterface>)
    }
    /// Initialises the sim with the given argument. Called from another card.
    fn init(&self, index: i32) -> bool {
        MySim::init(self, index)
    }
    /// Shuts the sim down. Called from another card.
    fn shutdown(&self) -> bool {
        MySim::shutdown(self)
    }
    framework::delegate! { to self.base;
        fn get_id(&self) -> i32;
        fn get_name(&self) -> EngineString;
        fn set_name(&self, name: &EngineString);
    }
    fn get_personal_name(&self) -> EngineString {
        MySim::get_personal_name(self)
    }
    fn set_personal_name(&self, name: &EngineString) {
        self.base.set_personal_name(name);
    }
    fn get_current_advices(&self) -> CurrentAdvices {
        self.base.get_current_advices()
    }
    fn get_current_advices_nonconst(&self) -> CurrentAdvices {
        self.base.get_current_advices()
    }
    fn get_advice_by_guid(&self, guid: i32) -> Option<Rc<dyn AdviceInterface>> {
        self.base.get_advice_by_guid(guid)
    }
    fn get_advice_by_session_id(&self, id: i32) -> Option<Rc<dyn AdviceInterface>> {
        self.base.get_advice_by_session_id(id)
    }
    fn simulate(&self, kind: i32) -> bool {
        self.base.simulate(self, kind)
    }
    framework::delegate! { to self.base;
        fn get_head_anim_count(&self, male: bool) -> usize;
        fn set_head_anim(&self, male: bool, index: i32) -> bool;
        fn get_head_anim_id(&self, field: i32) -> i32;
        fn push_event(&self, id: i32, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool;
    }
    fn command_would_trigger(&self, command: u32) -> bool {
        MySim::command_would_trigger(self, command)
    }
    fn retire_advice(&self, advice: Option<&Rc<dyn AdviceInterface>>) -> bool {
        self.base.retire_advice(advice)
    }
}

impl Serializable for MySim {
    fn write(&self, ostream: &dyn OStream) -> bool {
        MySim::write(self, ostream)
    }
    /// Reads the sim's state from the stream. Called from another card.
    fn read(&self, istream: &dyn IStream) -> bool {
        MySim::read(self, istream)
    }
    framework::gzclsid! {
        /// Class id of this type: 0x4a1dbbbf.
        return CLSID_MY_SIM
    }
}

// Constructor, the My Sim Lua table (create, quick and trip variables) and the home sound.
// Differences from the original in this part:
// - Unlike the original game, the timer restart is not a method on `TimerStream` here:
//   `timer_restart` does a reset followed by a start, which gives the same state with one clock read.
// - Unlike the original game, the concrete timer type is not reachable from here: the constructor
//   receives three ready timers, and a 5-unit timer becomes a reset followed by setting its units to 5.

/// Message id posted by the trip variable update.
pub const MSG_MY_SIM_TRIP_UPDATE: u32 = <msg::MySimTripUpdate as MessageId>::ID;
/// Event id pushed by the trip variable update when the transit switch changes.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const EVENT_TRIP_TRANSIT_SWITCH: i32 = 0xec10_7df9_u32 as i32;
/// `PlayHomeSound` of `UpdateTripVariables`: `isMale == 0 ? 1784656193 : 710909148`.
pub const HOME_SOUND_FEMALE: u32 = 1_784_656_193;
pub const HOME_SOUND_MALE: u32 = 710_909_148;
/// Key of the house sound property is 0xc977c5366534284a, with the instance taken from the argument.
pub const HOME_SOUND_TYPE: u32 = 0x6534_284a;
pub const HOME_SOUND_GROUP: u32 = 0xc977_c536;
/// `IsOccupantGroup` of the landmark (`UpdateTripVariables`: `5386`).
pub const LANDMARK_GROUP: u32 = 0x150a;
/// `GetBudgetItemForPurpose` of the landmark (`-1436981492`).
pub const LANDMARK_BUDGET_PURPOSE: u32 = 0xaa59_670c;
/// `GetID` of the "fire" (`1646058035`) and "riot" (`-902296826`) disasters nearby.
pub const DISASTER_ID_FIRE: u32 = 0x621c_da33;
pub const DISASTER_ID_RIOT: u32 = 0xca38_0b06;
/// The last trip type when no type is known is 255.0. The table entry pairs it with 2.0.
pub const LAST_TRIP_TYPE_NONE: f64 = 255.0;

/// Restarts the timer: records the current clock, zeroes the accumulated time and leaves it running, whatever its prior state. It is implemented as a reset followed by a start, using one clock read. A stopped timer used to stay stopped here, and a running one read the clock twice. The clock reads count in the deterministic schedule, since loading a city makes one in each sim init.
fn timer_restart(t: &mut dyn TimerStream) {
    t.reset();
    t.start();
}

impl MySim {
    /// Creates the base advisor with everything zeroed except generation = 1, male = 1, local area = 7 and a default of -1 in the last field. The random generator is seeded with -1, from time and clock. The three timers are created with 5 units each, and the dispatch object is created with a reference to this sim. The third timer is started.
    /// Factory: allocates the sim and builds it with three real 5-unit timers over the rz clock.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new(new_rz_timers())
    }

    pub fn new(timers: [Box<dyn TimerStream>; 3]) -> Rc<Self> {
        let s = Self::blank(timers);
        s.put_generation(1);
        s.is_male.set(true);
        s.put_local_area_size(7);
        s.put_last_trip_update_day(-1);
        *s.random.borrow_mut() = framework::random::Random::new(u32::MAX);
        for t in [&s.timer_3e0, &s.timer_3f8, &s.timer_418] {
            let mut t = t.borrow_mut();
            t.reset();
            t.set_units(5);
        }
        let d = crate::my_sim_dispatch::MySimDispatch::new(Some(&s));
        let old = s.dispatch.borrow_mut().replace(d);
        drop(old);
        s.timer_418.borrow_mut().start();
        s
    }

    /// Creates the Lua table if the script context exists; otherwise does nothing. Creates a new table, stores a reference to it, and updates the trip variables with all -1 and force.
    pub fn create_lua_table(&self) {
        let Some(lua) = self.lua.borrow().clone() else { return };
        lua.new_table();
        let r = lua.ref_(1);
        self.put_lua_table_ref(r);
        self.update_trip_variables(-1, -1, -1, -1, true);
    }

    /// Refreshes the quick-variable fields of the Lua table. Creates the table first if missing, and does nothing without a script context. Fetches the table reference and sets state, age (u8), wealth, generation (u16), retired (i8), zodiac (u8), `is_male` (i8), `last_local_disaster` (u32), the home and job location fields, and name (a copy of the personal name). Pops the reference afterwards.
    pub fn update_quick_variables(&self) {
        if self.lua_table_ref() == 0 {
            self.create_lua_table();
        }
        let Some(lua) = self.lua.borrow().clone() else { return };
        lua.get_ref(self.lua_table_ref());
        let num = |k: &str, v: f64| {
            lua.push_string(k);
            lua.push_number(v);
            lua.set_table(-3);
        };
        num("state", f64::from(self.state.get()));
        num("age", f64::from(self.age.get()));
        num("wealth", f64::from(self.wealth()));
        num("generation", f64::from(self.generation()));
        num("retired", f64::from(i8::from(self.retired())));
        num("zodiac", f64::from(self.sign()));
        num("is_male", f64::from(i8::from(self.is_male.get())));
        num("last_local_disaster", f64::from(self.last_local_disaster()));
        let home = self.residence.borrow().clone();
        set_table_building(&*lua, "home_location", home.as_ref());
        let job = self.job.borrow().clone();
        set_table_building(&*lua, "job_location", job.as_ref());
        let name = AdvisorInterface::get_personal_name(self);
        let copy = EngineString::from_str(name.as_str());
        set_table_string(&*lua, "name", &copy);
        lua.pop(1);
    }

    /// Plays the home sound. If requesting playback is refused, does nothing. Otherwise removes the current home sound, releases the old prop, and creates a generic prop with key {0x6534284a, 0xc977c536, sound}. If created, places it at the sim's position and inserts it as an occupant of the city's occupant manager.
    pub fn play_home_sound(&self, sound: u32) {
        if !self.request_to_play_sound() {
            return;
        }
        self.remove_home_sound();
        let mut key = PersistResourceKey { type_id: HOME_SOUND_TYPE, group_id: HOME_SOUND_GROUP, instance_id: sound };
        let pm = ctx().prop_manager();
        let old = self.home_sound.borrow_mut().take();
        drop(old);
        let mut out = None;
        let ok = pm.create_generic_prop(&mut key, &mut out);
        *self.home_sound.borrow_mut() = out;
        if !ok {
            return;
        }
        let p = self.home_sound.borrow().clone().expect("CreateGenericProp true without prop");
        p.as_occupant().expect("AsOccupant").set_position(&self.location.get());
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager: the original does not test");
        om.insert_occupant(p.as_occupant().as_ref(), 0);
    }

    /// Posts a standard message of the given type with zeroed data and this sim as sender, via the message service, with the flag set to false. Does nothing if the service is absent.
    fn post_message2(&self, msg_type: u32) {
        let Some(ms2) = sl_ms2() else { return };
        let msg = StandardMessage::new();
        msg.set_type(msg_type);
        for i in 1..=4 {
            msg.set_data(i, 0);
        }
        msg.set_unknown(
            self.me
                .upgrade()
                .map(|r| framework::concrete_slot::published::<dyn av_iface::MySimInterface>(r) as Rc<dyn Object>),
        );
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
    }

    /// Updates the trip's Lua table. `state` and `old_state` are dispatch states, `travel` and `old_travel` are transport types, and `force` updates everything.
    /// - Does nothing without a script service, without a table, or when the sim is inactive. Otherwise gets the table's top and reference.
    /// - If the state changed (or forced), sets `trip_in_transit` (state 2) and `trip_at_location` (state 3). In state 3: at the default destination, sets the sim's state to 2 and announces move-in if it was 1, otherwise plays the home sound (`710909148` if male, else `1784656193`). On the route, sets the state to 3. Otherwise, if the pylon is locked and the destination is on it, posts message 0x4bc3e748, sets dispatch state 4 and restarts the timer. Then updates the quick variables. The `destination_subject` is the destination in state 2, or in state 3 the current location when it is off the route and off the default destination.
    /// - If the transport changed (values differ and their XOR is not 0x100, or forced), sets `trip_at_transit_switch` (flag 16) and `trip_idle` (flag 1). If the old travel is negative and the new one is not, pushes event 0xec107df9 with no data. Sets `trip_on_*` or `trip_in_car`, and `last_trip_type` (255 when no type is known). The state-changed flag slot is reused by the 1.0 of `trip_on_bus` and zeroed at the end of the block, so the final post is not sent.
    /// - With the traffic, pollution and crime sims: at the current location (copied; forced uses cell 0,0), in transit or forced, reads the grid values at the position. Traffic is read only when not idle or forced. For forced state 3 on foot, by car or idle, counts the lots in the square whose side is the sim's area, from back to front, and computes percentages as `(float)n * (float)(1.0 / (count + 0.0001)) * 100`, truncated to int. Also reads the first milestone (group 0x150a), its funding and the disasters in the square. Restores the top and, if flagged, posts message 0x4bc3e748.
    pub fn update_trip_variables(&self, state: i32, old_state: i32, travel: i32, old_travel: i32, force: bool) {
        let Some(lua) = self.lua.borrow().clone() else { return };
        if self.lua_table_ref() <= 0 {
            return;
        }
        if !self.is_active() {
            return;
        }
        let top = lua.get_top();
        lua.get_ref(self.lua_table_ref());
        let mut post_flag = state != old_state;
        let d = || self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
        let set_num = |k: &str, v: f64| {
            lua.push_string(k);
            lua.push_number(v);
            lua.set_table(-3);
        };
        let one = |b: bool| if b { 1.0 } else { 0.0 };
        if state != old_state || force {
            set_num("trip_in_transit", one(state == 2));
            set_num("trip_at_location", one(state == 3));
            if state == 3 {
                let dd = d();
                let at_default =
                    dd.get_current_location().borrow().eq_loc(&dd.get_current_default_destination().borrow());
                if !at_default {
                    let at_commute =
                        dd.get_current_location().borrow().eq_loc(&dd.get_current_commute_destination().borrow());
                    if at_commute {
                        self.state.set(3);
                    } else {
                        let pylon = self.pylon.borrow().clone();
                        if let Some(p) = pylon
                            && self.pylon_locked()
                        {
                            let dest = dd.get_current_destination().borrow().occupant.clone();
                            if self.is_pylon_location(dest.as_ref()) {
                                self.post_message2(MSG_MY_SIM_TRIP_UPDATE);
                                p.set_dispatch_state(DispatchManagerDispatchState(4));
                                timer_restart(&mut **self.timer_3e0.borrow_mut());
                            }
                        }
                    }
                } else if self.state.get() == 1 {
                    self.state.set(2);
                    MySimInterface::announce_move_in(self);
                } else {
                    self.state.set(2);
                    self.play_home_sound(if self.is_male.get() { HOME_SOUND_MALE } else { HOME_SOUND_FEMALE });
                }
                self.update_quick_variables();
            }
            if state == 2 {
                let dest = d().get_current_destination().borrow().occupant.clone();
                set_table_occupant_subject(&*lua, dest.as_ref());
            } else if state == 3 {
                let dd = d();
                let here = dd.get_current_location().borrow().clone();
                if here.eq_loc(&dd.get_current_commute_destination().borrow())
                    || here.eq_loc(&dd.get_current_default_destination().borrow())
                {
                    set_table_occupant_subject(&*lua, None);
                } else {
                    let occ = dd.get_current_location().borrow().occupant.clone();
                    set_table_occupant_subject(&*lua, occ.as_ref());
                }
                drop(here);
            }
        }
        if (travel != old_travel && (old_travel ^ travel) != 0x100) || force {
            set_num("trip_at_transit_switch", f64::from(u8::from(d().check_flags(16))));
            set_num("trip_idle", f64::from(u8::from(d().check_flags(1))));
            if (travel.trunc::<i16>()) < 0 && (old_travel.trunc::<i16>()) >= 0 {
                AdvisorInterface::push_event(self, EVENT_TRIP_TRANSIT_SWITCH, None);
            }
            // Each key re-reads the travel type.
            let t = d().get_travel_type();
            set_num("trip_on_bus", one(t == 2));
            let bus = t == 2;
            let t = d().get_travel_type();
            set_num("trip_on_foot", one(t == 0));
            let mut last = if t == 0 {
                0.0
            } else if bus {
                2.0
            } else {
                LAST_TRIP_TYPE_NONE
            };
            for (key, ty) in [
                ("trip_on_subway", 6),
                ("trip_in_car", 1),
                ("trip_on_train", 3),
                ("trip_on_elevated_train", 7),
                ("trip_on_monorail", 8),
            ] {
                let t = d().get_travel_type();
                set_num(key, one(t == ty));
                if t == ty {
                    last = f64::from(ty);
                }
            }
            set_num("last_trip_type", last);
            post_flag = false;
        }
        let ts = ctx().try_traffic_sim();
        let mut here = d().get_current_location().borrow().clone();
        let (mut cx, mut cz) = (here.cell_x, here.cell_z);
        if force {
            here.set_cell_position(0, 0);
            cx = here.cell_x;
            cz = here.cell_z;
        }
        let Some(ts) = ts else { return };
        let Some(ps) = ctx().try_pollution_sim() else { return };
        let Some(cs) = ctx().try_crime_sim() else { return };
        let aura = ctx().try_aura_sim();
        let rs = ctx().try_residential_sim();
        let area = self.local_area_size();
        if d().get_state() == 2 || force {
            let idle = d().check_flags(1);
            let tract = |g: &dyn Fn(f32, f32, &mut i32, &mut i32)| {
                let (mut tx, mut tz) = (0i32, 0i32);
                g(here.x, here.z, &mut tx, &mut tz);
                (tx, tz)
            };
            if !idle || force {
                let g = ts.get_congestion_map().expect("GetCongestionMap: the original does not test");
                let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
                set_num("trip_traffic_congestion", f64::from(g.get_tract_value(tx, tz)));
                let tt = d().get_travel_type();
                let ratio = if (tt | 1) == 255 {
                    1.0f32
                } else {
                    ts.get_travel_time_ratio(cx, cz, TrafficSimulator_TravelType(tt.cast_unsigned()))
                };
                set_num("trip_time_ratio", f64::from(cvttss2si32(ratio)));
                set_num("trip_wait_length", f64::from(d().get_transit_switch_wait_time_munutes()));
            }
            for (i, key) in
                ["trip_pollution_air", "trip_pollution_water", "trip_pollution_garbage"].into_iter().enumerate()
            {
                let g = ps
                    .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                    .expect("GetPollutionGrid: the original does not test");
                let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
                set_num(key, f64::from(g.get_tract_value(tx, tz)));
            }
            let g = cs.get_crime_grid().expect("GetCrimeGrid: the original does not test");
            let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
            set_num("trip_crime", f64::from(g.get_tract_value(tx, tz)));
            let g = aura
                .expect("SL::spAuraSim: the original does not test")
                .get_aura_grid()
                .expect("GetAuraGrid: the original does not test");
            let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
            set_num("trip_mayor_rating", f64::from(g.get_tract_value(tx, tz)));
            let rs = rs.expect("SL::spResidentialSim: the original does not test");
            let mut eq = None;
            rs.get_average_eq_grid(&mut eq, None, None);
            let g = eq.expect("GetAverageEQGrid: the original does not test");
            let (tx, tz) = tract(&|x, z, a, b| g.position_to_tract(x, z, a, b));
            set_num("trip_eq", f64::from(cvttss2si32(g.get_tract_value(tx, tz))));
            let mut hq = None;
            rs.get_average_hq_grid(&mut hq, None, None);
            let g2 = hq.expect("GetAverageHQGrid: the original does not test");
            let (tx, tz) = tract(&|x, z, a, b| g2.position_to_tract(x, z, a, b));
            set_num("trip_hq", f64::from(cvttss2si32(g2.get_tract_value(tx, tz))));
            drop(g2);
            drop(g);
        }
        let zd = ctx().zone_developer();
        let lm = zd.as_lot_manager();
        let nearby = force
            || d().get_state() == 3
            || d().get_travel_type() == 0
            || d().get_travel_type() == 1
            || d().check_flags(1);
        if nearby {
            self.update_trip_nearby(
                &*lua,
                &**lm.as_ref().expect("InterfaceLookup(cISC4LotManager) failed: the original does not test"),
                cx,
                cz,
                area,
            );
        }
        lua.set_top(top);
        if post_flag {
            self.post_message2(MSG_MY_SIM_TRIP_UPDATE);
        }
        drop(lm);
        drop(here);
    }

    /// The nearby block: lots in the square from x - side/2 to x + side/2 and z - side/2 to z + side/2, where side is the area size and division is signed.
    fn update_trip_nearby(&self, lua: &dyn LuaInterface, lm: &dyn LotManager, cx: i32, cz: i32, area: i32) {
        let half = area / 2;
        let z1 = cz - half;
        let x2 = half + cx;
        let x1 = cx - half;
        let z2 = half + cz;
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        lm.get_lots_in_cell_rect(&mut lots, x1, z1, x2, z2, false);
        let (mut d1, mut d2, mut d3, mut wl, mut wm, mut wh, mut count) = (0i32, 0i32, 0i32, 0i32, 0i32, 0i32, 0i32);
        let mut landmark: Option<Rc<dyn BuildingOccupantInterface>> = None;
        // pop_back until the list is empty (std::list::pop_back, the last first).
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
        let set_num = |k: &str, v: f64| {
            lua.push_string(k);
            lua.push_number(v);
            lua.set_table(-3);
        };
        let inv = (1.0f64 / (f64::from(count) + 0.0001)).to_f32_lossy();
        let pct = |n: i32| f64::from(cvttss2si32(n.to_f32_lossy() * inv * 100.0f32));
        set_num("trip_distress1_p", pct(d1));
        set_num("trip_distress2_p", pct(d2));
        set_num("trip_distress3_p", pct(d3));
        set_num("trip_wealth_low_p", pct(wl));
        set_num("trip_wealth_med_p", pct(wm));
        set_num("trip_wealth_high_p", pct(wh));
        set_num("trip_landmark_nearby", if landmark.is_some() { 1.0 } else { 0.0 });
        match &landmark {
            None => {
                set_table_string(lua, "trip_landmark_name", &EngineString::new());
                set_num("trip_landmark_funding_p", 0.0);
            }
            Some(b) => {
                let name = b.get_building_name();
                set_table_string(lua, "trip_landmark_name", &EngineString::from_str(name.as_str()));
                let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
                let bs = ctx().budget_sim();
                let ph = b.as_occupant().as_property_holder();
                bs.get_budget_item_for_purpose(ph.as_ref(), LANDMARK_BUDGET_PURPOSE, &mut item);
                set_num("trip_landmark_funding_p", f64::from(cvttss2si32(item.local_funding * 100.0f32)));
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
        set_num("trip_fire_nearby", f64::from(u8::from(fire)));
        set_num("trip_riot_nearby", f64::from(u8::from(riot)));
        set_num("trip_any_disaster_nearby", f64::from(u8::from(any)));
        drop(landmark);
    }
}

// Balloons, neighbourhood buildings, change of house, dispatch tool, car and pedestrian.
// Differences from the original in this part:
// - Unlike the original game, the event-to-balloon map is a vector of pairs in iteration order, and
//   multi-inserts go after equal keys.
// - Anything depending on parts not yet in place stays in helpers that end the block with `todo!`: the
//   3D view, the ATM, the game data registry, the balloon window proc's init, the viewport projection,
//   the new pylon occupant, the RM service and the dispatch input control.

/// `PushEvent` of `FindNewResidence` (`1784143252`).
pub const EVENT_NO_RESIDENCE: i32 = 1_784_143_252;
/// `CommandWouldTrigger` of `ChangeResidence` (`1783097243`).
pub const CMD_CHANGE_RESIDENCE: u32 = 1_783_097_243;
/// `PlayNightSound`: `isMale == 0 ? 1247790378 : 1784661234`.
pub const NIGHT_SOUND_FEMALE: u32 = 1_247_790_378;
pub const NIGHT_SOUND_MALE: u32 = 1_784_661_234;
/// Messages that `init_balloons` subscribes to on the message service.
pub const MY_SIM_NOTIFICATIONS: [u32; 6] =
    [191_839_783, <msg::CheatNewJob as MessageId>::ID, 1_265_581_759, 196_100_390, 1_271_147_592, 651_370_177];
/// Properties set for cars and pedestrians: the model key 164103190 and the button -335782306 (0xebfc5e5e).
pub const PROP_MODEL_KEY: u32 = 164_103_190;
pub const PROP_BUTTON_BITMAP: u32 = 0xebfc_5e5e;
/// cISCResExemplar in spRM->GetResource of SetCar/SetPedestrian (`-1524539147`).
pub const IID_ISC_RES_EXEMPLAR_REQ: u32 = 0xa520_f8f5;
/// IID BuildingOccupantInterface (`-2015517783`).
pub const IID_BUILDING_OCCUPANT_REQ: u32 = av_iface::IID_BUILDING_OCCUPANT;

/// Reads a property's key from the holder. Returns false if the property is missing. Otherwise copies the three u32 of the stored value without checking its size, and returns true.
fn get_property_key(h: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    // A short array reads as 0 for the missing elements.
    let r = v.uint32_values();
    let at = |k: usize| r.get(k).copied().unwrap_or_default();
    out.type_id = at(0);
    out.group_id = at(1);
    out.instance_id = at(2);
    true
}

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as get_property_i32;
use framework::cast::*;

impl MySim {
    /// Resets the balloons: releases them from last to first, empties the two queues and the event-to-balloon map. Each advice that is a balloon advice becomes a balloon holding the advice, its day and zero, with flags 7 cleared beforehand. Then each (event, index) pair whose advice is a balloon is taken in reverse order and, if the index is now a balloon, added to the map as (event, balloon). On the first call, creates the dispatch if missing, the balloon window proc and its init, subscribes the notifications, registers the game data, and marks the sim as initialised.
    pub fn init_balloons(&self) {
        {
            let mut b = self.balloons.borrow_mut();
            while let Some(x) = b.pop() {
                drop(x);
            }
        }
        self.balloon_queue.borrow_mut().clear();
        self.balloon_event_queue.borrow_mut().clear();
        self.event_balloons.borrow_mut().clear();
        // Index in the vector -> index of the balloon (a local map from int to int).
        let mut index_map: BTreeMap<i32, i32> = BTreeMap::new();
        let advices: Vec<Option<Rc<dyn AdviceInterface>>> =
            self.base.advices.borrow().iter().map(|a| a.advice.clone()).collect();
        for (i, a) in advices.iter().enumerate() {
            let a = a.as_ref().expect("cAdviceInfo without advice: the original does not test");
            let Some(ba) = a.as_balloon_advice() else { continue };
            let n = self.balloons.borrow().len().trunc::<i32>();
            index_map.insert(i.trunc::<i32>(), n);
            ba.set_status_flags(7, false);
            let day = self.base.day();
            self.balloons.borrow_mut().push(BalloonInfo { advice: ba, expire_day: day, queued_stamp: 0 });
        }
        let events: Vec<(i32, i32)> = self.base.event_map.borrow().clone();
        let mut erase: Vec<usize> = Vec::new();
        for (pos, &(ev, idx)) in events.iter().enumerate() {
            let a =
                advices[idx.wrap::<usize>()].as_ref().expect("cAdviceInfo without advice: the original does not test");
            let ba = a.as_balloon_advice();
            if ba.is_some() {
                erase.push(pos);
                if let Some(&bi) = index_map.get(&idx) {
                    let mut m = self.event_balloons.borrow_mut();
                    let at = m.partition_point(|&(k, _)| k <= ev);
                    m.insert(at, (ev, bi));
                }
            }
            drop(ba);
        }
        {
            let mut em = self.base.event_map.borrow_mut();
            while let Some(pos) = erase.pop() {
                em.remove(pos);
            }
        }
        if !self.balloons_initialized() {
            if self.dispatch.borrow().is_none() {
                let me = self.me.upgrade().expect("cSC4MySim vivo");
                let d = crate::my_sim_dispatch::MySimDispatch::new(Some(&me));
                let old = self.dispatch.borrow_mut().replace(d);
                drop(old);
            }
            // Creates the balloon window proc, passing this sim as the MySimInterface interface.
            let sim: Option<Rc<dyn MySimInterface>> = self.me.upgrade().map(|m| m as Rc<dyn MySimInterface>);
            let wp = MySimBalloonWinProc::new_with_sim(sim);
            let old = self.balloon_win_proc.borrow_mut().replace(wp.clone());
            drop(old);
            balloon_win_proc_init(&wp);
            self.subscribe_my_sim_messages();
            self.put_balloons_initialized(true);
            self.register_game_data();
        }
    }

    /// Pops from queues 1 and 2 with mask 0xffff until a pop fails, at most 1000 pops each. Returns the result of the last pop from queue 2.
    pub fn empty_all_balloon_queues(&self) -> bool {
        if self.pop_balloon_queue(1, 0xffff) {
            let mut n = -1000;
            loop {
                n += 1;
                if n == 0 || !self.pop_balloon_queue(1, 0xffff) {
                    break;
                }
            }
        }
        let mut r = self.pop_balloon_queue(2, 0xffff);
        let mut n = -1000;
        while r {
            n += 1;
            if n == 0 {
                return r;
            }
            r = self.pop_balloon_queue(2, 0xffff);
        }
        r
    }

    /// Returns the next balloon of the given kind. Pops stale entries off the balloon queue (`pop_balloon_queue(kind, 4)`), then walks the front of the queue, which is the event list for kind 1 and the advice list otherwise. An entry is returned only if its index is valid, it lacks status flag 4, and it has a raw trigger. Otherwise the entry is discarded and the next one is tried. Returns `None` when the queue is empty.
    pub fn get_next_balloon(&self, kind: i32) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        self.pop_balloon_queue(kind, 4);
        loop {
            let front = *self.queue(kind).front()?;
            if front >= 0 {
                let len = self.balloons.borrow().len();
                if len > front.wrap::<usize>() {
                    let adv = self.balloons.borrow()[front.wrap::<usize>()].advice.clone();
                    if !adv.check_status_flags(4) && adv.get_raw_trigger() & 0xff != 0 {
                        return Some(adv);
                    }
                }
            }
            self.pop_balloon_queue(kind, 0xffff);
        }
    }

    /// Returns the next advice balloon, i.e. `get_next_balloon(2)`.
    pub fn get_next_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        self.get_next_balloon(2)
    }

    /// Returns the next event balloon, i.e. `get_next_balloon(1)`.
    pub fn get_next_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        self.get_next_balloon(1)
    }

    /// Does nothing when balloons are switched off or there are none. Otherwise activates the Lua context and processes a batch: all balloons when `all` is set, or about one seventh of them plus one (truncated) when it is not. The batch starts at a saved cursor that wraps to 0 at the end. A balloon is skipped if it has status flag 1 or the advice's flag 64. It is handled only if it is due (its day has passed) or `all` is set. If its raw trigger is false, it is postponed by its frequency. If the trigger is true, it is enqueued in queue 2 at the cursor.
    pub fn simulate_balloons(&self, all: bool) {
        if !self.balloons_on() {
            return;
        }
        let n = self.balloons.borrow().len().trunc::<i32>();
        if n == 0 {
            return;
        }
        let scaled = n.to_f32_lossy() * 0.142_857_15_f32 + 1.0f32;
        let batch_size = cvttss2si32(scaled);
        self.activate_lua_context();
        let mut count = if all { n } else { batch_size };
        while count != 0 {
            let mut idx = self.balloon_cursor();
            if idx >= n {
                self.put_balloon_cursor(0);
                idx = 0;
            }
            count -= 1;
            let (adv, f8) = {
                let b = self.balloons.borrow();
                (b[idx.wrap::<usize>()].advice.clone(), b[idx.wrap::<usize>()].expire_day)
            };
            let a = adv.as_advice().expect("AsISC4Advice");
            if !adv.check_status_flags(1) && !a.check_flags(64) && (f8 <= self.base.day() || all) {
                if adv.get_raw_trigger().trailing_zeros() >= 8 {
                    let day = self.base.day();
                    let days = adv.as_advice().expect("AsISC4Advice").get_frequency_in_days();
                    self.balloons.borrow_mut()[idx.wrap::<usize>()].expire_day = days.wrapping_add(day);
                } else {
                    self.push_balloon_queue(2, self.balloon_cursor());
                }
            }
            self.put_balloon_cursor(self.balloon_cursor().wrapping_add(1));
        }
    }

    /// Returns the idle animation offset from the Lua global `game` table, field `mysim_get_idle_animation_offset`. If the table or function is missing, the result is -1. If the function is present and its call succeeds, the returned number is used. The offset is then applied as model offset slot 2, and the Lua stack top is restored.
    pub fn pick_idle_offset(&self) -> i32 {
        let lua = self.lua.borrow().clone().expect("+0x2f8 null: the original does not test");
        let top = lua.get_top();
        self.activate_lua_context();
        lua.get_global("game");
        let mut off = -1;
        if lua.type_(-1) == 5 {
            lua.push_string("mysim_get_idle_animation_offset");
            lua.raw_get(-2);
            if lua.type_(-1) == 6 {
                lua.get_ref(self.lua_table_ref());
                if lua.call_protected(1, 1) == 0 {
                    let v = lua.to_number(-1);
                    off = if v.is_nan() || !(-9.223372036854776e18..9.223372036854776e18).contains(&v) {
                        0
                    } else {
                        (v.trunc_sat::<i64>()).trunc::<i32>()
                    };
                }
            }
        }
        let d = self.dispatch.borrow().clone().expect("+0x328 null: the original does not test");
        d.set_model_offset(2, off, false);
        lua.set_top(top);
        off
    }

    /// Does nothing without a house. Otherwise it builds a building filter with `false` and clears or creates the local map. It gathers the occupants in a square of ±20 cells around the house's position, and for each building it reads the occupant groups of its type key. For each group, the map keeps the nearest building: a new entry is always set, but an existing one is replaced only when the new distance is at least one less than the stored value. Each occupant is released after use.
    pub fn update_local_buildings(&self) {
        let bds = ctx().try_building_development_sim();
        if self.residence.borrow().is_none() {
            return;
        }
        let filter: Rc<dyn OccupantFilterInterface> = MySimBuildingFilter::new(false);
        {
            let mut lb = self.local_buildings.borrow_mut();
            match lb.as_mut() {
                None => *lb = Some(BTreeMap::new()),
                Some(m) => m.clear(),
            }
        }
        let (x, z) = (self.home_cell_x().cast_signed(), self.home_cell_z().cast_signed());
        let lo = [x.wrapping_sub(20), z.wrapping_sub(20)];
        let hi = [x.wrapping_add(20), z.wrapping_add(20)];
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager: the original does not test");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), Some(&filter), u32::MAX) {
            for occ in list.drain(..) {
                if let Some(b) = occ.as_building_occupant() {
                    let mut pos = [0.0f32; 3];
                    occ.get_position(&mut pos);
                    let loc = self.location.get();
                    let dx = loc[0] - pos[0];
                    let dz = loc[2] - pos[2];
                    let ty = b.get_building_type();
                    let mut key = ZERO_KEY;
                    bds.as_ref()
                        .expect("SL::spBuildingDevelopmentSim: the original does not test")
                        .get_building_key_from_type(ty.cast_unsigned(), &mut key);
                    let mut groups: Vec<u32> = Vec::new();
                    ::av_lib::occupant::Occupant::get_occupant_groups_of_key(&key, &mut groups);
                    if !groups.is_empty() {
                        let d = cvttss2si64_low32((dx * dx + dz * dz).sqrt());
                        let mut lb = self.local_buildings.borrow_mut();
                        let m = lb.as_mut().unwrap();
                        for g in groups {
                            let e = m.entry(g).or_insert(0);
                            if ((*e).cast_unsigned()).wrapping_sub(1) >= d {
                                *e = d.cast_signed();
                            }
                        }
                    }
                }
                drop(occ);
            }
        }
        drop(filter);
    }

    /// Runs a fixed number of times. Each pass reads the event at the front of the event list without removing it, so the same front event is read on every pass. For that event's balloons, each one with a raw trigger gets the event's subject and flag 16. It is enqueued in queue 1 unless it already has status flag 1. After the loop, the base advisor's day events run.
    pub fn simulate_day_events(&self) {
        let mut n = self.base.events.borrow().len();
        while n != 0 {
            n -= 1;
            let (ev, subj) = self.base.events.borrow().first().cloned().expect("list +0x128 empty");
            let hits: Vec<i32> =
                self.event_balloons.borrow().iter().filter(|&&(k, _)| k == ev).map(|&(_, v)| v).collect();
            for idx in hits {
                let adv = self.balloons.borrow()[idx.wrap::<usize>()].advice.clone();
                let a = adv.as_advice().expect("AsISC4Advice");
                let had = adv.check_status_flags(1);
                let trig = adv.get_raw_trigger() & 0xff != 0;
                if trig {
                    a.set_event_subject(subj.as_ref());
                    a.set_flags(16, true);
                    if !had {
                        self.push_balloon_queue(1, idx);
                    }
                }
            }
        }
        self.base.simulate_day_events(self);
    }

    /// Moves a new sim into the given slot. Sets the personal name, sex, sign, image (image id 0 means the file), bio and generation 1, and stores the current month modulo 12. Cancels the current view input, then creates the move-in input control and initialises it with this sim. If that succeeds, the control becomes the active view input and enters the 3D view. Finally it clears a field to 0 and shows the sim's location.
    #[allow(clippy::too_many_arguments)]
    pub fn move_in(
        &self,
        slot: u8,
        name: &EngineString,
        male: bool,
        sign: u8,
        bio: &EngineString,
        bitmap: u32,
        file: &EngineString,
    ) {
        self.put_slot(slot);
        self.base.set_personal_name(name);
        self.is_male.set(male);
        self.put_sign(sign);
        self.bitmap_id.set(bitmap.cast_signed());
        if bitmap == 0 {
            *self.bitmap_file.borrow_mut() = EngineString::from_str(file.as_str());
        }
        *self.bio.borrow_mut() = EngineString::from_str(bio.as_str());
        self.put_generation(1);
        let m = self.base.month_count();
        self.put_birth_month(m.wrapping_sub((m / 12).wrapping_mul(12)).trunc::<u8>());
        Self::cancel_view_input();
        let ctl = crate::my_sim_input_control_move_in::MySimInputControlMoveIn::new().into_rc();
        let me: Rc<dyn MySimInterface> = self.me.upgrade().expect("cSC4MySim vivo");
        if move_in_tool_init(&ctl, &me) {
            let ctl: Rc<dyn ViewInputControlInterface> = ctl;
            let same = MSP_VIEW_INPUT_CONTROL.with(|m| same_control(m.borrow().as_ref(), Some(&ctl)));
            if !same {
                let old = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow_mut().replace(ctl.clone()));
                drop(old);
            }
            view3d_set_current_view_input_control(&ctl, 2);
        }
        self.put_last_player_trip_day(0);
        MySimInterface::show_location(self);
    }

    /// If there is a house, releases it, hides the balloon window and removes the home sound. Releases the stored lot reference, clears the related flag, and returns true.
    pub fn move_out(&self) -> bool {
        let old = self.residence.borrow_mut().take();
        if let Some(old) = old {
            drop(old);
            if let Some(c) = self.callout.borrow().clone() {
                c.as_igz_win().expect("AsIGZWin").hide_window();
            }
            self.remove_home_sound();
        }
        let lot = self.home_lot.borrow_mut().take();
        drop(lot);
        self.put_balloons_on(false);
        true
    }

    /// Looks for a new residence among the buildings accepted by a residence building filter (no rectangle restriction). Starting from a random index among them and wrapping around, it takes the first building that passes the residence test and accepts the change. The occupant list is then released. If there is no house, or the only candidate is the current one (in which case the sim moves out), event `1784143252` is pushed with no argument. Always returns false.
    pub fn find_new_residence(&self) -> bool {
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager: the original does not test");
        let old = self.residence.borrow().as_ref().map(|r| Rc::as_ptr(r).cast::<u8>());
        let filter: Rc<dyn OccupantFilterInterface> = MySimBuildingFilter::new(true);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_occupant_manager_cells_filter(&mut list, None, None, Some(&filter), u32::MAX) {
            let n = list.len();
            let r = self.random.borrow_mut().random_uint32_uniform(n.trunc::<u32>()) as usize;
            // The starting node: the r-th (r == n is the end, which becomes the first).
            let mut at = r.min(n);
            let mut k = n;
            while k != 0 {
                if at >= n {
                    at = 0;
                }
                let occ = list[at].clone();
                let mut done = false;
                if let Some(b) = occ.as_building_occupant()
                    && MySimInterface::test_for_residence(self, Some(&b), false, false)
                    && MySimInterface::change_residence(self, Some(&b))
                {
                    done = true;
                }
                if done {
                    break;
                }
                at += 1;
                k -= 1;
            }
            om.release_occupant_list(&mut list);
        }
        let now = self.residence.borrow().as_ref().map(|r| Rc::as_ptr(r).cast::<u8>());
        match now {
            None => {
                AdvisorInterface::push_event(self, EVENT_NO_RESIDENCE, None);
            }
            Some(p) if Some(p) == old => {
                self.move_out();
                AdvisorInterface::push_event(self, EVENT_NO_RESIDENCE, None);
            }
            _ => {}
        }
        drop(filter);
        false
    }

    /// Changes the sim's residence to the given building, returning false if the building fails the residence test. Otherwise moves out and sets the new residence. If the change would trigger a command (command `1783097243`), it reverts by moving out and restoring the old residence. For a successful change, the house is shown on display and its flag is taken from the dispatch. For a new house, the wealth is set from the lot's occupant wealth and a field is set to 1. Returns true.
    pub fn change_residence(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        let old = self.residence.borrow().clone();
        let bb = b.expect("cISC4BuildingOccupant null: the original does not test");
        let mut r = false;
        if self.test_for_residence(bb, false, false) {
            self.move_out();
            MySimInterface::set_residence(self, b);
            if self.command_would_trigger(CMD_CHANGE_RESIDENCE) {
                self.move_out();
                MySimInterface::set_residence(self, old.as_ref());
            }
            if self.residence_showing() {
                self.show_residence();
            }
            let d = self.dispatch.borrow().clone().expect("+0x328 null: the original does not test");
            self.put_track_handle(d.tracking_handle());
            let same = match (self.residence.borrow().as_ref(), old.as_ref()) {
                (Some(a), Some(o)) => Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(o).cast::<u8>(),
                (None, None) => true,
                _ => false,
            };
            if !same {
                if let Some(lot) = self.home_lot.borrow().clone() {
                    self.put_wealth(lot.get_occupant_wealth().0.cast_signed());
                }
                self.state.set(1);
                r = true;
            }
        }
        drop(old);
        r
    }

    /// Resets the advisor state while keeping the personal name. Shuts down and re-initialises the base advisor, then re-initialises the balloons.
    pub fn reset_advisor_state(&self) {
        let mut saved = ::av_lib::sl_string::SLString::new();
        saved.assign(&self.base.personal_name.borrow().base);
        let idx = self.base.lua_index();
        self.base.shutdown(self);
        self.base.init(self, idx);
        self.init_balloons();
        self.base.personal_name.borrow_mut().base.assign(&saved);
    }

    /// Does nothing when inactive, without a house, or without a balloon. Otherwise it projects the two corners of the house's bounding box to viewport coordinates and sets the point of interest to the horizontal midpoint of the corners, and 5 below the smaller y value.
    pub fn update_residence(&self) {
        if self.state.get() == 0 || self.residence.borrow().is_none() || self.callout.borrow().is_none() {
            return;
        }
        let r = self.residence.borrow().clone().unwrap();
        let (mut a, mut b) = ([0.0f32; 3], [0.0f32; 3]);
        r.as_occupant().get_bounding_box(&mut a, &mut b);
        project_point_to_viewport_coordinates_2d(&mut a);
        project_point_to_viewport_coordinates_2d(&mut b);
        let x = cvttss2si32(f32::midpoint(a[0], b[0]));
        let y = cvttss2si32((if a[1] < b[1] { a[1] } else { b[1] }) + -5.0f32);
        let c = self.callout.borrow().clone().unwrap();
        c.set_point_of_interest(&IntPoint { x, y });
    }

    /// Reports the on-screen location of the tracked sim. Without tracking, the coordinates are -1 and the result is false. Returns false when there is no vehicle view or no rectangle. Otherwise x is the middle of the rectangle and y is its top plus 25, and it returns true.
    pub fn get_current_screen_location_xy(&self, x: &mut i32, y: &mut i32) -> bool {
        let h = self.get_track_handle();
        if h == -1 {
            return false;
        }
        let dm = ctx().dispatch_manager();
        let Some(v) = dm.get_dispatch_vehicle_view() else { return false };
        let Some(r) = v.get_last_screen_icon_rect(h.cast_unsigned()) else { return false };
        *x = (r.right - r.left) / 2 + r.left;
        *y = r.top + 25;
        true
    }

    /// If the sim is at home (location state 2), plays the home sound. The sound id is 1784661234 for a male sim and 1247790378 otherwise.
    pub fn play_night_sound(&self) {
        if self.state.get() != 2 {
            return;
        }
        self.play_home_sound(if self.is_male.get() { NIGHT_SOUND_MALE } else { NIGHT_SOUND_FEMALE });
    }

    /// Ensures a pylon exists. If there is none, creates a pylon occupant and initialises it with dispatch state 0, dispatch type 4, UI state 1, a zero position, the bitmap from the sim's directory and file name, and this sim as owner. Clears the pylon-busy flag. Then sets the tool-active flag and makes the 3D view's current input control the active one. Returns the pylon.
    pub fn dispatch_tool_begin(&self) -> Option<Rc<dyn PylonOccupantInterface>> {
        if self.pylon.borrow().is_none() {
            let p = new_pylon_occupant();
            let old = self.pylon.borrow_mut().replace(p.clone());
            drop(old);
            p.init();
            p.set_dispatch_state(DispatchManagerDispatchState(0));
            p.set_dispatch_type(DispatchManagerDispatchType(4));
            p.set_ui_state(PylonOccupantUIState(1));
            p.as_occupant().expect("AsOccupant").set_position(&[0.0; 3]);
            let mut path = EngineString::new();
            ctx().sc4().get_my_sim_directory(&mut path);
            let mut s = path.as_str().to_string();
            s.push_str(self.bitmap_file.borrow().as_str());
            p.set_bitmap_info(self.bitmap_id.get(), &EngineString::from_str(&s));
            // The pylon holds its owner as a bare handle; the sim is recorded so the tools that
            // pick the pylon find the sim again from it.
            let me: Option<Rc<dyn Object>> = self.me.upgrade().map(|r| {
                framework::concrete_slot::publish_role(&(r.clone() as Rc<dyn MySimInterface>));
                r as Rc<dyn Object>
            });
            p.set_pylon_owner(me.as_ref());
            self.put_pylon_locked(false);
        }
        self.put_dispatch_tool_active(true);
        let cur = view3d_current_view_input_control();
        let same = MSP_VIEW_INPUT_CONTROL.with(|m| same_control(m.borrow().as_ref(), cur.as_ref()));
        if !same {
            let old = MSP_VIEW_INPUT_CONTROL.with(|m| std::mem::replace(&mut *m.borrow_mut(), cur));
            drop(old);
        }
        self.pylon.borrow().clone()
    }

    /// Only runs when the tool is active and the pylon is free. If the dispatch is in transit (state 2), it shuts down and releases the pylon only when the destination is not the pylon or has no value. In any other state it always does so. Clears the tool-active flag and returns true.
    pub fn dispatch_tool_end(&self) -> bool {
        let d = self.dispatch.borrow().clone();
        let pylon_present = self.pylon.borrow().is_some();
        if let Some(d) = d
            && self.dispatch_tool_active()
            && !self.pylon_locked()
            && pylon_present
        {
            let drop_pylon = |s: &Self| {
                // The borrow ends before the body releases the slot (if-let keeps it alive).
                let held = s.pylon.borrow().clone();
                if let Some(p) = held {
                    p.shutdown();
                    let old = s.pylon.borrow_mut().take();
                    drop(old);
                    s.put_pylon_locked(false);
                }
            };
            if d.get_state() == 2 {
                let dest = d.get_current_destination().borrow().clone();
                let is_pylon = self.is_pylon_location(dest.occupant.as_ref());
                if dest.in_city == 0 || !is_pylon {
                    drop_pylon(self);
                }
                drop(dest);
            } else {
                drop_pylon(self);
            }
        }
        self.put_dispatch_tool_active(false);
        true
    }

    /// Returns false without a dispatch. Returns false if the current location has a negative cell coordinate. Otherwise it writes (x, 0, z), and if terrain is present sets y to the altitude at x and z. Returns true.
    pub fn get_location(&self, out: &mut [f32; 3]) -> bool {
        let Some(d) = self.dispatch.borrow().clone() else { return false };
        let loc = d.get_current_location().borrow().clone();
        if (loc.cell_x | loc.cell_z) < 0 {
            return false;
        }
        out[0] = loc.x;
        out[1] = 0.0;
        out[2] = loc.z;
        if let Some(t) = ctx().try_terrain() {
            out[1] = t.get_altitude(loc.x, loc.z);
        }
        true
    }

    /// Shared body for setting a car or pedestrian model. Without an instance, it takes the default from the resource manager by the default key. It clears the button and key, then reads the instance's model key (164103190) and button (0xebfc5e5e).
    fn model_from_exemplar(
        &self,
        ex: Option<&Rc<dyn ResExemplarInterface>>,
        default: &PersistResourceKey,
        key: &RefCell<PersistResourceKey>,
        button: &dyn Fn(i32),
    ) {
        let held: Option<Rc<dyn ResExemplarInterface>> = match ex {
            Some(e) => Some(e.clone()),
            None => rm_get_exemplar(default),
        };
        button(0);
        *key.borrow_mut() = ZERO_KEY;
        if let Some(e) = held.as_ref() {
            let ph = e.as_isc_property_holder_const().expect("AsISCPropertyHolder");
            let mut k = *default;
            if get_property_key(&*ph, PROP_MODEL_KEY, &mut k) {
                *key.borrow_mut() = k;
            }
            let mut v = 0i32;
            let ph = e.as_isc_property_holder_const().expect("AsISCPropertyHolder");
            if get_property_i32(&*ph, PROP_BUTTON_BITMAP, &mut v) {
                button(v);
            }
        }
        drop(held);
    }

    /// Sets the car exemplar: copies its button and key into the sim, then sets model base key slot 0 to that key. Returns true.
    pub fn set_car(&self, ex: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        let def = PersistResourceKey {
            type_id: K_DEFAULT_CAR_EXEMPLAR_KEY[0],
            group_id: K_DEFAULT_CAR_EXEMPLAR_KEY[1],
            instance_id: K_DEFAULT_CAR_EXEMPLAR_KEY[2],
        };
        self.model_from_exemplar(ex, &def, &self.key_3c0, &|v| self.put_car_button_bitmap(v));
        let d = self.dispatch.borrow().clone().expect("+0x328 null: the original does not test");
        d.set_model_base_res_key(0, &self.key_3c0.borrow(), 0);
        true
    }

    /// Sets the pedestrian exemplar: copies its button and key, and fetches a random walk model key. If the stored key is zero, it becomes the random key. Sets model base key slot 1 to the stored key and slot 2 to the random key. Returns true.
    pub fn set_pedestrian(&self, ex: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        let def = PersistResourceKey {
            type_id: K_DEFAULT_PED_EXEMPLAR_KEY[0],
            group_id: K_DEFAULT_PED_EXEMPLAR_KEY[1],
            instance_id: K_DEFAULT_PED_EXEMPLAR_KEY[2],
        };
        self.model_from_exemplar(ex, &def, &self.key_3cc, &|v| self.put_ped_button_bitmap(v));
        let walk = self.get_random_walk_model_key();
        if self.key_3cc.borrow().instance_id == 0 {
            *self.key_3cc.borrow_mut() = walk;
        }
        let d = self.dispatch.borrow().clone().expect("+0x328 null: the original does not test");
        d.set_model_base_res_key(1, &self.key_3cc.borrow(), 0);
        d.set_model_base_res_key(2, &walk, 0);
        true
    }

    /// Creates the dispatch input control and initialises it. On success, it becomes the 3D view's current input control in mode 2 and the active view input. Returns true.
    pub fn create_dispatch_tool(&self) -> bool {
        let ctl = new_input_control_dispatch(self);
        if !input_control_dispatch_init(&*ctl) {
            return false;
        }
        view3d_set_current_view_input_control(&ctl, 2);
        let same = MSP_VIEW_INPUT_CONTROL.with(|m| same_control(m.borrow().as_ref(), Some(&ctl)));
        if !same {
            let old = MSP_VIEW_INPUT_CONTROL.with(|m| m.borrow_mut().replace(ctl.clone()));
            drop(old);
        }
        true
    }

    /// Subscribes this sim's message target to six message types on the message service. Then makes the same call on the ATM service with mask 255. The message target for this sim is not yet implemented.
    fn subscribe_my_sim_messages(&self) {
        let ms2 = sl_ms2().expect("SL::spMS2: the original does not test");
        let t = self.target().expect("this+0x20");
        MY_SIM_MESSAGES.add(&*ms2, &t);
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed() {
            atm.add_tickable_object(Some(&t), 255);
        }
    }

    /// Registers the sim's game data nodes: `mysims` and the empty node, with the values `age` and `name` (`s_sim_name_exch`), in the game data registry.
    fn register_game_data(&self) {
        // Looks up the game data registry service once per call.
        use ::av_effects::ns_game_data_registry as ns;
        let gdr = || av_iface::services::ctx().try_game_data_registry();
        let city = ctx().city();
        let agents: Option<Rc<dyn Object>> = city.get_my_sim_agent_simulator().map(|a| a as Rc<dyn Object>);
        // The original uses the raw pointer after the dtor of the SysServPtr (does not test null).
        let reg = gdr().expect("cISC4GameDataRegistry: the original does not test");
        if reg.get_entry_id(agents.as_ref()) == 0 {
            ns::add_node_c_my_sim_agent_simulator(
                agents.as_ref(),
                "mysims",
                None,
                0,
                std::ptr::null_mut(),
                gdr().as_ref(),
            );
        }
        drop(reg);
        let me: Rc<dyn Object> = self.me.upgrade().expect("cSC4MySim vivo");
        ns::add_node_c_my_sim(Some(&me), "", agents.as_ref(), 0, std::ptr::null_mut(), gdr().as_ref());
        let this = std::ptr::from_ref::<Self>(self) as *mut c_void;
        ns::add_value_c_my_sim(
            self.age.as_ptr().cast::<c_void>(),
            "age",
            ns::generic_value_exchnage_func_uint8,
            Some(&me),
            0,
            std::ptr::null_mut(),
            gdr().as_ref(),
        );
        // The "name" key is the address of the advisor's name field in `base`.
        let name_key = self.base.name.as_ptr().cast::<c_void>();
        ns::add_value_c_my_sim(name_key, "name", s_sim_name_exch, Some(&me), 2, this, gdr().as_ref());
    }
}

/// Initialises the balloon window procedure.
fn balloon_win_proc_init(wp: &MySimBalloonWinProc) {
    wp.init();
}

/// Initialises the move-in tool with the `MySim` tool services ([`with_my_sim_tool_services`], as in `CreateChangeHouseTool`).
fn move_in_tool_init(
    ctl: &crate::my_sim_input_control_move_in::MySimInputControlMoveIn,
    sim: &Rc<dyn MySimInterface>,
) -> bool {
    with_my_sim_tool_services(|svc| ctl.init_with(Some(sim), svc))
}

/// Projects a point to viewport coordinates using the view utilities service.
fn project_point_to_viewport_coordinates_2d(point: &mut [f32; 3]) {
    ctx().view_utilities().project_point_to_viewport_coordinates_2d(point);
}

/// Creates a new pylon occupant COM object.
fn new_pylon_occupant() -> Rc<dyn PylonOccupantInterface> {
    ::av_lib::pylon_occupant_com::PylonOccupantObject::new()
}

/// Returns the 3D view's current view input control. No null check is made on the view.
fn view3d_current_view_input_control() -> Option<Rc<dyn ViewInputControlInterface>> {
    let view = ctx().view3d();
    view.get_current_view_input_control()
}

/// Fetches the resource for `key` as an exemplar through the resource manager; None without the
/// resource manager or the resource.
fn rm_get_exemplar(key: &PersistResourceKey) -> Option<Rc<dyn ResExemplarInterface>> {
    sl::rm_get::<dyn ResExemplarInterface>(&*ctx().try_rm()?, key)
}

/// Creates the dispatch input control, bound to the sim and a timer with units 4.
fn new_input_control_dispatch(sim: &MySim) -> Rc<dyn ViewInputControlInterface> {
    use av_win::controls::value_support::Timer;
    let me = sim.me.upgrade().expect("cSC4MySim vivo");
    crate::my_sim_input_control_dispatch::MySimInputControlDispatch::new(Some(&me), Box::new(MySimTimer(Timer::new(4))))
}

/// Initialises the dispatch input control.
fn input_control_dispatch_init(ctl: &dyn ViewInputControlInterface) -> bool {
    ctl.init()
}

/// Pointer equality between two BuildingOccupantInterface* (null == null).
fn same_building(a: Option<&Rc<dyn BuildingOccupantInterface>>, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
    a.map(|r| Rc::as_ptr(r).cast::<()>()) == b.map(|r| Rc::as_ptr(r).cast::<()>())
}

impl MySim {
    fn dispatch_rc(&self) -> Rc<crate::my_sim_dispatch::MySimDispatch> {
        self.dispatch.borrow().clone().expect("+0x328 null: the original does not test")
    }

    /// Derives a location from the building's occupant interface (no null check is made), sets a flag to 1, and makes that location the current commute destination.
    pub fn change_job(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        let b = b.expect("cISC4BuildingOccupant* null (the original crashes)");
        let mut loc = crate::my_sim_dispatch::Location::new();
        loc.set_by_occupant(Some(&b.as_occupant()));
        loc.is_commute = 1;
        self.dispatch_rc().set_current_commute_destination(&loc, true)
    }

    /// Deletes the sim from the game. Shuts down the job commute. If there is a pylon, shuts it down, releases it and clears its busy flag. Clears both model keys, moves out, and clears the location state. Hides the location, resets the advisor state and sends the sims-changed message. Returns true.
    pub fn delete_from_game(&self) -> bool {
        self.dispatch_rc().shutdown();
        let p = self.pylon.borrow().clone();
        if let Some(p) = p {
            p.shutdown();
            let old = self.pylon.borrow_mut().take();
            drop(old);
            self.put_pylon_locked(false);
        }
        let zero = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        *self.key_3c0.borrow_mut() = zero;
        *self.key_3cc.borrow_mut() = zero;
        self.move_out();
        self.state.set(0);
        self.hide_location();
        self.reset_advisor_state();
        send_my_sims_changed_message();
        true
    }

    /// Sets the sim's residence to the given building. Passing `None` does nothing. Otherwise it reads the building's position and its lot, and returns if there is no lot. It reads the lot's location cells. When inactive, it initialises the commute, clears the car and pedestrian models, and sets the default destination to the house's location. Also when inactive, it resets the advisor state, sets the location state to 2, and sets age to the larger of the average age at the location and 18 (as u8). Then it sets the location state to 1, sets wealth from the lot, and sets the education and health quartiles from the residential service by wealth. These are copied into the two arrays of six. It sends the sims-changed message, finds a new job, dispatches the commute, and sets the commute's flag to 1. When active with a house, a flag is set from the commute's check-flags 256. Finally it updates variables.
    pub fn set_residence(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) {
        let same = same_building(self.residence.borrow().as_ref(), b);
        if !same {
            let old = std::mem::replace(&mut *self.residence.borrow_mut(), b.cloned());
            drop(old);
        }
        let Some(b) = b else { return };
        let r = self.residence.borrow().clone().unwrap();
        let mut pos = [0.0f32; 3];
        r.as_occupant().get_position(&mut pos);
        self.location.set(pos);
        let lm = ctx().lot_manager();
        let lot = lm.get_occupant_lot(Some(&r.as_occupant()));
        let same_lot = match (self.home_lot.borrow().as_ref(), lot.as_ref()) {
            (Some(a), Some(o)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(o).cast::<()>(),
            (None, None) => true,
            _ => false,
        };
        if !same_lot {
            let old = std::mem::replace(&mut *self.home_lot.borrow_mut(), lot);
            drop(old);
        }
        let Some(lot) = self.home_lot.borrow().clone() else { return };
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        self.put_home_cell_x(x.cast_unsigned());
        self.put_home_cell_z(z.cast_unsigned());
        let d = self.dispatch_rc();
        if self.state.get() == 0 {
            d.init();
            self.set_car(None);
            self.set_pedestrian(None);
        }
        let mut loc = crate::my_sim_dispatch::Location::new();
        loc.set_by_occupant(Some(&b.as_occupant()));
        d.set_default_destination(&loc);
        if self.state.get() == 0 {
            self.reset_advisor_state();
            self.state.set(2);
            let rs = ctx().residential_sim();
            let ages = rs.get_average_age_map().expect("GetAverageAgeMap: the original does not test");
            let a = ages.get_cell_value(self.home_cell_x().cast_signed(), self.home_cell_z().cast_signed());
            self.age.set(if a <= 18 { 18 } else { a });
            self.state.set(1);
            let lot = self.home_lot.borrow().clone().unwrap();
            self.put_wealth(lot.get_occupant_wealth().0.cast_signed());
            let w = BuildingOccupant_WealthType(self.wealth().cast_unsigned());
            let eq = rs.get_cell_eq_by_wealth(self.home_cell_x(), self.home_cell_z(), w);
            self.eq.set(eq);
            let w = BuildingOccupant_WealthType(self.wealth().cast_unsigned());
            let hq = rs.get_cell_hq_by_wealth(self.home_cell_x(), self.home_cell_z(), w);
            self.put_hq(hq);
            self.put_eq_ring([self.eq.get(); 6]);
            self.put_hq_ring([self.hq(); 6]);
            send_my_sims_changed_message();
            self.find_new_job();
            self.dispatch_commute();
            d.put_udi_grabbed(1);
        } else if self.residence.borrow().is_some() {
            self.put_balloons_on(d.check_flags(256));
        }
        self.update_variables();
    }

    /// Does nothing without the renderer or its camera control. The position depends on the state. In state 3 (job), it is the job's occupant position; with no job and no job-outside flag, it stays zero. With no job but the job-outside flag (job outside the city), it shows a generic notification dialog with the name and value instead of moving the camera. In state 2 (house), it is the house's position when there is a house. Otherwise it is the occupant at the dispatch's current location, if any. The camera is moved only if the render property is set and the zoom is at most 2, in which case the zoom becomes 4.0. The view target is then set to the position. In both outcomes, the dispatch's flag is set to 1.
    pub fn find(&self) {
        let mut pos = [0.0f32; 3];
        let Some(renderer) = ctx().try_renderer() else { return };
        let Some(cam) = renderer.get_camera_control() else { return };
        let rp = ctx().try_render_properties();
        let mut camera = true;
        // Every field is copied out before the calls: none of them runs with a borrow held.
        let residence = self.residence.borrow().clone();
        match (self.state.get(), residence) {
            (3, _) => {
                let job = self.job.borrow().clone();
                let out_of_town = self.neighbor_job_city.borrow().is_some();
                if let Some(j) = job {
                    j.as_occupant().get_position(&mut pos);
                } else if out_of_town {
                    camera = false;
                    self.find_out_of_town_job_dialog();
                }
            }
            (2, Some(r)) => {
                r.as_occupant().get_position(&mut pos);
            }
            _ => {
                let d = self.dispatch_rc();
                let occ = d.get_current_location().borrow().occupant.clone();
                if let Some(o) = occ {
                    o.get_position(&mut pos);
                }
            }
        }
        if camera {
            if rp.is_some_and(|rp| rp.bool_value(FIND_RENDER_PROPERTY_BOOL)) && cam.get_zoom() <= 2 {
                cam.set_zoom(FIND_ZOOM);
            }
            cam.set_view_target_position(&Vector3 { x: pos[0], y: pos[1], z: pos[2] });
        }
        self.dispatch_rc().put_udi_grabbed(1);
    }

    /// Shows the Find dialog for a job outside the city. Copies the personal name, builds the title and text from localised group strings with the name and the value, and shows them in a generic notification dialog.
    fn find_out_of_town_job_dialog(&self) {
        let name = self.get_personal_name();
        let title_fmt = ::av_lib::sl_string::SLString::from_ids(MY_SIM_STRING_GROUP, FIND_DIALOG_TITLE, true);
        let text_fmt = ::av_lib::sl_string::SLString::from_ids(MY_SIM_STRING_GROUP, FIND_DIALOG_TEXT, true);
        let job = self
            .job_city_name
            .borrow()
            .as_ref()
            .map(|s| s.as_str().to_string())
            .expect("+0x260 null: the original does not test");
        let mut title = EngineString::new();
        title.sprintf(
            title_fmt.string.as_str().as_bytes(),
            &[framework::string::SprintfArg::Str(name.as_str().as_bytes())],
        );
        let mut text = EngineString::new();
        text.sprintf(
            text_fmt.string.as_str().as_bytes(),
            &[
                framework::string::SprintfArg::Str(name.as_str().as_bytes()),
                framework::string::SprintfArg::Str(job.as_bytes()),
            ],
        );
        my_sim_notification_dialog(&title, &text);
    }

    /// Does nothing when inactive. Without an image id, the name is the sim's directory plus the file name. Starts tracking with the id and name, then sets a flag to 1.
    pub fn show_location(&self) {
        if self.state.get() == 0 {
            return;
        }
        let mut name = EngineString::new();
        if self.bitmap_id.get() == 0 {
            let app = ctx().sc4();
            app.get_my_sim_directory(&mut name);
            name = EngineString::from_str(&format!("{}{}", name.as_str(), self.bitmap_file.borrow().as_str()));
        }
        self.dispatch_rc().start_tracking(self.bitmap_id.get(), &name);
        self.put_balloons_on(true);
    }

    /// Stops tracking the location, then empties all balloon queues and returns that result. The location field is then cleared to 0.
    pub fn hide_location(&self) -> bool {
        self.dispatch_rc().stop_tracking();
        let r = self.empty_all_balloon_queues();
        self.put_balloons_on(false);
        r
    }

    /// Leaves for work when the sim is in state 1, 2 or 5: dispatches a commute. If that fails, plays the home sound (a male or female variant by sex). Otherwise sets state to 4 and copies a value from the dispatch into the sim's commute-time field.
    pub fn leave_for_work(&self) {
        let st = self.state.get().cast_unsigned();
        if st <= 5 && (38u32 >> st) & 1 != 0 {
            if !self.dispatch_commute() {
                self.play_home_sound(if self.is_male.get() { 710909148 } else { 1784656193 });
                return;
            }
            self.state.set(4);
            self.put_track_handle(self.dispatch_rc().tracking_handle());
        }
    }

    /// Returns home when the sim is in state 3 or 4: dispatches a commute. If that works, sets state to 5 and copies a value from the dispatch into the sim's commute-time field.
    pub fn return_home(&self) {
        if (self.state.get().cast_unsigned()).wrapping_sub(3) <= 1 {
            if !self.dispatch_commute() {
                return;
            }
            self.state.set(5);
            self.put_track_handle(self.dispatch_rc().tracking_handle());
        }
    }

    /// Requests the move-in sound. If it plays, sends a standard message (type `0xea3ada33`) to the message system carrying the house's occupant, its sex and its wealth. Then updates variables, pushes the move-in event with no payload, and returns.
    pub fn announce_move_in(&self) -> bool {
        if self.request_to_play_sound() {
            let occ = self.residence.borrow().clone().expect("+0x158 null: the original does not test").as_occupant();
            let ms2 = sl_ms2().expect("SL::spMS2: the original does not test");
            ms2.send(&msg::AutomatonDispatch {
                residence: Some(occ),
                is_male: self.is_male.get(),
                wealth: self.wealth().cast_unsigned(),
            });
        }
        self.update_variables();
        self.base.push_event(-901871704, None)
    }

    /// Does nothing when the sim is inactive. Otherwise runs the script command: spawn, leave the city, quit the job, find a new residence, or retire (quit the job, mark as retired, copy a value from the dispatch). Retiring is followed by dying or increasing wealth, depending on the command.
    pub fn do_script_command(&self, cmd: i32) {
        if self.state.get() == 0 {
            return;
        }
        match cmd {
            1783193471 => self.spawn(),
            173530655 => self.leave_city(),
            1784572000 => self.quit_job(),
            1783097243 => {
                self.find_new_residence();
            }
            -1438042956 => {
                self.quit_job();
                self.put_retired(true);
                self.put_track_handle(self.dispatch_rc().tracking_handle());
            }
            -364042596 => self.die(),
            1783258782 => self.increase_wealth(),
            _ => {}
        }
    }

    /// When active and the building is the sim's house or job, updates variables.
    pub fn do_building_changed(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) {
        if self.state.get() == 0 {
            return;
        }
        if !same_building(self.residence.borrow().as_ref(), b) && !same_building(self.job.borrow().as_ref(), b) {
            return;
        }
        self.update_variables();
    }

    /// Does nothing when inactive. For the house: with no reason, pushes event -1438059071 and finds a new residence. With a reason, stores it, updates variables, pushes event -1437782684 and moves out. For the job: with no reason, pushes event -901187463; with a reason, stores it, updates variables and pushes event -1437782683. In both job cases the job is then quit.
    pub fn do_building_removed(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>, why: u32) {
        if self.state.get() == 0 {
            return;
        }
        if self.residence.borrow().is_some() && same_building(self.residence.borrow().as_ref(), b) {
            if why == 0 {
                self.base.push_event(-1438059071, None);
                self.find_new_residence();
            } else {
                self.put_last_local_disaster(why);
                self.update_variables();
                self.base.push_event(-1437782684, None);
                self.move_out();
            }
            return;
        }
        if self.job.borrow().is_none() || !same_building(self.job.borrow().as_ref(), b) {
            return;
        }
        let ev = if why == 0 {
            -901187463
        } else {
            self.put_last_local_disaster(why);
            self.update_variables();
            -1437782683
        };
        self.base.push_event(ev, None);
        self.quit_job();
    }
}

/// The framework timer used by `timer_418` and the other timers of this struct: the
/// `av_win::controls::value_support::Timer` (the same as the riot disaster instance's timer) with the
/// operations that the load/save helper uses.
pub struct MySimTimer(pub av_win::controls::value_support::Timer);

impl TimerStream for MySimTimer {
    fn reset(&mut self) {
        self.0.reset();
    }
    fn set_units(&mut self, units: u32) {
        self.0.set_units(units);
    }
    fn set_elapsed_time(&mut self, t: u64) {
        self.0.set_elapsed_time(t);
    }
    fn stop(&mut self) {
        self.0.stop();
    }
    fn start(&mut self) {
        self.0.start();
    }
    fn get_units(&self) -> u32 {
        self.0.get_units()
    }
    /// Unlike the original game, the av_win `Timer` only gives the 32-bit count (more than 2^32
    /// units differs).
    fn get_elapsed_time(&self) -> u64 {
        u64::from(self.0.get_elapsed_time())
    }
    fn is_timer_running(&self) -> bool {
        self.0.is_timer_running()
    }
}

/// Three timers, each set to 5 seconds, created with the sim.
pub fn new_rz_timers() -> [Box<dyn TimerStream>; 3] {
    use av_win::controls::value_support::Timer;
    [Box::new(MySimTimer(Timer::new(5))), Box::new(MySimTimer(Timer::new(5))), Box::new(MySimTimer(Timer::new(5)))]
}

/// A test regional city for the neighbor job (`neighbor_job_city`).
#[cfg(test)]
pub(crate) mod test_regional_city {}

#[cfg(test)]
mod tests_building_occupant_iid {
    /// `SetCar` / `SetPedestrian` ask spRM for the building with IID `-2015517783`: that is
    /// BuildingOccupantInterface's IID (0x87dda3a9), not a nearby hex value.
    #[test]
    fn the_building_occupant_iid_is_buildingoccupant() {
        assert_eq!(super::IID_BUILDING_OCCUPANT_REQ, (-2_015_517_783i32).cast_unsigned());
        assert_eq!(super::IID_BUILDING_OCCUPANT_REQ, av_iface::IID_BUILDING_OCCUPANT);
    }
}

#[cfg(test)]
mod tests_notifications {
    /// A `MySim` subscribes to six messages, the second being 0xab6f3e2d, the cheat new-job message that `DoMessage` handles as 0x4b6f3ebf. The full list, in order, is 0x0b6f3e27, 0xab6f3e2d, 0x4b6f3ebf, 0x0bb04126, 0x4bc42c48, 0x26d31ec1.
    /// Why: a previously listed wrong ID (0xab6ff72d) meant a `MySim` never received 0xab6f3e2d, so it missed the cheat new-job message.
    #[test]
    fn init_balloons_subscribes_to_the_original_six() {
        assert_eq!(
            super::MY_SIM_NOTIFICATIONS,
            [0x0b6f_3e27, 0xab6f_3e2d, 0x4b6f_3ebf, 0x0bb0_4126, 0x4bc4_2c48, 0x26d3_1ec1]
        );
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-01: updating the variables, job and commute (quitting a job, failing a commute, finding a
// new job, checking the commute, dispatching the commute), simulating a day and a month, spawning,
// increasing wealth, leaving the city, dying and locking the pylon for the dispatch tool.
//
// Differences from the original in this part:
// - Unlike the original game, simulate_day, simulate_month and update_variables are virtual slots of the
//   advisor base; the sim is not yet `AdvisorHost` (the Init, from another card, connects it): here
//   they are inherent methods.
// - Unlike the original game, `set_table_string` puts a copy of the string into Lua: the original leaves
//   in Lua the pointer of `home_name`, `job_name`, `job_title` and one more string, and then writes to
//   them; the port pushes the current copies again at the end of `update_variables`
//   (`push_table_strings`).
// - The pieces with no source in the port stay in helpers with `todo!` at the end of the block (the fire
//   protection grid as u64 in av_iface, the 24-hour clock, the job in a neighbouring city
//   `neighbor_job_city`).

/// Event pushed when a commute fails.
pub const EVENT_FAIL_COMMUTE: i32 = -901_426_249;
/// Group and instance of the text used for a job in a neighbouring city.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const NEIGHBOR_JOB_TEXT: (u32, u32) = (-366_797_162_i32 as u32, 1_785_079_044);
/// System font and default text for the ellipsis cut (font 0x68963c4c, ellipsis text 0x5377be31), and the cut width of 200.
pub const JOB_NAME_FONT: u32 = 0x6896_3c4c;
pub const JOB_NAME_ELLIPSIS_TEXT: u32 = 0x5377_be31;
pub const JOB_NAME_WIDTH: i32 = 200;
/// Residential developers by wealth (`UpdateVariables`: `4112`, `4128`, `4144`).
pub const RESIDENTIAL_DEVELOPER_BY_WEALTH: [u32; 3] = [0x1010, 0x1020, 0x1030];
/// Name of the automata controller group that runs when the sim dies: "`my_sim_died`".
pub const MY_SIM_DIED_GROUP: &str = "my_sim_died";

fn same_occ(a: Option<&Rc<dyn OccupantInterface>>, b: Option<&Rc<dyn OccupantInterface>>) -> bool {
    a.map(|r| Rc::as_ptr(r).cast::<()>()) == b.map(|r| Rc::as_ptr(r).cast::<()>())
}

impl MySim {
    /// Finds the funding of the closest station (police or fire) to the lot. Starts with a zero percentage. For each station, measures the distance from the station to the lot, truncates it to an integer, and compares the low 32 bits unsigned against the best so far (starting at -1). For a closer station, asks it for its funding percentage; if that succeeds, it becomes the best. Each station is released after use.
    fn closest_station_funding(
        &self,
        stations: Vec<Rc<dyn OccupantInterface>>,
        funding: &dyn Fn(&Rc<dyn OccupantInterface>, &mut Percentage) -> bool,
    ) -> f32 {
        let mut pct = Percentage(K_PERCENTAGE_ZERO);
        let mut best = u32::MAX;
        let loc = self.location.get();
        for st in stations {
            let mut pos = [0.0f32; 3];
            st.get_position(&mut pos);
            let d = planar_distance(loc, pos);
            let d = cvttss2si64_low32(d);
            if best > d && funding(&st, &mut pct) {
                best = d;
            }
        }
        pct.0
    }

    /// Refreshes the quick variables, creates the Lua table if it is missing, and does nothing without a table or when the sim's counter is not positive.
    /// Publishes the sim's values to the table: the house lot's bounds; the EQ and HQ values by wealth (as integers, with their deltas); the lot's condition; the house name; whether the house has road, power and water; local crime; police and fire coverage averaged over the lot; the four pollution levels; the last player trip day; desirability by wealth; the occupant's wealth; the local buildings; local police and fire funding as whole percentages; and the worst traffic congestion on the lot's edge, grown by one cell and clamped to the city's bounds.
    /// Then the job. Without a job: employed is 0 and unemployed days are set. With a job: employed is 1, unemployed days are 0, the job title is updated, and the job's neighbour flag, condition, power and water are set (water and power are 1 for a building of profile 5). A job in a neighbouring city uses its localised text and city name instead.
    /// Finally the job building name is cut to 200 pixels with an ellipsis, using the job-name font, and the Lua stack is popped.
    pub fn update_variables(&self) {
        self.update_quick_variables();
        let power = ctx().try_power_sim();
        let plumbing = ctx().try_plumbing_sim();
        if self.lua_table_ref() == 0 {
            self.create_lua_table();
        }
        let Some(lua) = self.lua.borrow().clone() else { return };
        let r = self.lua_table_ref();
        if r <= 0 {
            return;
        }
        let rs = ctx().try_residential_sim();
        let police = ctx().try_police_sim();
        let fire = ctx().try_fire_protection_sim();
        lua.get_ref(r);
        let num = |k: &str, v: f64| {
            lua.push_string(k);
            lua.push_number(v);
            lua.set_table(-3);
        };
        let new_table_string = |cell: &RefCell<Option<EngineString>>, name: &str| {
            if cell.borrow().is_none() {
                let s = EngineString::new();
                *cell.borrow_mut() = Some(dup(&s));
                set_table_string(&*lua, name, &s);
            }
        };
        let residence = self.residence.borrow().clone();
        if let Some(res) = residence {
            let lot = self.home_lot.borrow().clone().expect("cSC4MySim +0x178 null: the original does not test");
            let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut rect);
            let rs = rs.expect("SL::spResidentialSim: the original does not test");
            let (cx, cz) = (self.home_cell_x(), self.home_cell_z());
            let (gx, gz) = (cx.cast_signed(), cz.cast_signed());
            let w = BuildingOccupant_WealthType(self.wealth().cast_unsigned());
            let eq = rs.get_cell_eq_by_wealth(cx, cz, w);
            if eq > 0.0 {
                self.eq.set(eq);
            }
            num("eq", f64::from(cvttss2si32(self.eq.get())));
            let hq = rs.get_cell_hq_by_wealth(cx, cz, w);
            if hq > 0.0 {
                self.put_hq(hq);
            }
            num("hq", f64::from(cvttss2si32(self.hq())));
            num("delta_eq", f64::from(cvttss2si32(self.delta_eq())));
            num("delta_hq", f64::from(cvttss2si32(self.delta_hq())));
            let le = rs.get_cell_life_expectancy(cx, cz).trunc::<u8>();
            num("le", f64::from(le));
            let lm = ctx().lot_manager();
            let res_occ = res.as_occupant();
            let cond = lm.get_occupant_lot(Some(&res_occ)).map_or(0u8, |l| l.get_condition().0.trunc::<u8>());
            num("home_condition", f64::from(cond));
            new_table_string(&self.home_name, "home_building");
            res.get_name(self.home_name.borrow_mut().as_mut().expect("+0x248"));
            let road = u8::from(lot.has_road_access());
            num("home_has_road", f64::from(road));
            let pw = u8::from(
                power
                    .as_ref()
                    .expect("SL::spPowerSim: the original does not test")
                    .is_occupant_powered(Some(&res.as_occupant())),
            );
            num("home_has_power", f64::from(pw));
            let wt = u8::from(
                plumbing
                    .as_ref()
                    .expect("SL::spPlumbingSim: the original does not test")
                    .is_building_watered(Some(&res.as_occupant())),
            );
            num("home_has_water", f64::from(wt));
            let crime = ctx().crime_sim().get_crime_grid().expect("GetCrimeGrid").get_cell_value(gx, gz);
            num("local_crime", f64::from(crime));
            let police = police.expect("SL::spPoliceSim: the original does not test");
            let pg = police.get_police_power_grid().expect("GetPolicePowerGrid: the original does not test");
            let pc = pg.get_average_value_in_cell_rect(rect.x1, rect.y1, 1 - rect.x1 + rect.x2, 1 - rect.y1 + rect.y2);
            num("home_police_coverage", f64::from(pc));
            let fire = fire.expect("SL::spFireProtectionSim: the original does not test");
            let fc = fire_protection_coverage(&*fire, rect.x1, rect.y1, 1 - rect.x1 + rect.x2, 1 - rect.y1 + rect.y2);
            num("home_fire_coverage", f64::from(fc));
            let ps = ctx().pollution_sim();
            for (i, k) in
                ["local_air_pollution", "local_water_pollution", "local_garbage", "local_radiation"].iter().enumerate()
            {
                let g = ps
                    .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                    .expect("GetPollutionGrid: the original does not test");
                let v = g.get_cell_value(gx, gz);
                num(k, f64::from(v));
            }
            num("last_player_trip_day", f64::from(self.last_player_trip_day()));
            let wealth = self.wealth();
            if (1..=3).contains(&wealth) {
                let bds = ctx().building_development_sim();
                let ty = RESIDENTIAL_DEVELOPER_BY_WEALTH[(wealth - 1).wrap::<usize>()];
                if let Some(dev) = bds.get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(ty)) {
                    let v = dev
                        .get_desirability_map()
                        .expect("GetDesirabilityMap: the original does not test")
                        .get_cell_value(gx, gz);
                    num("desirability", f64::from(v));
                }
            }
            num("home_occupant_wealth", f64::from(lot.get_occupant_wealth().0.cast_signed()));
            self.update_local_buildings();
            let mut st = Vec::new();
            let pct = if police.get_police_stations(&mut st) != 0 {
                self.closest_station_funding(st, &|o, p| police.get_station_funding(Some(o), None, Some(p)))
            } else {
                K_PERCENTAGE_ZERO
            };
            num("local_police_funding", f64::from(cvttss2si32(pct * 100.0f32)));
            let mut st = Vec::new();
            let pct = if fire.get_fire_stations(&mut st) != 0 {
                self.closest_station_funding(st, &|o, p| fire.get_station_funding(Some(o), None, Some(p)))
            } else {
                K_PERCENTAGE_ZERO
            };
            num("local_fire_funding", f64::from(cvttss2si32(pct * 100.0f32)));
            let city = ctx().city();
            let (mut x1, mut z1, mut x2, mut z2) = (rect.x1 - 1, rect.y1 - 1, rect.x2 + 1, rect.y2 + 1);
            let n = city.cell_count_x();
            x1 = x1.max(0);
            z1 = z1.max(0);
            if x2 >= n {
                x2 = n - 1;
            }
            if z2 >= n {
                z2 = n - 1;
            }
            let ts = city.get_traffic_simulator().expect("GetTrafficSimulator: the original does not test");
            let cong = |x: i32, z: i32| get_congestion(&*ts, x, z).trunc::<u8>();
            let mut m = 0u8;
            if x1 <= x2 {
                let mut x = x1;
                loop {
                    let a = cong(x, z2).max(m);
                    m = cong(x, z1).max(a);
                    let more = x < x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let mut z = z1;
            loop {
                z += 1;
                if z >= z2 {
                    break;
                }
                let a = cong(x1, z).max(m);
                m = cong(x2, z).max(a);
            }
            num("local_traffic_congestion", f64::from(m));
        }
        new_table_string(&self.job_title, "job_title");
        new_table_string(&self.job_name, "job_building");
        new_table_string(&self.job_city_name, "job_city");
        num("last_commute_time", f64::from(self.commute_time().cast_signed()));
        let job = self.job.borrow().clone();
        let neighbor = self.neighbor_job_city.borrow().clone();
        let unemployed = |this: &Self| {
            num("employed", 0.0);
            num("unemployed_days", f64::from(this.unemployed_days().cast_signed()));
        };
        if job.is_none() && neighbor.is_none() {
            unemployed(self);
        } else {
            num("employed", 1.0);
            num("unemployed_days", 0.0);
            self.update_job_title();
            let job = self.job.borrow().clone();
            match job {
                None => {
                    if self.neighbor_job_city.borrow().is_none() {
                        unemployed(self);
                    } else {
                        num("job_is_neighbor", 1.0);
                        num("job_condition", 0.0);
                        num("job_has_power", 1.0);
                        num("job_has_water", 1.0);
                        let s = ::av_lib::sl_string::SLString::from_ids(NEIGHBOR_JOB_TEXT.0, NEIGHBOR_JOB_TEXT.1, true);
                        *self.job_name.borrow_mut() = Some(dup(&s.string));
                        let nb = self.neighbor_job_city.borrow().clone().expect("+0x188");
                        neighbor_job_get_city_name(&*nb, self.job_city_name.borrow_mut().as_mut().expect("+0x260"));
                    }
                }
                Some(job) => {
                    let profile = job.get_building_profile();
                    num("job_is_neighbor", 0.0);
                    let lm = ctx().lot_manager();
                    let cond = lm
                        .get_occupant_lot(Some(&job.as_occupant()))
                        .map_or(0.0, |l| f64::from(l.get_condition().0.trunc::<u8>()));
                    num("job_condition", cond);
                    let pw = u8::from(
                        power
                            .as_ref()
                            .expect("SL::spPowerSim: the original does not test")
                            .is_occupant_powered(Some(&job.as_occupant())),
                    );
                    num("job_has_power", f64::from(pw));
                    let wt = if profile.purpose == 5 {
                        1.0
                    } else {
                        f64::from(u8::from(
                            plumbing
                                .as_ref()
                                .expect("SL::spPlumbingSim: the original does not test")
                                .is_building_watered(Some(&job.as_occupant())),
                        ))
                    };
                    num("job_has_water", wt);
                    job.get_name(self.job_name.borrow_mut().as_mut().expect("+0x250"));
                }
            }
        }
        let wcm = av_win::services::wcm().expect("RZ::WCM: the original does not test");
        let font = wcm.system_font(JOB_NAME_FONT.cast_signed()).expect("SystemFont: the original does not test");
        let h = font.get_line_height();
        let rect = av_win::draw::Rect { left: 0, top: 0, right: JOB_NAME_WIDTH, bottom: h };
        let ellipsis =
            wcm.default_text(JOB_NAME_ELLIPSIS_TEXT.cast_signed()).expect("DefaultText: the original does not test");
        let mut text = self.job_name.borrow().as_ref().expect("+0x250").as_str().as_bytes().to_vec();
        font.format_for_ellipsis(&mut text, ellipsis.as_bytes(), &rect, false);
        *self.job_name.borrow_mut() = Some(EngineString::from_str(&String::from_utf8_lossy(&text)));
        self.push_table_strings(&*lua);
        lua.pop(1);
    }

    /// Lua reads the house name, job title, job building and job city strings as their latest text. Each is pushed as an owned copy, so the current text of every string already created is pushed again onto the table at the top of the stack (`SetTable` -3). The previous copy is freed by the userdata's gc method. Lua sees the same text at every point a script can read it.
    pub(crate) fn push_table_strings(&self, lua: &dyn LuaInterface) {
        for (cell, name) in [
            (&self.home_name, "home_building"),
            (&self.job_title, "job_title"),
            (&self.job_name, "job_building"),
            (&self.job_city_name, "job_city"),
        ] {
            if let Some(s) = dup_opt(cell) {
                set_table_string(lua, name, &s);
            }
        }
    }

    /// Quits the job. Does nothing when inactive. With a building job, returns home and releases the building. Otherwise, with a neighbouring-city job, releases it and zeroes its two id fields. Sets state to 2 unless it is already 5, then updates variables.
    pub fn quit_job(&self) {
        if self.state.get() == 0 {
            return;
        }
        if self.job.borrow().is_none() {
            let old = self.neighbor_job_city.borrow_mut().take();
            if old.is_some() {
                drop(old);
                self.put_job_region_x(0);
                self.put_job_region_z(0);
            }
        } else {
            MySimInterface::return_home(self);
            let old = self.job.borrow_mut().take();
            drop(old);
        }
        if self.state.get() != 5 {
            self.state.set(2);
        }
        self.update_variables();
    }

    /// Fails a commute: quits the job, pushes the fail-commute event with no payload, and sets a new location, marked as a commute, as the current commute destination.
    /// Returns the result of setting that destination, even when an occupant is at the location.
    pub fn fail_commute(&self) -> bool {
        self.quit_job();
        AdvisorInterface::push_event(self, EVENT_FAIL_COMMUTE, None);
        self.find_new_job()
    }

    /// Finds a new job: creates a new location marked as a commute and sets it as the dispatch's current commute destination, unconditionally.
    pub fn find_new_job(&self) -> bool {
        let mut l = crate::my_sim_dispatch::Location::new();
        l.set_by_commute();
        let d = self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
        d.set_current_commute_destination(&l, true)
    }

    /// Checks the commute path. The traffic simulator must be present; without a job or a house, returns false. Creates a pathfinder; without one, returns false.
    /// Sets the house area and the job area (the building's area, or the job point) as start and end rectangles, with a filter and density, then finds a path. If found, stores the trip length (scaled for display, as an integer) and returns true. Otherwise fails the commute and returns false.
    pub fn check_commute(&self) -> bool {
        let city = ctx().city();
        let ts = city.get_traffic_simulator();
        let job = self.job.borrow().clone();
        let res = self.residence.borrow().clone();
        if (job.is_none() && self.neighbor_job_city.borrow().is_none()) || res.is_none() {
            return false;
        }
        let res = res.expect("casa");
        let mut pf: Option<Rc<dyn PathFinderInterface>> = None;
        ts.expect("GetTrafficSimulator: the original does not test").create_path_finder(&mut pf);
        let Some(pf) = pf else { return false };
        let mut start = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        res.as_occupant().get_bounding_city_cells(&mut start);
        let mut end = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        match job {
            None => {
                let (x, z) = (self.job_cell_x(), self.job_cell_z());
                end = GridRect { x1: x, y1: z, x2: x, y2: z };
            }
            Some(j) => j.as_occupant().get_bounding_city_cells(&mut end),
        }
        pf.set_flag(PathFinder_TripSettings(1));
        pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
        pf.set_traffic_density(1);
        pf.set_start_rect(start);
        pf.set_end_rect(end);
        if pf.find_path() == 1 {
            let t = pf.get_trip_length_scaled_for_display();
            self.put_commute_time(cvttss2si64_low32(t));
            true
        } else {
            self.fail_commute();
            false
        }
    }

    /// Does nothing when the sim is inactive or a window is modal. Without a job, if the sim is not retired and is in state 2, finds a new job; if that fails, adds one to unemployed days. If a commute check is pending, runs it and clears the flag.
    /// Activates the Lua context, simulates balloons with the flag off, and runs the advisor's daily simulation. When the day passes a stored value, updates the stored day and updates trip variables with -1, -1, -1, -1 and false.
    /// If a pylon and its timer are both running: with no drag and less than 6 seconds elapsed, does nothing. At 6 seconds or more, shuts the pylon down, releases it and clears its lock flag. The timer is stopped in every case, including while dragging.
    pub fn simulate_day(&self) {
        if self.state.get() == 0 {
            return;
        }
        let wm = av_win::services::wm().expect("cRZSysServPtr<cIGZWinMgr>: the original does not test");
        if wm.is_modal() {
            return;
        }
        if self.job.borrow().is_none()
            && self.neighbor_job_city.borrow().is_none()
            && !self.retired()
            && self.state.get() == 2
            && !self.find_new_job()
        {
            self.put_unemployed_days(self.unemployed_days().wrapping_add(1));
        }
        if self.check_commute_pending() {
            self.check_commute();
            self.put_check_commute_pending(false);
        }
        MySimInterface::activate_lua_context(self);
        self.simulate_balloons(false);
        self.base.simulate_day(self);
        let day = self.base.day();
        if day > self.last_trip_update_day() {
            self.put_last_trip_update_day(day);
            self.update_trip_variables(-1, -1, -1, -1, false);
        }
        let Some(pylon) = self.pylon.borrow().clone() else { return };
        let mut timer = self.timer_3e0.borrow_mut();
        if !timer.is_timer_running() {
            return;
        }
        if !pylon.get_drag_state() {
            if (timer.get_elapsed_time().trunc::<u32>()) < 6 {
                return;
            }
            pylon.shutdown();
            let old = self.pylon.borrow_mut().take();
            drop(old);
            self.put_pylon_locked(false);
        }
        timer.stop();
    }

    /// Does nothing when the sim is inactive or a window is modal. When the month (mod 12) matches a stored value, ages the sim by one. With a job, checks the commute. Then updates variables.
    /// Keeps two rings of six recent EQ and HQ values, each with a cursor. The new EQ value replaces the oldest, and the delta is the new value minus the overwritten one. The HQ ring works the same way. Cursors wrap back to 0 after six. Finally activates the Lua context and runs the advisor's monthly simulation.
    pub fn simulate_month(&self) {
        if self.state.get() == 0 {
            return;
        }
        let wm = av_win::services::wm().expect("cRZSysServPtr<cIGZWinMgr>: the original does not test");
        if wm.is_modal() {
            return;
        }
        let m = self.base.month_count();
        if m.wrapping_sub((m / 12).wrapping_mul(12)) == i32::from(self.birth_month()) {
            self.age.set(self.age.get().wrapping_add(1));
        }
        if self.job.borrow().is_some() || self.neighbor_job_city.borrow().is_some() {
            self.check_commute();
        }
        self.update_variables();
        let eq = self.eq.get();
        let i = self.eq_ring_cursor() as usize;
        let mut ring = self.eq_ring();
        self.put_delta_eq(eq - ring[i]);
        self.put_eq_ring_cursor(self.eq_ring_cursor().wrapping_add(1));
        ring[i] = eq;
        self.put_eq_ring(ring);
        if self.eq_ring_cursor() == 6 {
            self.put_eq_ring_cursor(0);
        }
        let hq = self.hq();
        let i = self.hq_ring_cursor() as usize;
        let mut ring = self.hq_ring();
        self.put_delta_hq(hq - ring[i]);
        self.put_hq_ring_cursor(self.hq_ring_cursor().wrapping_add(1));
        ring[i] = hq;
        self.put_hq_ring(ring);
        if self.hq_ring_cursor() == 6 {
            self.put_hq_ring_cursor(0);
        }
        MySimInterface::activate_lua_context(self);
        // The base advisor's monthly step does nothing.
    }

    /// Dispatches a commute. Returns false without a house.
    /// In state 2: copies the dispatch's commute destination; if there is none or it is invalid, creates a new location marked as a commute. Sets the minutes until 17:00 from the 24-hour clock's current hour when the hour is after 7 and before 17, otherwise 5. Adds the destination with flag 4.
    /// In state 1: teleports to the commute location and adds the default destination with flag 4. Returns true.
    pub fn dispatch_commute(&self) -> bool {
        if self.residence.borrow().is_none() {
            return false;
        }
        let d = || self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test");
        match self.state.get() {
            3 => {}
            2 => {
                let dd = d();
                let mut l = dd.get_current_commute_destination().borrow().clone();
                if l.is_commute == 0 || !l.is_valid() {
                    l = crate::my_sim_dispatch::Location::new();
                    l.set_by_commute();
                }
                let h = sp_24_hour_clock_get_hour().cast_signed();
                l.dwell_time = if h > 7 {
                    let left = 17 - h;
                    if left < 0 { 5 } else { left.wrapping_mul(60) }
                } else {
                    5
                };
                dd.add_destination_location(&l, 4);
                return true;
            }
            1 => {
                d().teleport_to_commute_location();
            }
            _ => return true,
        }
        let dd = d();
        let def = dd.get_current_default_destination().borrow().clone();
        dd.add_destination_location(&def, 4);
        true
    }

    /// Spawns the sim. Does nothing when inactive. For a sim that is not retired: increments its generation (as a u16), releases its personal name, sets its age to the average new age for its wealth, quits the job, starts the ghost effect and sends the sims-changed message.
    pub fn spawn(&self) {
        if self.state.get() == 0 {
            return;
        }
        self.put_retired(false);
        self.put_generation(self.generation().wrapping_add(1));
        let old = self.personal_name.borrow_mut().take();
        drop(old);
        let rs = ctx().residential_sim();
        let age = rs.get_average_new_age_by_wealth(BuildingOccupant_WealthType(self.wealth().cast_unsigned()));
        self.age.set(age.trunc::<u8>());
        self.quit_job();
        self.start_ghost_effect();
        send_my_sims_changed_message();
    }

    /// When active and wealth is at most 2: increases wealth by one, quits the job and finds a new residence.
    pub fn increase_wealth(&self) {
        if self.state.get() != 0 && self.wealth() <= 2 {
            self.put_wealth(self.wealth() + 1);
            self.quit_job();
            MySimInterface::find_new_residence(self);
        }
    }

    /// Leaves the city. Does nothing when inactive. Moves out, hides the location, sets state to 0, shuts down the dispatch, and clears a 24-byte block of keys. If a pylon exists, shuts it down, releases it and clears its lock flag. Sends the sims-changed message.
    pub fn leave_city(&self) {
        if self.state.get() == 0 {
            return;
        }
        self.move_out();
        MySimInterface::hide_location(self);
        self.state.set(0);
        self.dispatch.borrow().clone().expect("cSC4MySim +0x328 null: the original does not test").shutdown();
        *self.key_3c0.borrow_mut() = ZERO_KEY;
        *self.key_3cc.borrow_mut() = ZERO_KEY;
        let pylon = self.pylon.borrow().clone();
        if let Some(p) = pylon {
            p.shutdown();
            let old = self.pylon.borrow_mut().take();
            drop(old);
            self.put_pylon_locked(false);
        }
        send_my_sims_changed_message();
    }

    /// Kills the sim. Does nothing when inactive. Adds the death automata controllers for the death group from the city's automata controller manager, starts the ghost effect and leaves the city.
    pub fn die(&self) {
        if self.state.get() == 0 {
            return;
        }
        let city = ctx().city();
        let acm =
            city.get_automata_controller_manager().expect("GetAutomataControllerManager: the original does not test");
        let loc = self.location.get();
        acm.add_controllers_from_occupant_group_by_name(&EngineString::from_str(MY_SIM_DIED_GROUP), None, Some(&loc));
        self.start_ghost_effect();
        self.leave_city();
    }

    /// Dispatches the pylon tool with a lock. With a dispatch and a lock request: sets the pylon's occupant as the target location. If that cell has a lot with a building, uses the building's occupant as the source instead, setting it again as the location.
    /// Compares the target with the dispatch's current destination: if they match (same occupant in the same cell with different non-null occupants, or the same occupant in another cell), calls `GoTo`. If `GoTo` succeeds, sets dispatch state 3, posts message 0x4bc3e748, sets state 6 and records today's day. Otherwise sets dispatch state 1.
    /// Stores the lock flag. Without a lock, clears the source occupant. Returns true.
    pub fn dispatch_tool_lock_pylon(&self, lock: bool) -> bool {
        let pylon = || self.pylon.borrow().clone().expect("cSC4MySim +0x3b8 null: the original does not test");
        if self.dispatch.borrow().is_some() && lock {
            let mut src_occ = pylon().as_occupant();
            let mut l = crate::my_sim_dispatch::Location::new();
            l.set_by_occupant(src_occ.as_ref());
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_lot(l.cell_x, l.cell_z, false)
                && let Some(b) = lot.get_building()
            {
                let bldg_occ = b.as_occupant();
                if !same_occ(src_occ.as_ref(), Some(&bldg_occ)) {
                    src_occ = Some(bldg_occ);
                }
                pylon().set_source_occupant(src_occ.as_ref());
                l.set_by_occupant(src_occ.as_ref());
            }
            let d = self.dispatch.borrow().clone().expect("+0x328");
            let (cur_f20, cur_x, cur_z, cur_occ) = {
                let c = d.get_current_destination().borrow();
                (c.in_city, c.cell_x, c.cell_z, c.occupant.clone())
            };
            if cur_f20 == l.in_city {
                let go = if cur_x == l.cell_x && cur_z == l.cell_z {
                    !same_occ(l.occupant.as_ref(), cur_occ.as_ref()) && cur_occ.is_some() && l.occupant.is_some()
                } else {
                    true
                };
                if go {
                    let ok = d.go_to(&l);
                    let p = pylon();
                    if ok {
                        p.set_dispatch_state(DispatchManagerDispatchState(3));
                        self.post_message2(MSG_MY_SIM_TRIP_UPDATE);
                        self.state.set(6);
                        self.put_last_player_trip_day(self.base.day());
                    } else {
                        p.set_dispatch_state(DispatchManagerDispatchState(1));
                    }
                }
            }
            drop(cur_occ);
            drop(src_occ);
        }
        self.put_pylon_locked(lock);
        if !lock {
            pylon().set_source_occupant(None);
        }
        true
    }
}

/// Average fire-protection value over the rectangle, read from the fire protection grid, the same way as for police coverage.
fn fire_protection_coverage(fire: &dyn FireProtectionSimulatorInterface, x: i32, z: i32, w: i32, h: i32) -> u8 {
    let g = fire.get_fire_protection_grid().expect("GetFireProtectionGrid: the original does not test");
    g.get_average_value_in_cell_rect(x, z, w, h)
}

/// Reads the current hour from the 24-hour clock. The clock is assumed to exist, with no null check.
fn sp_24_hour_clock_get_hour() -> u32 {
    ctx().clock_24_hour().get_hour()
}

/// Copies the neighbouring city's name into the output string.
fn neighbor_job_get_city_name(nb: &dyn RegionalCityInterface, out: &mut EngineString) {
    nb.get_city_name(out);
}

#[cfg(test)]
mod tests_bitmap_buffer_and_callout;

#[cfg(test)]
mod tests_table_strings {
    //! Lua receives an owned, live string under data tag 1. The detokenizer copies it, and the gc method frees it as a boxed string.
    use super::*;
    use std::ffi::c_void;

    struct Sys;
    impl Object for Sys {}
    impl FakeAdvisorSystemInterface for Sys {
        fn get_data_tag(&self, v: i32) -> i32 {
            100 + v
        }
    }

    struct City(Rc<dyn AdvisorSystemInterface>);
    impl Object for City {}
    impl FakeCityInterface for City {
        fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
            Some(self.0.clone())
        }
    }

    /// Records `PushString(key)`, `PushUserData(p, tag)`, `SetTable(-3)` as (key, p, tag).
    #[derive(Default)]
    struct Lua {
        key: RefCell<Option<String>>,
        ud: Cell<Option<(*mut c_void, i32)>>,
        set: RefCell<Vec<(String, *mut c_void, i32)>>,
    }
    impl Object for Lua {}
    impl FakeLuaInterface for Lua {
        fn push_string(&self, s: &str) {
            *self.key.borrow_mut() = Some(s.to_owned());
        }
        fn push_user_data(&self, p: *mut c_void, tag: i32) -> i32 {
            self.ud.set(Some((p, tag)));
            1
        }
        fn set_table(&self, idx: i32) {
            assert_eq!(idx, -3);
            let (p, tag) = self.ud.take().expect("PushUserData before SetTable");
            self.set.borrow_mut().push((self.key.borrow_mut().take().expect("PushString"), p, tag));
        }
    }

    impl Lua {
        /// Takes the strings out of Lua as the tag-1 gc method does (`Box::from_raw::<EngineString>`).
        fn take_strings(&self) -> Vec<(String, String)> {
            self.set
                .borrow_mut()
                .drain(..)
                .map(|(k, p, tag)| {
                    assert_eq!(tag, 101, "GetDataTag(1)");
                    // SAFETY: tag-1 userdata own a leaked `Box<EngineString>` (see `set_table_string`).
                    let s = unsafe { Box::from_raw(p.cast::<EngineString>()) };
                    (k, s.as_str().to_owned())
                })
                .collect()
        }
    }

    fn enter_city() {
        let sys: Rc<dyn AdvisorSystemInterface> = Rc::new(Sys);
        ctx().set_city(Some(Rc::new(City(sys)) as Rc<dyn CityInterface>));
    }

    /// The tag-1 userdata is an owned copy, so it stays valid after the caller's string is dropped.
    /// Why: boxing a reference to the caller's temporary would have the detokenizer read 24 bytes through an 8-byte pointer, and the gc would free it as a boxed string, corrupting the heap.
    #[test]
    fn set_table_string_boxes_an_owned_string() {
        enter_city();
        let lua = Lua::default();
        let tmp = EngineString::from_str("Maple Street Apartments");
        set_table_string(&lua, "home_building", &tmp);
        let p = lua.set.borrow()[0].1;
        // SAFETY: either box is at least 8 bytes; the buggy one holds exactly `&tmp`.
        let first = unsafe { *(p as *const usize) };
        assert_ne!(first, std::ptr::from_ref(&tmp) as usize, "Lua holds a pointer to the caller's string");
        drop(tmp);
        assert_eq!(lua.take_strings(), [("home_building".to_owned(), "Maple Street Apartments".to_owned())]);
    }

    /// After updating variables writes the house name, job title, job building and job city, Lua's `home_building`, `job_title`, `job_building` and `job_city` read the new text. Each string is a shared object written in place, so Lua sees every write.
    /// Why: pushing an empty copy once and updating only the Rust side left these strings always blank in Lua.
    #[test]
    fn update_variables_strings_reach_lua() {
        enter_city();
        let sim = MySim::blank(new_rz_timers());
        *sim.home_name.borrow_mut() = Some(EngineString::from_str("Oak Villas"));
        *sim.job_title.borrow_mut() = Some(EngineString::from_str("Clerk"));
        *sim.job_name.borrow_mut() = Some(EngineString::from_str("City Hall"));
        *sim.job_city_name.borrow_mut() = Some(EngineString::from_str("Nearby"));
        let lua = Lua::default();
        sim.push_table_strings(&lua);
        let got = lua.take_strings();
        let want = [
            ("home_building", "Oak Villas"),
            ("job_title", "Clerk"),
            ("job_building", "City Hall"),
            ("job_city", "Nearby"),
        ];
        assert_eq!(got, want.map(|(k, v)| (k.to_owned(), v.to_owned())));
    }

    /// Behaviour: a string that the variable update has not created yet (`home_name` null: the
    /// house branch did not run) has no table entry, so nothing is pushed for it.
    #[test]
    fn uncreated_strings_are_not_pushed() {
        enter_city();
        let sim = MySim::blank(new_rz_timers());
        *sim.job_title.borrow_mut() = Some(EngineString::from_str("Clerk"));
        let lua = Lua::default();
        sim.push_table_strings(&lua);
        assert_eq!(lua.take_strings(), [("job_title".to_owned(), "Clerk".to_owned())]);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    struct IdleTimer;
    impl TimerStream for IdleTimer {
        fn reset(&mut self) {}
        fn set_units(&mut self, _: u32) {}
        fn set_elapsed_time(&mut self, _: u64) {}
        fn stop(&mut self) {}
        fn start(&mut self) {}
        fn get_units(&self) -> u32 {
            5
        }
        fn get_elapsed_time(&self) -> u64 {
            0
        }
        fn is_timer_running(&self) -> bool {
            false
        }
    }

    fn blank() -> Rc<MySim> {
        MySim::blank([Box::new(IdleTimer), Box::new(IdleTimer), Box::new(IdleTimer)])
    }

    /// Behaviour: the plain-data state of a sim can cross threads. Why: the borrow cell stays on the sim, the data inside must not pin it to one thread.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<MySimState>();
    }

    /// Behaviour: a blank sim starts with zeroed slot and home cell. Why: the constructor zeroes everything except the fields `new` sets afterwards.
    #[test]
    fn blank_sim_has_zeroed_plain_state() {
        let s = blank();
        assert_eq!((s.slot(), s.home_cell_x(), s.home_cell_z()), (0, 0, 0));
        assert_eq!((s.job_region_x(), s.job_region_z(), s.job_cell_x(), s.job_cell_z()), (0, 0, 0, 0));
    }

    /// Behaviour: every setter value reads back and a read nested in a write argument does not panic. Why: accessors take short borrows, so `put_x(x() + 1)` is safe.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let s = blank();
        s.put_job_cell_x(-3);
        assert_eq!(s.job_cell_x(), -3);
        s.put_wealth(2);
        s.put_wealth(s.wealth() + 1);
        assert_eq!(s.wealth(), 3);
        s.put_generation(7);
        assert_eq!(s.generation(), 7);
        s.put_pylon_locked(true);
        assert!(s.pylon_locked());
    }
}
