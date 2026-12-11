//! Occupant filter the ambience manager hands to the occupant manager. It implements the occupant-filter interface, is reference counted, and is 16 bytes in size.

use av_api::msg::{self, MessageId};
use std::rc::{Rc, Weak};

use av_iface::*;

/// Occupant types the ambience manager follows.
pub const AMBIENCE_OCCUPANT_TYPES: [u32; 7] =
    [0x897f7ec2, 0xa823821e, 0xc772bf98, 0x480e6151, 0x74758926, 0xc7cc75f1, 0x278128a0];

/// AudioAmbienceManagerOccupantFilter.
pub struct AudioAmbienceManagerOccupantFilter {}

impl AudioAmbienceManagerOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {})
    }
}

impl Object for AudioAmbienceManagerOccupantFilter {
    // interface answers the Object interface and the occupant-filter interface, each with an AddRef. The reference count is kept on the object. Release frees the object with no other side effect, so the Object defaults apply.
    framework::interfaces! { AudioAmbienceManagerOccupantFilter {
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for AudioAmbienceManagerOccupantFilter {
    /// Reports whether an occupant's type is one the ambience manager follows, by checking the occupant's type. No null check is made on the occupant.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        self.is_occupant_type_included(occ.get_type())
    }
    /// True for the seven types listed in [`AMBIENCE_OCCUPANT_TYPES`].
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        AMBIENCE_OCCUPANT_TYPES.contains(&occupant_type)
    }
    /// Property holders are always included.
    fn is_property_holder_included(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

// Notes on how this module differs from the rest of the code:
// - The framework, services (scape manager, sound system), COM, the message server, the 24-hour clock and preferences come from the shared context.
// - The sound system is reached through [`AmbienceMgrSndSys`] and the layers through [`AmbienceLayerSlots`]. Messages use typed payloads, with [`OccupantMessage`] for occupant messages.
// - Sound ids built from an occupant's address truncated to 32 bits use the `Rc` address of the occupant.
// - Linked lists keep their order, and the counter is the list length.
// - Refcounts are mirrored with AddRef/Release on the objects, and the `Rc`s own the memory.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::collections::LinkedList;

use std::ffi::c_void;

use ::av_lib::load_save_help::RandomIterator;
use ::av_lib::occupant_filter::OccupantTypesFilter;

use crate::audio_ambience_layer::{AmbienceSndEvent, AudioAmbienceLayer};
use crate::audio_sound_manager::sfx;
use av_api::msg::{Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

/// CLSID of the ambience manager.
pub const CLSID_AUDIO_AMBIENCE_MANAGER: u32 = 0x6a12f51c;
/// Interface id of the system service interface.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;
/// Service id of the audio scape manager.
pub const SID_AUDIO_SCAPE_MANAGER: u32 = 0x49e50ba1;
pub const IID_AUDIO_SCAPE_MANAGER: u32 = 0x29e39db4;
/// SysServPtr<SndSysInterface, 274757586, 600755104>.
pub const SID_GZ_SND_SYS: u32 = 0x23cecba0;
pub const IID_IGZ_SND_SYS: u32 = 0x106077d2;
/// SysServPtr<MessageServer2Interface, 1696765127, 83526747>.
pub const SID_MESSAGE_SERVER2: u32 = 0x04fa845b;
pub const IID_IGZ_MESSAGE_SERVER2: u32 = 0x652294c7;
/// Looks up the ambience filter class object by class id 0x4a401ba7 and stores it in
/// `ambience_filter` (Init).
pub const CLSID_AMBIENCE_F190: u32 = 0x4a401ba7;
/// Interface id the message handler queries for, to receive standard messages.
pub const IID_IGZ_MESSAGE2_STANDARD: u32 = 0x65297976;
/// Message type of _`HandleRailwayCrossingMessage`.
pub const MSG_RAILWAY_CROSSING: u32 = <msg::RailwayCrossing as MessageId>::ID;
/// Sound events posted to the sound system.
pub const EV_START: u32 = 0xea451903;
pub const EV_POSITION: u32 = 0xca45190f;
pub const EV_STOP: u32 = 0x6a451908;
/// IID the occupants are asked for (the interface lookup in _`AddOccupantSndInstance` and friends).
pub const IID_AMBIENCE_TRACKED_OBJECT: u32 = 0xa9b40f05;
/// The 12 notifications the manager subscribes to, as typed subscriptions.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::CityPostInit,
    msg::CityPreShutdown,
    msg::ListenerMoved,
    msg::OccupantInserted,
    msg::OccupantMoved,
    msg::OccupantRemoved,
    msg::LotConditionChanged,
    msg::LotStateChanged,
    msg::AutomatonCallback,
    msg::ExemplarChanged,
    msg::RailwayCrossing,
    msg::AppFocus,
];
/// Property ids.
pub const PROP_NO_AMBIENCE_SOUND: u32 = 0x029244db;
pub const PROP_RAILWAY_CROSSING_SOUND: u32 = 0xaa87817a;
pub const PROP_OCCUPANT_SOUND: u32 = 0x6a36afac;
pub const PROP_TUNING_FA8: u32 = 0x0a36f410;
pub const PROP_TUNING_FC0: u32 = 0x2a3ff8cd;
/// The tuning exemplar of _`ReadTuningValues`.
pub const AMBIENCE_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0xca25875d, instance_id: 0x6a359c5c };
pub const IID_TUNING_RESOURCE: u32 = 0xa52160f5;

/// The sound system as the manager uses it, the service `ctx()` answers for
/// [`SID_GZ_SND_SYS`].
///
/// Seam (S6, docs/ARCHITECTURE-TARGET.md): the event handler methods and the event methods are the
/// `sound` crate's, on its own base, so the app registers this face over its sound system (avenue
/// `sound_env::AmbienceMgrSndSysFace`); the av_win sound system interface has only the UI methods.
pub trait AmbienceMgrSndSys: Object {
    /// Posts an event with id and four data values.
    fn post_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool;
    /// Registers the event handler, on the handler subobject.
    fn register_event_handler(&self, h: &AudioAmbienceManager) -> bool;
    /// Turns the event handler off, on the handler subobject (Shutdown).
    fn unregister_event_handler(&self, h: &AudioAmbienceManager) -> bool;
    /// Creates an event with id and four data values, using the standard event class 0x5b523ba4.
    /// The event is released by dropping the `Rc`.
    fn event_create(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn AmbienceSndEvent>>;
    /// Posts the given event.
    fn post_event(&self, evt: Option<&Rc<dyn AmbienceSndEvent>>) -> bool;
}
framework::interface_id!(dyn AmbienceMgrSndSys = IID_IGZ_SND_SYS);

/// The standard message that _`HandleSetMasterVolume` reads from a sound event.
pub trait AmbienceMessage {
    /// Gets the message type.
    fn get_type(&self) -> u32;
    /// Gets the first data value.
    fn get_data1(&self) -> u32;
}

/// Standard sound event; converts it to a message (`as_message`).
pub trait AmbienceSndEventStd {
    fn as_message(&self) -> Rc<dyn AmbienceMessage>;
}

/// The AudioAmbienceLayer slots the manager calls.
pub trait AmbienceLayerSlots: Object {
    /// Shuts the manager down.
    fn shutdown(&self) -> bool;
    /// Sets the score master volume (`set_score_master_volume`).
    fn set_score_master_volume(&self, v: u32);
    /// Handles an occupant (`handle_occupant`).
    fn handle_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool;
    /// Pauses, taking a flag (`pause`).
    fn pause(&self, b: bool);
    /// Handles a cell at x and z (`handle_cell`).
    fn handle_cell(&self, x: i32, z: i32) -> bool;
    /// Begins an update over the given rect (`begin_update`).
    fn begin_update(&self, rect: &GridRect<f32>);
    /// Updates with the elapsed time and two vectors (`update`).
    fn update(&self, elapsed: u32, a: &mut Vector3, b: &mut Vector3);
    /// Ends the update (`end_update`).
    fn end_update(&self);
}

impl AmbienceLayerSlots for AudioAmbienceLayer {
    fn shutdown(&self) -> bool {
        AudioAmbienceLayer::shutdown(self)
    }
    fn set_score_master_volume(&self, v: u32) {
        AudioAmbienceLayer::set_score_master_volume(self, v);
    }
    fn handle_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AudioAmbienceLayer::handle_occupant(self, occ)
    }
    fn pause(&self, b: bool) {
        AudioAmbienceLayer::pause(self, b);
    }
    fn handle_cell(&self, x: i32, z: i32) -> bool {
        AudioAmbienceLayer::handle_cell(self, x, z)
    }
    fn begin_update(&self, rect: &GridRect<f32>) {
        AudioAmbienceLayer::begin_update(self, rect);
    }
    fn update(&self, elapsed: u32, a: &mut Vector3, b: &mut Vector3) {
        AudioAmbienceLayer::update(self, elapsed, a, b);
    }
    fn end_update(&self) {
        AudioAmbienceLayer::end_update(self);
    }
}

/// Event ids the event handler dispatches on.
pub const EV_SET_MASTER_VOLUME: u32 = 0x2a5b69c0;
pub const EV_FRESH_FADE_OUT: u32 = 0x2a2c0393;
pub const EV_FRESH_SET_PLAY_PERCENT: u32 = 0x0a414c5c;
pub const EV_FRESH_SET_VOLUME: u32 = 0x4a3da208;
pub const EV_FRESH_HEAD_RELATIVE_PLAY: u32 = 0xea2c0390;
pub const EV_FRESH_INIT: u32 = 0x2a2c0384;
pub const EV_FRESH_STOP: u32 = 0x4a2c0389;
pub const EV_FRESH_MIN_MAX_DISTANCE: u32 = 0xea2d827c;
/// cIFreshPlayer (the interface lookup of the event's `Object`, -602081899).
pub const IID_FRESH_PLAYER: u32 = 0xdc1cf595;

/// A `SndEvent` as the `SndEventStd` (and its `AsMessage2Standard`) _`HandleSetMasterVolume` reads.
struct SndEventStdFace<'a>(&'a Rc<sound::gzsound::event::SndEvent>);

impl AmbienceSndEventStd for SndEventStdFace<'_> {
    fn as_message(&self) -> Rc<dyn AmbienceMessage> {
        Rc::new(SndEventMessageFace(self.0.clone()))
    }
}

/// The message of a sound event: only Data1 is read by the callers above.
struct SndEventMessageFace(Rc<sound::gzsound::event::SndEvent>);

impl AmbienceMessage for SndEventMessageFace {
    fn get_type(&self) -> u32 {
        self.0.event_id()
    }
    fn get_data1(&self) -> u32 {
        self.0.data_u32(0)
    }
}

/// The `(OccupantInterface*)` value the sound ids are built from (see the divergences).
fn ptr32<T: ?Sized>(r: &Rc<T>) -> u32 {
    (Rc::as_ptr(r).cast::<()>() as usize).trunc::<u32>()
}

/// The float is truncated to an integer and its low 32 bits are passed on, since event arguments are 32-bit.
/// The property read from a ranged alarm's occupant when alarms are updated.
pub const PROP_ALARM_SOUND: u32 = 0x2a53be13;
/// Uint properties of the condition sounds, read when lot occupants change condition: 172757963, -904276022 and 1246499630.
pub const PROP_SND_CONDITION_GOOD: u32 = 0x0a4c13cb;
pub const PROP_SND_CONDITION_BAD: u32 = 0xca19d7ca;
pub const PROP_SND_CONDITION_ABANDONED: u32 = 0x4a4c132e;
/// Properties read when an occupant is inserted: the alarm times (a float vector, id 1781968811), the other alarm sound (171356066) and the one-shot sound (-910607786).
pub const PROP_ALARM_TIMES: u32 = 0x6a36afab;
pub const PROP_ALARM_SOUND_A: u32 = 0x0a36afa2;
pub const PROP_SND_ONE_SHOT: u32 = 0xc9b93a56;

/// Reads a u32 property the same way as [`prop_u32`], called out of line rather than inlined.
fn prop_u32_call(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u32) -> bool {
    prop_u32(h, id, out)
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64_low32 as cvtt64;

/// Queries an object for the automaton interface (`IID_ISC4_AUTOMATON` from av_api) and returns it if supported.
fn qi_automaton<T: Object + ?Sized>(u: &Rc<T>) -> Option<Rc<dyn AutomatonInterface>> {
    framework::object::role::<dyn AutomatonInterface, _>(u)
}

/// Address of the automaton object, which callback messages carry as their first data word.
fn automaton_addr(a: &Rc<dyn AutomatonInterface>) -> u64 {
    Rc::as_ptr(a).cast::<()>() as usize as u64
}

/// Reads a bool property from a property holder, inlined as the filters do.
fn prop_bool(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<bool> {
    let h = h?;
    let p = h.get_property(id)?;
    let mut v = false;
    if p.get_property_value().get_val_bool(&mut v) & 0xff != 0 { Some(v) } else { None }
}

/// Reads a u32 property, inlined the same way as the sound manager's reader.
fn prop_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u32) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// Reads a float-vector property.
fn prop_vec_f32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut Vec<f32>) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_float32_array(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}

/// Reads a u32-vector property.
fn prop_vec_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut Vec<u32>) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint32_array(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}

/// Looks up a resource by key (exemplar type 0xa52160f5) through the resource manager and returns its property holder, via [`crate::audio_sound_manager::sp_rm_exemplar_holder`].
// Mirrors the lookup it forwards: outer `None` is a failed lookup, inner `None` a resource without holder.
#[allow(clippy::option_option)]
fn tuning_holder(key: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
    crate::audio_sound_manager::sp_rm_exemplar_holder(key)
}

/// Timer as the manager holds it, with one timer in units 3 and one in units 4. The start tick is stored first (zero means stopped), followed by the accumulated time. The manager uses start, restart and elapsed-time queries. The clock is [`av_win::rz::ticks_ms`], which tests replace with `set_clock`.
#[derive(Debug, Default)]
pub struct AmbienceTimer {
    pub units: u32,
    /// start tick (0: stopped)
    pub start: u64,
    pub accumulated: u64,
}

impl AmbienceTimer {
    /// Creates a timer in the given units.
    pub fn new(units: u32) -> Self {
        Self { units, start: 0, accumulated: 0 }
    }
    /// Elapsed time is the ticks since the start plus the accumulated time, converted to the timer's units: multiplied by 1000 for units 3, unchanged for units 4, divided by 1000 for units 5, divided by 60000 for units 6, and 0 otherwise.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut elapsed = self.accumulated;
        if self.start != 0 {
            elapsed = elapsed.wrapping_sub(self.start).wrapping_add(u64::from(av_win::rz::ticks_ms() as u32));
        }
        let elapsed_u32 = elapsed.trunc::<u32>();
        match self.units {
            3 => elapsed_u32.wrapping_mul(1000),
            4 => elapsed_u32,
            5 => (elapsed / 1000).trunc::<u32>(),
            6 => (elapsed / 60000).trunc::<u32>(),
            _ => 0,
        }
    }
    /// Restarts the timer: the start tick becomes the current tick and the accumulated time is cleared.
    pub fn restart(&mut self) -> u32 {
        let t = av_win::rz::ticks_ms() as u32;
        self.start = u64::from(t);
        self.accumulated = 0;
        t
    }
    /// Starts the timer from the current tick, unconditionally. There is no already-running check, so a tick of 0 leaves the timer looking stopped.
    pub fn start(&mut self) {
        self.start = u64::from(av_win::rz::ticks_ms());
    }
}

/// An occupant alarm, the list node payload of `alarms`.
#[derive(Clone, Default)]
pub struct OccupantAlarm {
    /// Holds a counted reference to the occupant, taken by _`AddAlarmOccupant`.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub sound_id: u32,
    /// The hour plus the minute divided by 60.
    pub time: f32,
    /// The number of values.
    pub count: u32,
    /// The stored values.
    pub values: Vec<f32>,
    pub sounding: u8,
    pub repeating: u8,
}

/// Occupant and lot messages, read from their typed payloads: the occupant or lot object carried as an unknown interface, and the lot's two data words.
pub enum OccupantMessage {
    /// 0x99ef1143
    Removed(Option<Rc<dyn OccupantInterface>>),
    /// 0x99ef1142
    Inserted(Option<Rc<dyn OccupantInterface>>),
    /// 0x99ef1146
    Moved(Option<Rc<dyn OccupantInterface>>),
    /// 0xe99b3d4d: the lot, Data1 (the previous condition) and Data2.
    LotCondition { lot: Option<Rc<dyn LotInterface>>, old_condition: u32, data2: u32 },
    /// 0xe8bda2e7 (subscribed and dispatched here, read by no branch).
    LotState,
}

/// The plain-data state of the ambience manager.
struct AmbienceState {
    /// The reference count of the original object (the `Rc` count is the live one).
    ref_count: i32,
    /// The id of the service.
    service_id: u32,
    /// Whether it is running.
    running: bool,
    /// Zeroed by the constructor.
    zoom: u32,
    /// Whether ticks do any work.
    enabled: bool,
    /// A list of floating-point values.
    zoom_table: Vec<f32>,
    /// A list of unsigned integers.
    layer_exemplar_ids: Vec<u32>,
    /// The attention rect in cells (left, top, right, bottom), zeroed.
    attention_rect: [i32; 4],
    /// Zeroed.
    prev_attention_rect: [u32; 4],
    /// The rect that `on_tick` hands to `begin_update` (zeroed).
    update_rect: GridRect<f32>,
    /// Four words, zeroed.
    city_rect_bits: [u32; 4],
    city_rect_set: bool,
    /// The stage: 0 and 1 start an update, 2 and 3 run it, 4 is paused.
    stage: u32,
    /// `RandomIterator` (av_lib): f0, f1 and f2 (1), the rect, N, a list of unsigned shorts,
    /// the index, and the step (1).
    ri: RandomIterator,
    /// An `AmbienceTimer` (timer 3).
    timer_160: AmbienceTimer,
    /// An `AmbienceTimer` (timer 4).
    timer_178: AmbienceTimer,
    industrial_population: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AmbienceState>();
};

impl AmbienceState {
    fn new() -> Self {
        Self {
            ref_count: 0,
            service_id: 0xaa12f911,
            running: false,
            zoom: 0,
            enabled: true,
            zoom_table: Vec::new(),
            layer_exemplar_ids: Vec::new(),
            attention_rect: [0; 4],
            prev_attention_rect: [0; 4],
            update_rect: GridRect::default(),
            city_rect_bits: [0; 4],
            city_rect_set: false,
            stage: 0,
            ri: RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..RandomIterator::default() },
            timer_160: AmbienceTimer::new(3),
            timer_178: AmbienceTimer::new(4),
            industrial_population: 0,
        }
    }
}

/// AudioAmbienceManager (sizeof 0x1a0). Only the members the ported methods use are typed;
/// the offsets are in the docs.
pub struct AudioAmbienceManager {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<Self>,
    /// Plain-data state; never borrowed across a call into a layer, the sound system or any
    /// other service.
    st: RefCell<AmbienceState>,
    /// The audio scape manager interface.
    pub scape_manager: RefCell<Option<Rc<dyn AudioScapeManagerInterface>>>,
    /// The sound system.
    pub snd_sys: RefCell<Option<Rc<dyn AmbienceMgrSndSys>>>,
    /// The occupant manager, set by _`HandleInitMessage`.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The ambience manager's occupant filter, set by _`HandleInitMessage`.
    pub occupant_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// A list of ambience layers.
    pub layers: RefCell<LinkedList<Rc<dyn AmbienceLayerSlots>>>,
    /// The two vectors `do_stage_update` hands to every layer's update, zeroed. They are lent out
    /// by reference, so they stay outside `st`.
    position: RefCell<Vector3>,
    direction: RefCell<Vector3>,
    /// A list of occupant alarms.
    pub alarms: RefCell<LinkedList<OccupantAlarm>>,
    /// The filter that Init creates through COM.
    pub ambience_filter: RefCell<Option<Rc<dyn AmbienceFilter>>>,
    /// The automata the manager is a callback target of, by address (see [`Self::automaton_at`]).
    automata: RefCell<HashMap<u64, Weak<dyn AutomatonInterface>>>,
}

impl AudioAmbienceManager {
    /// Builds the manager with its defaults: service id 0xaa12f911, not running, enabled, empty lists and vectors, several flags set to 1, and two timers (units 3 and 4).
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(AmbienceState::new()),
            scape_manager: RefCell::new(None),
            snd_sys: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            occupant_filter: RefCell::new(None),
            layers: RefCell::new(LinkedList::new()),
            position: RefCell::new(Vector3::default()),
            direction: RefCell::new(Vector3::default()),
            alarms: RefCell::new(LinkedList::new()),
            ambience_filter: RefCell::new(None),
            automata: RefCell::new(HashMap::default()),
        })
    }

    /// Returns the service id.
    pub fn get_service_id(&self) -> u32 {
        self.st.borrow().service_id
    }
    /// Sets the service id.
    pub fn set_service_id(&self, id: u32) {
        self.st.borrow_mut().service_id = id;
    }
    /// Service priority is always 0.
    pub fn get_service_priority(&self) -> i32 {
        0
    }
    /// Returns whether the service is running.
    pub fn is_service_running(&self) -> bool {
        self.st.borrow().running
    }
    /// Sets whether the service is running.
    pub fn set_service_running(&self, b: bool) {
        self.st.borrow_mut().running = b;
    }
    /// The reference count recorded on the object.
    pub fn ref_count(&self) -> i32 {
        self.st.borrow().ref_count
    }
    /// Whether ticks do any work.
    pub fn is_enabled(&self) -> bool {
        self.st.borrow().enabled
    }
    /// The current stage (0..=4; 4 is paused).
    pub fn stage(&self) -> u32 {
        self.st.borrow().stage
    }
    /// Idle hook; always returns true.
    pub fn on_idle(&self, _t: u32) -> bool {
        true
    }
    /// Returns the industrial population count.
    pub fn get_industrial_population(&self) -> i32 {
        self.st.borrow().industrial_population
    }

    /// Initialises the manager as a service and returns false if the framework is unavailable. It registers itself as a system service, then looks up the scape manager and the sound system, returning false if either is missing. It registers its event handler with the sound system and subscribes to the 12 notifications on the message server (none if there is no server). It creates a new occupant filter from COM, releasing any previous one. Then it starts the 4-unit timer, sets its flag to 1 and returns true. Otherwise it returns false.
    pub fn init(&self) -> bool {
        let Some(fw) = ctx().try_fw() else { return false };
        if let Some(me) = self.me.upgrade() {
            ctx().add_system_service(&fw, me.clone() as av_base::ServiceRef, me as Rc<dyn Object>);
        }
        let Some(scape) = crate::services::scape_manager() else { return false };
        let same = self.scape_manager.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &scape));
        if !same {
            let old = self.scape_manager.borrow_mut().replace(scape);
            drop(old);
        }
        let Some(snd) = crate::services::snd_sys::<dyn AmbienceMgrSndSys>() else { return false };
        let same = self.snd_sys.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &snd));
        if !same {
            let old = self.snd_sys.borrow_mut().replace(snd.clone());
            drop(old);
        }
        snd.register_event_handler(self);
        if let (Some(ms2), Some(target)) = (ctx().try_ms2(), self.target()) {
            SUBSCRIPTIONS.add(&*ms2, &target);
        }
        let old = self.ambience_filter.borrow_mut().take();
        drop(old);
        let filter = ctx().create::<dyn AmbienceFilter>(CLSID_AMBIENCE_F190);
        let ok = filter.is_some();
        *self.ambience_filter.borrow_mut() = filter;
        if !ok {
            return false;
        }
        {
            let mut st = self.st.borrow_mut();
            st.timer_178.start();
            st.enabled = true;
        }
        true
    }

    /// The manager as the message target that the message server holds.
    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|m| m as TargetRef)
    }

    /// The same message target as the automata hold it (`AddCallback`).
    ///
    /// SEAM: the automata's callback lists hold the older `framework::MessageTarget2Interface`
    /// (`&mut self`, `&dyn Message2`), not the message server's `message2` trait, so the manager
    /// answers both; the callback one reads only the automaton callback (0x09d92fc3).
    fn callback_target(&self) -> Option<Rc<dyn framework::MessageTarget2Interface>> {
        self.me.upgrade().map(|m| m as Rc<dyn framework::MessageTarget2Interface>)
    }

    /// Removes every layer: shuts each one down, releases it, and unlinks it from the layer list. Returns true.
    pub fn remove_all_layers(&self) -> bool {
        loop {
            let front = self.layers.borrow().front().cloned();
            let Some(l) = front else { return true };
            l.shutdown();
            // Kept as a real count (observable): the layer's count is recorded by the fixtures.
            framework::refcount::release(&*l);
            self.layers.borrow_mut().pop_front();
        }
    }

    /// The owning `Rc` (the `this` the original hands to the framework, the message server and the
    /// sound system).
    pub fn rc(&self) -> Option<Rc<Self>> {
        self.me.upgrade()
    }

    /// Handles a sound event. Set-master-volume (`0x2a5b69c0`) goes to [`Self::handle_set_master_volume`] and returns false. Other events go to the freshness player (`IFreshPlayer`, `0xdc1cf595`) on the event's `Object`, or return false if there is none:
    /// - `0x2a2c0393`: FadeVolume(3000, 0, true)
    /// - `0x0a414c5c`: SetPlayPercent(Data1)
    /// - `0x4a3da208`: SetVolume(Data1)
    /// - `0xea2c0390`: SetHeadRelative(Data1 != 0), then Play
    /// - `0x2a2c0384`: Init with the key from Data1..3; on failure, a "Failed to load freshness score" message is built and dropped
    /// - `0x4a2c0389`: Stop, then Shutdown
    /// - `0xea2d827c`: SetMinMaxDistance(Data1, Data2)
    ///   These return true; other events return false. Data words are 0-based here.
    pub fn do_event(&self, evt: &Rc<sound::gzsound::event::SndEvent>) -> bool {
        let id = evt.event_id();
        if id == EV_SET_MASTER_VOLUME {
            self.handle_set_master_volume(Some(&SndEventStdFace(evt)));
            return false;
        }
        let Some(unk) = evt.unknown() else { return false };
        let Some(player) = framework::concrete_slot::role_of::<dyn sound::freshness::FreshPlayerInterface, _>(&unk)
        else {
            return false;
        };
        match id {
            EV_FRESH_FADE_OUT => {
                player.fade_volume(3000, 0, true);
                true
            }
            EV_FRESH_SET_PLAY_PERCENT => {
                player.set_play_percent(evt.data_u32(0).cast_signed());
                true
            }
            EV_FRESH_SET_VOLUME => {
                player.set_volume(evt.data_u32(0).cast_signed());
                true
            }
            EV_FRESH_HEAD_RELATIVE_PLAY => {
                player.set_head_relative(evt.data(0) != 0);
                player.play();
                true
            }
            EV_FRESH_INIT => {
                let key = persist::ResourceKey {
                    type_id: evt.data_u32(0),
                    group_id: evt.data_u32(1),
                    instance_id: evt.data_u32(2),
                };
                // On failure the original Sprintf's the error text into an EngineString and drops it.
                let _ = !player.init_key(&key);
                true
            }
            EV_FRESH_STOP => {
                player.stop();
                player.shutdown();
                true
            }
            EV_FRESH_MIN_MAX_DISTANCE => {
                player.set_min_max_distance(evt.data_u32(0), evt.data_u32(1));
                true
            }
            _ => false,
        }
    }

    /// Sets the master volume on every layer to the event's Data1. The event is re-read for each layer, after that layer's slot is loaded.
    pub fn handle_set_master_volume(&self, evt: Option<&dyn AmbienceSndEventStd>) {
        let Some(evt) = evt else { return };
        let layers: Vec<_> = self.layers.borrow().iter().cloned().collect();
        for l in layers {
            let v = evt.as_message().get_data1();
            l.set_score_master_volume(v);
        }
    }

    /// Handles focus change. When focus is lost (data1 == 0) it sets the state to 4 and pauses every layer; otherwise it sets the state to 1 and unpauses them. Returns true.
    pub fn handle_focus_change(&self, active: u32) -> bool {
        let is_lost = active;
        self.st.borrow_mut().stage = if is_lost == 0 { 4 } else { 1 };
        let layers: Vec<_> = self.layers.borrow().iter().cloned().collect();
        for l in layers {
            l.pause(is_lost == 0);
        }
        true
    }

    /// Reads tuning values from the exemplar (`0x6534284a`, `0xca25875d`, `0x6a359c5c`) into the `0xa8` and `0xc0` fields (`0x0a36f410`, `0x2a3ff8cd`). Without the `0xa8` value, the first five floats default to 70.0; the vector is grown to five entries first. Returns false whenever the resource manager is set, which is always the case; without one it panics at the resource lookup.
    pub fn read_tuning_values(&self) -> bool {
        let _rm = ctx().rm();
        if let Some(holder) = tuning_holder(&AMBIENCE_TUNING_KEY) {
            let h = holder.as_ref();
            // The property reads call into the holder, so work on copies and store them afterwards.
            let (mut fa8, mut ids) = {
                let st = self.st.borrow();
                (st.zoom_table.clone(), st.layer_exemplar_ids.clone())
            };
            if !prop_vec_f32(h, PROP_TUNING_FA8, &mut fa8) {
                if fa8.len() < 5 {
                    fa8.resize(5, 0.0);
                }
                for v in fa8.iter_mut().take(5) {
                    *v = 70.0;
                }
            }
            prop_vec_u32(h, PROP_TUNING_FC0, &mut ids);
            let mut st = self.st.borrow_mut();
            st.zoom_table = fa8;
            st.layer_exemplar_ids = ids;
        }
        false
    }

    /// Handles a railway crossing message. Returns true without a sound system. Other message types return false; `DoMessage` only sends this one. Otherwise the message's `Object` is asked for `0xa9b40f05`. Using the crossing's sound id (property `0xaa87817a` of its occupant), it posts Start(id, obj, 1, 0) and Position(obj, x, y, z), then returns true. A null `Object` is not guarded against.
    pub fn handle_railway_crossing_message(&self, crossing: Option<Rc<dyn Object>>) -> bool {
        if self.snd_sys.borrow().is_none() {
            return true;
        }
        let crossing = crossing.expect("GetIGZUnknown (null crashes in the original)");
        if let Some(automaton) = qi_automaton(&crossing) {
            let occ = automaton.as_occupant().expect("cISC4Occupant*");
            let holder = occ.as_property_holder();
            let mut sound = 0u32;
            if prop_u32(holder.as_ref(), PROP_RAILWAY_CROSSING_SOUND, &mut sound) {
                let mut pos = [0.0f32; 3];
                automaton.get_position(&mut pos);
                let id = ptr32(&automaton);
                let snd = self.snd_sys.borrow().clone().expect("+0x38");
                snd.post_event_data(EV_START, sound, id, 1, 0);
                snd.post_event_data(EV_POSITION, id, cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
            }
        }
        true
    }

    /// Registers an occupant's sound instance. Requires flag 5 and no `0x029244db` property. Registers the manager as a callback on the occupant's automaton (`0xa9b40f05`). With the sound system, posts Start(snd, occ + snd, b, 0) and Position(occ + snd, x, y, z). Returns true.
    pub fn add_occupant_snd_instance(&self, occ: Option<&Rc<dyn OccupantInterface>>, snd: u32, b: bool) -> bool {
        let Some(occ) = occ else { return false };
        if !occ.is_flag_set(5) {
            return false;
        }
        let holder = occ.as_property_holder();
        let no_sound = prop_bool(holder.as_ref(), PROP_NO_AMBIENCE_SOUND).unwrap_or(false);
        if no_sound {
            return false;
        }
        if let (Some(automaton), Some(target)) = (occ.as_automaton(), self.callback_target()) {
            automaton.add_callback(Some(&target));
            self.automata.borrow_mut().insert(automaton_addr(&automaton), Rc::downgrade(&automaton));
        }
        if self.snd_sys.borrow().is_some() {
            let mut pos = [0.0f32; 3];
            occ.get_position(&mut pos);
            let id = ptr32(occ).wrapping_add(snd);
            let s = self.snd_sys.borrow().clone().expect("+0x38");
            s.post_event_data(EV_START, snd, id, u32::from(b), 0);
            let s = self.snd_sys.borrow().clone().expect("+0x38");
            s.post_event_data(EV_POSITION, id, cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
        }
        true
    }

    /// Adds an alarm for an occupant. Requires flag 5 and not flag 16. Takes a reference to the occupant and pushes an alarm entry stamped with `(float)hour + (float)(minute / 60)` from the 24-hour clock. The division is integer division, and the clock is not null-checked. Returns true.
    pub fn add_alarm_occupant(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        alarm_kind: u32,
        values: &[f32],
        repeating: bool,
    ) -> bool {
        let Some(occ) = occ else { return false };
        if !occ.is_flag_set(5) {
            return false;
        }
        if occ.is_flag_set(16) {
            return false;
        }
        let clock = ctx().try_clock_24_hour().expect("SL::sp24HourClock");
        let hour = clock.get_hour();
        let minute = clock.get_minute();
        let alarm = OccupantAlarm {
            occupant: Some(occ.clone()),
            sound_id: alarm_kind,
            time: hour.to_f32_lossy() + ((minute / 60).cast_signed()).to_f32_lossy(),
            count: values.len().trunc::<u32>(),
            values: values.to_vec(),
            sounding: 0,
            repeating: u8::from(repeating),
        };
        self.alarms.borrow_mut().push_back(alarm);
        true
    }

    /// Posts a Position event for the occupant's coordinates when the sound system is present. The occupant is not null-checked. Returns true.
    pub fn move_occupant_snd_instance(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        if self.snd_sys.borrow().is_none() {
            return true;
        }
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let s = self.snd_sys.borrow().clone().expect("+0x38");
        s.post_event_data(EV_POSITION, ptr32(occ), cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
        true
    }

    /// Removes the manager from the automaton's callbacks and posts Stop(occ + snd).
    pub fn remove_occupant_snd_instance(&self, occ: Option<&Rc<dyn OccupantInterface>>, snd: u32) -> bool {
        let Some(occ) = occ else { return false };
        if let (Some(automaton), Some(target)) = (occ.as_automaton(), self.callback_target()) {
            automaton.remove_callback(Some(&target));
            self.automata.borrow_mut().remove(&automaton_addr(&automaton));
        }
        if let Some(s) = self.snd_sys.borrow().clone() {
            s.post_event_data(EV_STOP, ptr32(occ).wrapping_add(snd), 0, 0, 0);
        }
        true
    }

    /// Plays or stops an occupant's sound, using the id from property `0x6a36afac`. Posts Stop(occ + id) when stopping, or Start(id, occ + id, 1, 0) followed by Position when playing. Always returns false; both callers ignore the result.
    pub fn play_occupant_sound(&self, occ: Option<&Rc<dyn OccupantInterface>>, play: bool) -> bool {
        let Some(occ) = occ else { return false };
        if self.snd_sys.borrow().is_none() {
            return false;
        }
        let Some(holder) = occ.as_property_holder() else { return false };
        let mut id = 0u32;
        if !prop_u32(Some(&holder), PROP_OCCUPANT_SOUND, &mut id) {
            return false;
        }
        let snd_id = ptr32(occ).wrapping_add(id);
        if !play {
            let s = self.snd_sys.borrow().clone().expect("+0x38");
            s.post_event_data(EV_STOP, snd_id, 0, 0, 0);
            return false;
        }
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let s = self.snd_sys.borrow().clone().expect("+0x38");
        s.post_event_data(EV_START, id, snd_id, 1, 0);
        let s = self.snd_sys.borrow().clone().expect("+0x38");
        s.post_event_data(EV_POSITION, snd_id, cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
        false
    }

    /// Handles removal of an occupant. Does nothing when the occupant has the `0x029244db` flag. Otherwise the industrial filter decrements its count. Then, for each of these properties the occupant has, it removes the matching instance: `0x0a4c13cb` and `0xca19d7ca` (sound), `0x6a36afac` (sound), `0x0a36afa2` and `0x2a53be13` (alarm), in that order. Returns false.
    pub fn handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("HandleRemoveOccupant with a null occupant (the original crashes)");
        if prop_bool(occ.as_property_holder().as_ref(), PROP_NO_AMBIENCE_SOUND).unwrap_or(false) {
            return false;
        }
        if self.f190_is_true_occupant(occ) {
            {
                let mut st = self.st.borrow_mut();
                st.industrial_population = st.industrial_population.wrapping_sub(1);
            }
        }
        let Some(h) = occ.as_property_holder() else { return false };
        let h = Some(&h);
        let mut v = 0u32;
        if prop_u32_call(h, PROP_SND_CONDITION_GOOD, &mut v) {
            self.remove_occupant_snd_instance(Some(occ), v);
        }
        if prop_u32_call(h, PROP_SND_CONDITION_BAD, &mut v) {
            self.remove_occupant_snd_instance(Some(occ), v);
        }
        if prop_u32_call(h, PROP_OCCUPANT_SOUND, &mut v) {
            self.remove_occupant_snd_instance(Some(occ), v);
        }
        if prop_u32_call(h, PROP_ALARM_SOUND_A, &mut v) {
            self.remove_alarm_occupant(Some(occ), v);
        }
        if prop_u32_call(h, PROP_ALARM_SOUND, &mut v) {
            self.remove_alarm_occupant(Some(occ), v);
        }
        false
    }

    /// The tail `HandleInsertOccupant` and `HandleInitOccupant` share (inlined in both): the alarm
    /// times (float vector 0x6a36afab) with 0x0a36afa2 / 0x2a53be13 add an alarm (bool false /
    /// true), the looped sound 0xc9b93a56 (only Insert, before this) and then, when any of
    /// 0xca19d7ca, 0x0a4c13cb or 0x4a4c132e is there (tested in that order, stopping at the
    /// first), `_UpdateLotOccupantsForConditionChange(spLotManager->GetOccupantLot(occ), -1, -1)`
    /// (`SL::spLotManager` dereferenced with no null test).
    fn insert_alarms(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        h: Option<&Rc<dyn PropertyHolderInterface>>,
        v: &mut u32,
        times: &mut Vec<f32>,
    ) {
        if prop_vec_f32(h, PROP_ALARM_TIMES, times) {
            if prop_u32_call(h, PROP_ALARM_SOUND_A, v) {
                self.add_alarm_occupant(Some(occ), *v, times, false);
            }
            if prop_u32_call(h, PROP_ALARM_SOUND, v) {
                self.add_alarm_occupant(Some(occ), *v, times, true);
            }
        }
    }

    fn update_occupant_lot(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        h: Option<&Rc<dyn PropertyHolderInterface>>,
        v: &mut u32,
    ) {
        if prop_u32_call(h, PROP_SND_CONDITION_BAD, v)
            || prop_u32_call(h, PROP_SND_CONDITION_GOOD, v)
            || prop_u32_call(h, PROP_SND_CONDITION_ABANDONED, v)
        {
            let lm = ctx().lot_manager();
            let lot = lm.get_occupant_lot(Some(occ));
            self.update_lot_occupants_for_condition_change(lot.as_ref(), -1, -1);
        }
    }

    /// Handles insertion of an occupant. Does nothing when the `0x029244db` flag is set. Otherwise the industrial filter increments its count. Then, for the occupant's property holder: `0x6a36afac` adds a looped sound instance, the alarms are added, `0xc9b93a56` adds a non-looped sound instance, and the lot is updated (see `insert_alarms` and `update_occupant_lot`). Returns false.
    pub fn handle_insert_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("HandleInsertOccupant with a null occupant (the original crashes)");
        if prop_bool(occ.as_property_holder().as_ref(), PROP_NO_AMBIENCE_SOUND).unwrap_or(false) {
            return false;
        }
        if self.f190_is_true_occupant(occ) {
            {
                let mut st = self.st.borrow_mut();
                st.industrial_population = st.industrial_population.wrapping_add(1);
            }
        }
        let Some(h) = occ.as_property_holder() else { return false };
        let h = Some(&h);
        let mut v = 0u32;
        if prop_u32_call(h, PROP_OCCUPANT_SOUND, &mut v) {
            self.add_occupant_snd_instance(Some(occ), v, true);
        }
        let mut times = Vec::new();
        self.insert_alarms(occ, h, &mut v, &mut times);
        if prop_u32_call(h, PROP_SND_ONE_SHOT, &mut v) {
            self.add_occupant_snd_instance(Some(occ), v, false);
        }
        self.update_occupant_lot(occ, h, &mut v);
        false
    }

    /// Handles a move of an occupant. Does nothing when the `0x029244db` flag is set. Otherwise, if the occupant has `0x6a36afac` and a sound system is present, posts Position(occ, x, y, z) with the coordinates truncated to integers. Then, if it has `0xca19d7ca`, its sound instance is moved. Returns false.
    pub fn handle_move_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("HandleMoveOccupant with a null occupant (the original crashes)");
        if prop_bool(occ.as_property_holder().as_ref(), PROP_NO_AMBIENCE_SOUND).unwrap_or(false) {
            return false;
        }
        let Some(h) = occ.as_property_holder() else { return false };
        if h.has_property(PROP_OCCUPANT_SOUND) && self.snd_sys.borrow().is_some() {
            let mut pos = [0.0f32; 3];
            occ.get_position(&mut pos);
            let s = self.snd_sys.borrow().clone().expect("+0x38");
            s.post_event_data(EV_POSITION, ptr32(occ), cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
        }
        let mut v = 0u32;
        if prop_u32_call(Some(&h), PROP_SND_CONDITION_BAD, &mut v) {
            self.move_occupant_snd_instance(occ);
        }
        false
    }

    /// Handles initialisation of an occupant, without the `0x029244db` check. The industrial filter increments its count. Then, for the property holder, the alarms are added and the lot is updated as in insertion, but without a sound instance. Returns false.
    pub fn handle_init_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("HandleInitOccupant with a null occupant (the original crashes)");
        if self.f190_is_true_occupant(occ) {
            {
                let mut st = self.st.borrow_mut();
                st.industrial_population = st.industrial_population.wrapping_add(1);
            }
        }
        let Some(h) = occ.as_property_holder() else { return false };
        let h = Some(&h);
        let mut v = 0u32;
        let mut times = Vec::new();
        self.insert_alarms(occ, h, &mut v, &mut times);
        self.update_occupant_lot(occ, h, &mut v);
        false
    }

    /// `f190->IsTrueOccupant(occ)`, called on the filter Init provided (no null test).
    /// Unlike the original game, `ambience_filter` is held as the filter type Init asked for, which
    /// has no method for this call in this port's trait, so the call goes through an interface lookup
    /// for the occupant filter interface (0xca400753) whose `AddRef` is undone right after.
    fn f190_is_true_occupant(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let f = self.ambience_filter.borrow().clone().expect("+0x190 (null dereference in the original)");
        let of = f
            .as_occupant_filter()
            .expect("+0x190 is not an occupant filter (the original calls slot +0x28 regardless)");
        of.is_true_occupant(Some(occ))
    }

    /// Updates occupants when a lot's condition changes. Does nothing without a lot. A negative `b` is replaced by the lot's current condition. For each occupant of the lot that is a building occupant (`0x87dda3a9`), or failing that has `0xe9793a65`, with its property holder:
    /// - condition 0, 5 or 6 removes the `0x0a4c13cb` sound and adds the `0xca19d7ca` one (looped);
    /// - 2 or 3 (i.e. `b | 1 == 3`) does the reverse;
    /// - 1 or 4 removes both;
    /// - condition 0 with `a == 1` also adds `0x4a4c132e`.
    ///   The references are released afterwards, and the occupant list is returned to the occupant manager. Returns false.
    pub fn update_lot_occupants_for_condition_change(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        a: i32,
        b: i32,
    ) -> bool {
        let Some(lot) = lot else { return false };
        let cond = if b < 0 { lot.get_condition().0.cast_signed() } else { b };
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        lot.get_lot_occupants(&mut list);
        let or1 = cond | 1;
        let abandoned = (cond | (a ^ 1)) == 0;
        for occ in &list {
            let building = occ.as_building_occupant().is_some();
            let prop = !building && occ.as_prop_occupant().is_some();
            if (building || prop)
                && let Some(h) = occ.as_property_holder()
            {
                let h = Some(&h);
                let mut v = 0u32;
                if (cond.cast_unsigned()) <= 6 && (97u32 >> cond) & 1 != 0 {
                    if prop_u32_call(h, PROP_SND_CONDITION_GOOD, &mut v) {
                        self.remove_occupant_snd_instance(Some(occ), v);
                    }
                    if prop_u32_call(h, PROP_SND_CONDITION_BAD, &mut v) {
                        self.add_occupant_snd_instance(Some(occ), v, true);
                    }
                }
                if or1 == 3 {
                    if prop_u32_call(h, PROP_SND_CONDITION_BAD, &mut v) {
                        self.remove_occupant_snd_instance(Some(occ), v);
                    }
                    if prop_u32_call(h, PROP_SND_CONDITION_GOOD, &mut v) {
                        self.add_occupant_snd_instance(Some(occ), v, true);
                    }
                }
                if cond == 1 || cond == 4 {
                    if prop_u32_call(h, PROP_SND_CONDITION_GOOD, &mut v) {
                        self.remove_occupant_snd_instance(Some(occ), v);
                    }
                    if prop_u32_call(h, PROP_SND_CONDITION_BAD, &mut v) {
                        self.remove_occupant_snd_instance(Some(occ), v);
                    }
                }
                if abandoned && prop_u32_call(h, PROP_SND_CONDITION_ABANDONED, &mut v) {
                    self.add_occupant_snd_instance(Some(occ), v, true);
                }
            }
        }
        let om = ctx().occupant_manager();
        om.release_occupant_list(&mut list);
        list.clear();
        false
    }

    /// Dispatches occupant messages to this manager's own handlers via [`Self::handle_occupant_messages_with`].
    pub fn handle_occupant_messages(&self, msg: Option<&OccupantMessage>) -> bool {
        self.handle_occupant_messages_with(msg, self)
    }

    /// Dispatches an occupant message by type. No message returns false. Otherwise:
    /// - insert, remove or move (`0x99ef1142`, `0x99ef1143`, `0x99ef1146`): the occupant in the message's unknown, unless it has `0x029244db`, goes to the matching insert, remove or move handler.
    /// - lot condition change (`0xe99b3d4d`): the lot (`0xe818fced`) goes to the condition update, with the message's data1 and data2.
    /// - other types, including the lot state `0xe8bda2e7`, or no unknown: nothing.
    ///   Returns true. The typed payloads are reference-counted for the duration of the calls.
    pub fn handle_occupant_messages_with(
        &self,
        msg: Option<&OccupantMessage>,
        h: &dyn AmbienceOccupantHandlers,
    ) -> bool {
        let Some(m) = msg else { return false };
        let untracked = |occ: &Rc<dyn OccupantInterface>| {
            let holder = occ.as_property_holder().expect("AsPropertyHolder (null crashes in the original)");
            !holder.has_property(PROP_NO_AMBIENCE_SOUND)
        };
        match m {
            OccupantMessage::Removed(Some(occ)) if untracked(occ) => {
                h.handle_remove_occupant(Some(occ));
            }
            OccupantMessage::Inserted(Some(occ)) if untracked(occ) => {
                h.handle_insert_occupant(Some(occ));
            }
            OccupantMessage::Moved(Some(occ)) if untracked(occ) => {
                h.handle_move_occupant(Some(occ));
            }
            OccupantMessage::LotCondition { lot: Some(lot), old_condition, data2 } => {
                h.update_lot_occupants_for_condition_change(
                    Some(lot),
                    (*old_condition).cast_signed(),
                    (*data2).cast_signed(),
                );
            }
            _ => {}
        }
        true
    }

    /// Iterates occupants that need tracking. Builds a type filter for `0x278128a0`, `0xa823821e` and `0xc7cc75f1`, runs the occupant manager's iteration with the on-init callback (passing this manager), then releases the filter.
    pub fn iterate_occupants_that_need_to_be_tracked(&self) {
        let f = Rc::new(OccupantTypesFilter::default());
        f.types.borrow_mut().extend_from_slice(&TRACKED_OCCUPANT_TYPES);
        let filter: Rc<dyn OccupantFilterInterface> = f;
        let om = self.occupant_manager.borrow().clone().expect("SL::spOccupantManager (+0x40) is null");
        om.iterate_occupants_filter(
            iterate_occupants_on_init_callback,
            std::ptr::from_ref::<Self>(self) as *mut c_void,
            None,
            None,
            Some(&filter),
        );
    }

    /// Handles an occupant. Without the scape manager it returns false. With flag 4 set, it passes the occupant to every layer's handler. Returns true.
    pub fn handle_occupant(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        if self.scape_manager.borrow().is_none() {
            return false;
        }
        if !occ.is_flag_set(4) {
            return true;
        }
        let layers: Vec<_> = self.layers.borrow().iter().cloned().collect();
        for l in layers {
            l.handle_occupant(Some(occ));
        }
        true
    }
}

/// Handlers that occupant message dispatch calls, so tests can substitute them. The manager implements this with its own methods.
pub trait AmbienceOccupantHandlers {
    fn handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool;
    fn handle_insert_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool;
    fn handle_move_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool;
    fn update_lot_occupants_for_condition_change(&self, lot: Option<&Rc<dyn LotInterface>>, a: i32, b: i32) -> bool;
}

impl AmbienceOccupantHandlers for AudioAmbienceManager {
    fn handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AudioAmbienceManager::handle_remove_occupant(self, occ)
    }
    fn handle_insert_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AudioAmbienceManager::handle_insert_occupant(self, occ)
    }
    fn handle_move_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        AudioAmbienceManager::handle_move_occupant(self, occ)
    }
    fn update_lot_occupants_for_condition_change(&self, lot: Option<&Rc<dyn LotInterface>>, a: i32, b: i32) -> bool {
        AudioAmbienceManager::update_lot_occupants_for_condition_change(self, lot, a, b)
    }
}

/// Message types that occupant message handling switches on.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_OCCUPANT_MOVED: u32 = <msg::OccupantMoved as MessageId>::ID;
pub const MSG_LOT_CONDITION_CHANGED: u32 = <msg::LotConditionChanged as MessageId>::ID;
/// Occupant types pushed for tracking, in order.
pub const TRACKED_OCCUPANT_TYPES: [u32; 3] = [0x278128a0, 0xa823821e, 0xc7cc75f1];

/// Per-occupant init callback; `data` is the manager. Delegates to [`iterate_occupants_on_init_callback_with`], which runs [`Self::handle_init_occupant`].
pub fn iterate_occupants_on_init_callback(occ: &Rc<dyn OccupantInterface>, manager_ptr: *mut c_void) -> bool {
    iterate_occupants_on_init_callback_with(Some(occ), manager_ptr, &|m, o| {
        m.handle_init_occupant(o);
    })
}

/// Handler run for an occupant when the manager initialises it.
type OccupantInitFn = dyn Fn(&AudioAmbienceManager, Option<&Rc<dyn OccupantInterface>>);

/// A null occupant or manager returns false. Otherwise the manager is reference-counted around the init handler, whose result is ignored, and the function returns true.
pub fn iterate_occupants_on_init_callback_with(
    occ: Option<&Rc<dyn OccupantInterface>>,
    manager_ptr: *mut c_void,
    init: &OccupantInitFn,
) -> bool {
    let Some(occ) = occ else { return false };
    if manager_ptr.is_null() {
        return false;
    }
    // SAFETY: the occupant manager's callback signature is fixed to an opaque `*mut c_void`. The only
    // caller (`iterate_occupants_that_need_to_be_tracked`) passes `self`, which stays alive and is only
    // read through a shared reference for the whole iteration; null was rejected above.
    let m = unsafe { &*(manager_ptr as *const AudioAmbienceManager) };
    // Kept as a real count (observable): the fixtures record the manager's count inside the callback.
    framework::refcount::add_ref(m);
    init(m, Some(occ));
    framework::refcount::release(m);
    true
}

/// The 12 notifications removed on shutdown, in order.
pub const UNSUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::AppFocus,
    msg::RailwayCrossing,
    msg::CityPostInit,
    msg::CityPreShutdown,
    msg::ListenerMoved,
    msg::OccupantInserted,
    msg::OccupantMoved,
    msg::OccupantRemoved,
    msg::LotStateChanged,
    msg::LotConditionChanged,
    msg::AutomatonCallback,
    msg::ExemplarChanged,
];
/// Message types dispatched by the message handler.
pub const MSG_TUNING_CHANGED: u32 = <msg::ExemplarChanged as MessageId>::ID;
pub const MSG_ATTENTION_RECT: u32 = <msg::ListenerMoved as MessageId>::ID;
pub const MSG_AUTOMATON: u32 = <msg::AutomatonCallback as MessageId>::ID;
pub const MSG_FOCUS_CHANGE: u32 = <msg::AppFocus as MessageId>::ID;
pub const MSG_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_SHUTDOWN: u32 = <msg::CityPreShutdown as MessageId>::ID;

/// Tick callback for each occupant; `data` is the manager. Adds a reference, calls [`Self::handle_occupant`], releases the reference, and returns that call's result. A null occupant or manager returns false (a null occupant cannot occur, since the reference is an `Rc`).
pub fn iterate_occupants_on_tick_callback(occ: &Rc<dyn OccupantInterface>, manager_ptr: *mut c_void) -> bool {
    if manager_ptr.is_null() {
        return false;
    }
    // SAFETY: the occupant manager's callback signature is fixed to an opaque `*mut c_void`. The only
    // caller (`do_stage_update`) passes `self`, which stays alive and is only read through a shared
    // reference for the whole iteration; null was rejected above.
    let m = unsafe { &*(manager_ptr as *const AudioAmbienceManager) };
    // Kept as a real count (observable): the fixtures record the manager's count.
    framework::refcount::add_ref(m);
    let r = m.handle_occupant(occ);
    framework::refcount::release(m);
    r
}

/// The layers in list order (the original walks the live list; no call below changes it).
fn layer_snapshot(m: &AudioAmbienceManager) -> Vec<Rc<dyn AmbienceLayerSlots>> {
    m.layers.borrow().iter().cloned().collect()
}

impl AudioAmbienceManager {
    /// Creates a new manager on the heap.
    pub fn create() -> Rc<Self> {
        Self::new()
    }

    /// Shuts the manager down. Removes the system service (returns false without a framework), turns off the sound system's event handler, removes the 12 notifications, removes all layers, and releases the two held objects. Returns true.
    pub fn shutdown(&self) -> bool {
        let Some(fw) = ctx().try_fw() else { return false };
        if let Some(me) = self.me.upgrade() {
            fw.remove_system_service(&(me as av_base::ServiceRef));
        }
        let snd = self.snd_sys.borrow().clone();
        if let Some(s) = snd {
            s.unregister_event_handler(self);
        }
        if let (Some(ms2), Some(target)) = (ctx().try_ms2(), self.target()) {
            UNSUBSCRIPTIONS.remove(&*ms2, &target);
        }
        self.remove_all_layers();
        let scape = self.scape_manager.borrow_mut().take();
        drop(scape);
        let filter = self.ambience_filter.borrow_mut().take();
        drop(filter);
        true
    }

    /// The automaton whose callback message carries `addr` (data 1), among those the manager
    /// registered itself with through `AddCallback`.
    ///
    /// Unlike the original game, `GetVoid1` is the automaton pointer itself; this port's callback
    /// message carries only its address (av_automata B0328), so the manager keeps the automata it
    /// asked for callbacks and finds the sender among them.
    pub fn automaton_at(&self, addr: u64) -> Option<Rc<dyn AutomatonInterface>> {
        self.automata.borrow().get(&addr).and_then(Weak::upgrade)
    }

    /// Updates the attention rectangle from the listener's two rect values, and the zoom from the view utilities; see [`Self::update_attention_rect_with`].
    pub fn update_attention_rect(&self) {
        let l = sfx::listener().expect("SFX::Listener() (null dereference in the original)");
        let mut zoom = 0;
        let mut rot = 0;
        av_iface::services::ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rot);
        self.update_attention_rect_with(&l.attention_point.get(), &l.position.get(), zoom);
    }

    /// `UpdateAttentionRect` after its reads of the listener and the zoom: the square of radius
    /// `zoom_table[zoom]` around the listener (x, z) intersected with the city rect into
    /// `update_rect`, its corners to cells (`PositionToStandardCityCell`), clamped to the city
    /// (spCity's two dimensions minus 1, the low corner at 0) and made even (`& 0x7ffffffe` / `&
    /// ~1`) into the attention rect. A second copy keeps the previous one (the new one the first
    /// time, `bFirstTimeThrough`).
    pub fn update_attention_rect_with(&self, pos: &Vector3, dir: &Vector3, zoom: i32) {
        *self.position.borrow_mut() = *pos;
        *self.direction.borrow_mut() = *dir;
        let (x, z) = (pos.x, pos.z);
        let r = {
            let mut st = self.st.borrow_mut();
            st.zoom = zoom.cast_unsigned();
            st.zoom_table[zoom.wrap::<usize>()]
        };
        let l80 = GridRect { x1: x - r, y1: z - r, x2: r + x, y2: r + z };
        let b = self.st.borrow().city_rect_bits;
        let city_rect = GridRect {
            x1: f32::from_bits(b[0]),
            y1: f32::from_bits(b[1]),
            x2: f32::from_bits(b[2]),
            y2: f32::from_bits(b[3]),
        };
        let rect = {
            let mut st = self.st.borrow_mut();
            let mut ff8 = st.update_rect;
            ff8.intersect_rect(&l80, &city_rect);
            st.update_rect = ff8;
            ff8
        };
        let om = self.occupant_manager.borrow().clone().expect("+0x40 (null dereference in the original)");
        let mut l56 = [0i32; 2];
        let (a, b2) = l56.split_at_mut(1);
        om.position_to_standard_city_cell(rect.x1, rect.y1, &mut a[0], &mut b2[0]);
        let (mut l64, mut l60) = (0i32, 0i32);
        om.position_to_standard_city_cell(rect.x2, rect.y2, &mut l64, &mut l60);
        let city = ctx().city();
        let cells_x = city.cell_count_x();
        let cells_z = city.cell_count_z();
        let left = (if l56[0] < 0 { 0 } else { l56[0] }) & 0x7fff_fffe;
        let top = (if l56[1] > 0 { l56[1] } else { 0 }) & 0x7fff_fffe;
        let max_x = cells_x.wrapping_sub(1);
        let right = (if max_x > l64 { l64 } else { max_x }) & !1;
        let max_z = cells_z.wrapping_sub(1);
        let bottom = (if max_z > l60 { l60 } else { max_z }) & !1;
        let first = THREAD_STATE.with(|tls| tls.b_first_time_through.replace(true));
        let mut st = self.st.borrow_mut();
        st.prev_attention_rect = if first {
            let d = st.attention_rect;
            [d[0].cast_unsigned(), d[1].cast_unsigned(), d[2].cast_unsigned(), d[3].cast_unsigned()]
        } else {
            [left.cast_unsigned(), top.cast_unsigned(), right.cast_unsigned(), bottom.cast_unsigned()]
        };
        st.attention_rect = [left, top, right, bottom];
    }

    /// Handles initialisation. Reads tuning values and sets up the layers and the occupant manager. Sets the city rect from the corner cells (0, 0) and (n - 1, n - 1), where n is the city's cell count in z for both (bug kept). Sets a state value to 1 and updates the attention rect. Creates an occupant filter with count 1, releasing any previous one. Creates a random iterator with two flags set to 1 and resets it. Sets the stage to 0, adds to tick, iterates occupants that need tracking, and sets a flag to 1. Returns true.
    pub fn handle_init_message(&self) -> bool {
        self.read_tuning_values();
        self.create_ambience_layers_from_exemplar_ids();
        let new_manager = ctx().try_occupant_manager();
        let old_manager = self.occupant_manager.borrow().clone();
        let addr = |o: &Option<Rc<dyn OccupantManagerInterface>>| {
            o.as_ref().map_or(std::ptr::null(), |r| Rc::as_ptr(r).cast::<()>())
        };
        if addr(&old_manager) != addr(&new_manager) {
            // OccupantManager is a counted class (its last Release runs Shutdown)
            if let Some(v) = &new_manager {
                framework::refcount::add_ref(&**v);
            }
            *self.occupant_manager.borrow_mut() = new_manager;
            if let Some(v) = old_manager {
                framework::refcount::release(&*v);
            }
        }
        let city = ctx().city();
        city.cell_count_x();
        let cell_count = city.cell_count_z();
        let om = self.occupant_manager.borrow().clone().expect("+0x40 (null dereference in the original)");
        let (mut a, mut b) = (0f32, 0f32);
        om.standard_city_cell_to_position(0, 0, &mut a, &mut b);
        let (mut c, mut d) = (0f32, 0f32);
        let last_cell = cell_count.wrapping_sub(1);
        om.standard_city_cell_to_position(last_cell, last_cell, &mut c, &mut d);
        {
            let mut st = self.st.borrow_mut();
            st.city_rect_bits = [a.to_bits(), b.to_bits(), c.to_bits(), d.to_bits()];
            st.city_rect_set = true;
        }
        self.update_attention_rect();
        let filter = AudioAmbienceManagerOccupantFilter::new();
        drop(self.occupant_filter.borrow_mut().replace(filter as Rc<dyn OccupantFilterInterface>));
        {
            let mut st = self.st.borrow_mut();
            let ri = &mut st.ri;
            if ri.flags != 1 {
                ri.flags = 1;
                ri.state = 1;
            }
            ri.reset(true);
            st.stage = 0;
        }
        let fw = ctx().try_fw().expect("RZ::spFW (null dereference in the original)");
        if let Some(me) = self.me.upgrade() {
            fw.add_to_tick(me as av_base::ServiceRef);
        }
        self.iterate_occupants_that_need_to_be_tracked();
        self.st.borrow_mut().enabled = true;
        true
    }

    /// Updates alarms against the 24-hour clock. The time is `hour + minute / 60` in integer division (so only whole hours), and also the time 24 hours earlier. For each alarm and each value `i`:
    /// - a one-shot alarm (flag clear) whose value has passed since the last check plays its occupant's sound at the occupant's position (start and position events, with a new instance id);
    /// - a ranged alarm (flag set) whose interval [value i, value i+1, wrapping] contains the time, including across midnight, reads property `0x2a53be13` of the occupant. Even `i` adds the sound instance if it is not already sounding, and marks it sounding. Odd `i` removes it if it is sounding, and marks it not sounding.
    ///   Then the last time is stored as the current time.
    pub fn update_alarms(&self) {
        let Some(clock) = ctx().try_clock_24_hour() else { return };
        let hour = clock.get_hour();
        let minute = clock.get_minute();
        if self.alarms.borrow().is_empty() {
            return;
        }
        let time_now = ((minute / 60).cast_signed().to_f32_lossy()) + hour.to_f32_lossy();
        let time_prev = -24.0f32 + time_now;
        let n = self.alarms.borrow().len();
        for k in 0..n {
            let (occ, f8, time, count, values, f31) = {
                let l = self.alarms.borrow();
                let a = l.iter().nth(k).expect("alarm");
                (a.occupant.clone(), a.sound_id, a.time, a.count.cast_signed(), a.values.clone(), a.repeating)
            };
            let occ_rc = || occ.clone().expect("alarm occupant (null dereference in the original)");
            let mut j = 0i32;
            while j < count {
                let idx = j.wrap::<usize>();
                let last_idx = (count.cast_unsigned() as usize).wrapping_sub(1);
                j += 1;
                let value = values[idx];
                if f31 == 0 {
                    if time_now >= value && value > time {
                        let instance_id = crate::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
                        let mut l68 = [0f32; 3];
                        occ_rc().get_position(&mut l68);
                        let ss = self.snd_sys.borrow().clone().expect("+0x38 (null dereference in the original)");
                        let e = ss.event_create(EV_START, f8, instance_id, 1, 0);
                        ss.post_event(e.as_ref());
                        drop(e);
                        let e =
                            ss.event_create(EV_POSITION, instance_id, cvtt64(l68[0]), cvtt64(l68[1]), cvtt64(l68[2]));
                        ss.post_event(e.as_ref());
                    }
                } else {
                    let next_value = values[if last_idx == idx { 0 } else { j.wrap::<usize>() }];
                    if (time_now >= value && next_value > time_now)
                        || (value > next_value && (time_now >= value || (time_prev >= value && next_value > time_prev)))
                    {
                        let mut l68 = 0u32;
                        let props = occ_rc().as_property_holder();
                        if props.is_some() && prop_u32_call(props.as_ref(), PROP_ALARM_SOUND, &mut l68) {
                            let sounding = self.alarms.borrow().iter().nth(k).map_or(0, |a| a.sounding);
                            if idx & 1 == 0 {
                                if sounding == 0 {
                                    self.add_occupant_snd_instance(occ.as_ref(), l68, true);
                                    if let Some(a) = self.alarms.borrow_mut().iter_mut().nth(k) {
                                        a.sounding = 1;
                                    }
                                }
                            } else if sounding != 0 {
                                self.remove_occupant_snd_instance(occ.as_ref(), l68);
                                if let Some(a) = self.alarms.borrow_mut().iter_mut().nth(k) {
                                    a.sounding = 0;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(a) = self.alarms.borrow_mut().iter_mut().nth(k) {
                a.time = time_now;
            }
        }
    }

    /// Shuts the manager down: clears the running flag, removes it from the framework tick list (the framework must be present), removes all layers, and releases the two held service objects. Returns false.
    pub fn handle_shutdown_message(&self) -> bool {
        self.st.borrow_mut().enabled = false;
        let fw = ctx().try_fw().expect("RZ::spFW (null dereference in the original)");
        if let Some(me) = self.me.upgrade() {
            fw.remove_from_tick(&(me as av_base::ServiceRef));
        }
        self.remove_all_layers();
        let manager = self.occupant_manager.borrow_mut().take();
        if let Some(v) = manager {
            // the counted occupant manager (see Init)
            framework::refcount::release(&*v);
        }
        drop(self.occupant_filter.borrow_mut().take());
        false
    }

    /// Handles automaton messages: `event` is Data2, `data` is Data3, and `automaton` is the sender.
    /// Events 12 and 13: when `data` is 20 or 30, plays (13) or stops (12) the automaton's occupant sound. Event 16 plays it only when the event is not 12 and the automaton lacks state 16 (`FindState`).
    /// Event 9, with a sound system: positions the occupant's sound at (x, y, z) when the occupant has the sound property.
    /// Always returns true.
    pub fn handle_automaton_message(
        &self,
        event: u32,
        message_data: u32,
        automaton: Option<Rc<dyn AutomatonInterface>>,
    ) -> bool {
        if event.wrapping_sub(12) < 2 {
            let occupant = match message_data {
                30 | 20 => automaton.as_ref().and_then(|a| a.as_occupant_const()),
                16 => {
                    let a = automaton.as_ref().expect("GetVoid1 (null dereference in the original)");
                    let stop = a.find_state(16).is_some() || (event == 12);
                    let occupant = a.as_occupant_const();
                    self.play_occupant_sound(occupant.as_ref(), !stop);
                    return true;
                }
                _ => return true,
            };
            self.play_occupant_sound(occupant.as_ref(), event != 12);
            return true;
        }
        if event != 9 || self.snd_sys.borrow().is_none() {
            return true;
        }
        let mut pos = [0.0f32; 3];
        let mut snd = 0u32;
        let automaton = automaton.expect("GetVoid1 (null dereference in the original)");
        automaton.get_position(&mut pos);
        let occupant = automaton.as_occupant().expect("AsOccupant (null dereference in the original)");
        let Some(holder) = occupant.as_property_holder() else { return true };
        if !prop_u32(Some(&holder), PROP_OCCUPANT_SOUND, &mut snd) {
            return true;
        }
        let s = self.snd_sys.borrow().clone().expect("+0x38");
        let id = automaton.as_occupant().map_or(0, |o| ptr32(&o));
        s.post_event_data(EV_POSITION, id.wrapping_add(snd), cvtt64(pos[0]), cvtt64(pos[1]), cvtt64(pos[2]));
        true
    }

    /// Restarts timer 3 and, while it reads under 1000 µs, takes the next cell from the random iterator (a shuffled vector or prime step). It iterates the occupants of that cell's 2x2 standard cells through the filter and passes the four cells to every layer's `HandleCell`.
    /// Returns true when the iterator is finished and false when time ran out. Then every layer is updated with the elapsed time and two stored fields.
    pub fn do_stage_update(&self, stage_id: u32) -> bool {
        let elapsed = {
            let mut st = self.st.borrow_mut();
            st.timer_160.restart();
            st.timer_160.get_elapsed_time()
        };

        let done = if elapsed < 1000 {
            loop {
                let (row, col): (i32, i32);
                {
                    let mut st = self.st.borrow_mut();
                    let ri = &mut st.ri;
                    if ri.valid == 2 {
                        break true;
                    }
                    if ri.flags == 0 {
                        let count = (ri.cells.len() as u64).trunc::<i32>();
                        let pos = ri.counter_30;
                        if pos >= count {
                            ri.valid = 2;
                            break true;
                        }
                        let next_pos = pos.wrapping_add(1);
                        ri.counter_30 = next_pos;
                        let e = u32::from(ri.cells[pos.wrap::<usize>()]);
                        row = (e & 0xff).cast_signed();
                        col = (e >> 8).cast_signed();
                        if next_pos == count {
                            ri.valid = 2;
                        }
                    } else {
                        let modulus = ri.modulus;
                        let cur_pos = ri.counter_30;
                        let next_step = cur_pos.wrapping_add(1);
                        ri.counter_30 = next_step;
                        if cur_pos >= modulus {
                            ri.valid = 2;
                            break true;
                        }
                        let left = ri.rect.left;
                        let index = ri.step.wrapping_add(ri.current) % modulus;
                        ri.current = index;
                        let width = 1i32.wrapping_sub(left).wrapping_add(ri.rect.right);
                        let quotient = index / width;
                        col = (index % width).wrapping_add(left);
                        row = quotient.wrapping_add(ri.rect.top);
                        if next_step == modulus {
                            ri.valid = 2;
                        }
                    }
                }
                let x0 = col << 1;
                let z0 = row << 1;
                let l64 = [x0, z0];
                let x1 = (col << 1) + 1;
                let z1 = (row << 1) + 1;
                let l72 = [x1, z1];
                let om = self.occupant_manager.borrow().clone().expect("+0x40 (null dereference in the original)");
                let filt = self.occupant_filter.borrow().clone();
                om.iterate_occupants_by_standard_city_cell_filter(
                    iterate_occupants_on_tick_callback,
                    std::ptr::from_ref::<Self>(self) as *mut c_void,
                    Some(&l64),
                    Some(&l72),
                    filt.as_ref(),
                );
                let layers = layer_snapshot(self);
                for l in &layers {
                    l.handle_cell(x0, z0);
                }
                for l in &layers {
                    l.handle_cell(x1, z0);
                }
                for l in &layers {
                    l.handle_cell(x0, z1);
                }
                for l in &layers {
                    l.handle_cell(x1, z1);
                }
                if self.st.borrow().timer_160.get_elapsed_time() >= 1000 {
                    break false;
                }
            }
        } else {
            false
        };
        for l in layer_snapshot(self) {
            // Lend copies so no borrow is open while the layer runs, then keep what it wrote.
            let mut a = *self.position.borrow();
            let mut b = *self.direction.borrow();
            l.update(stage_id, &mut a, &mut b);
            *self.position.borrow_mut() = a;
            *self.direction.borrow_mut() = b;
        }
        done
    }

    /// When the running flag is set, takes the elapsed milliseconds of timer 4 (then restarts it) and updates alarms.
    /// Stage 0 or 1: sets the random iterator's rect to the attention rect with halved coordinates (right and bottom at least left and top), sets a flag to 1, resets the iterator, begins update on every layer, and moves to stage 2.
    /// Stage 2: runs `do_stage_update`, and moves to stage 3 when it finishes.
    /// Stage 3: ends update on every layer and returns to stage 1.
    /// Other stages (4: paused) do nothing. Always returns true.
    pub fn on_tick(&self, _u2: u32) -> bool {
        let elapsed_ms = {
            let mut st = self.st.borrow_mut();
            if !st.enabled {
                return true;
            }
            let elapsed = st.timer_178.get_elapsed_time();
            st.timer_178.restart();
            elapsed
        };
        self.update_alarms();
        let stage = self.st.borrow().stage;
        match stage {
            0 | 1 => {
                let r = self.st.borrow().attention_rect;
                let v = [r[0] >> 1, r[1] >> 1, r[2] >> 1, r[3] >> 1];
                {
                    let mut st = self.st.borrow_mut();
                    let ri = &mut st.ri;
                    ri.rect.left = v[0];
                    ri.rect.top = v[1];
                    ri.rect.right = v[2];
                    ri.rect.bottom = v[3];
                    if v[2] < v[0] {
                        ri.rect.right = v[0];
                    }
                    if v[3] < v[1] {
                        ri.rect.bottom = v[1];
                    }
                    ri.state = 1;
                    ri.reset(false);
                }
                let rect = self.st.borrow().update_rect;
                for l in layer_snapshot(self) {
                    l.begin_update(&rect);
                }
                self.st.borrow_mut().stage = 2;
                if !self.do_stage_update(elapsed_ms) {
                    return true;
                }
                self.st.borrow_mut().stage = 3;
            }
            2 => {
                if !self.do_stage_update(elapsed_ms) {
                    return true;
                }
                self.st.borrow_mut().stage = 3;
            }
            3 => {}
            _ => return true,
        }
        for l in layer_snapshot(self) {
            l.end_update();
        }
        self.st.borrow_mut().stage = 1;
        true
    }

    /// For each exemplar id, creates a new ambience layer and initialises it. On success, sets its score master volume (from the preferences flag: the stored value if set, otherwise 0) and stores it in the layers list, holding a reference while doing so.
    /// (The failure message is only built, not reported.)
    pub fn create_ambience_layers_from_exemplar_ids(&self) {
        let count = self.st.borrow().layer_exemplar_ids.len().trunc::<i32>();
        if count <= 0 {
            return;
        }
        let mut index = 1;
        loop {
            let id = self.st.borrow().layer_exemplar_ids[(index - 1).wrap::<usize>()];
            let layer = AudioAmbienceLayer::new(id);
            // Kept as a real count (observable): the layer's count is recorded by the fixtures.
            framework::refcount::add_ref(&*layer);
            if layer.init() {
                let prefs = ctx().preferences();
                let bytes = prefs.bytes();
                let (b4, vol) = (bytes[4], u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]));
                AmbienceLayerSlots::set_score_master_volume(&*layer, if b4 == 0 { 0 } else { vol });
                framework::refcount::add_ref(&*layer);
                self.layers.borrow_mut().push_back(layer.clone() as Rc<dyn AmbienceLayerSlots>);
            }
            framework::refcount::release(&*layer);
            if index >= count {
                return;
            }
            index += 1;
        }
    }

    /// Removes the first alarm for that occupant. If it is sounding, removes its sound instance and clears the sounding flag. Releases the occupant, erases the entry, and returns true.
    pub fn remove_alarm_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>, sound_id: u32) -> bool {
        let Some(occ) = occ else { return false };
        let key = Rc::as_ptr(occ).cast::<()>();
        let idx = self
            .alarms
            .borrow()
            .iter()
            .position(|a| a.occupant.as_ref().is_some_and(|o| Rc::as_ptr(o).cast::<()>() == key));
        let Some(i) = idx else { return false };
        let sounding = self.alarms.borrow().iter().nth(i).map_or(0, |a| a.sounding);
        if sounding != 0 {
            self.remove_occupant_snd_instance(Some(occ), sound_id);
            if let Some(a) = self.alarms.borrow_mut().iter_mut().nth(i) {
                a.sounding = 0;
            }
        }
        // the alarm's Release of its occupant: the `Rc` the alarm holds drops with it
        let mut list = self.alarms.borrow_mut();
        let mut tail = list.split_off(i);
        tail.pop_front();
        list.append(&mut tail);
        true
    }
}

/// Releases the held references: the field `ambience_filter`, the timers, the vectors and list nodes, then the remaining held service objects. Layers and alarm occupants are not
/// released here.
impl Drop for AudioAmbienceManager {
    fn drop(&mut self) {
        drop(self.ambience_filter.get_mut().take());
        self.alarms.get_mut().clear();
        self.layers.get_mut().clear();
        drop(self.occupant_filter.get_mut().take());
        if let Some(v) = self.occupant_manager.get_mut().take() {
            // the counted occupant manager (its last Release runs Shutdown)
            framework::refcount::release(&*v);
        }
        drop(self.snd_sys.get_mut().take());
        drop(self.scape_manager.get_mut().take());
    }
}

impl framework::MessageTarget2Interface for AudioAmbienceManager {
    /// Used as an automaton's callback target, which the automaton's callback sender calls directly. The callback message type is routed to `handle_automaton_message` with the event, data and automaton taken from the message; returns true.
    /// Any other type is delivered by the message server to the message2 target.
    fn do_message(&mut self, message: &dyn framework::Message2) -> bool {
        if message.get_type() != <msg::AutomatonCallback as MessageId>::ID {
            return true;
        }
        let automaton = self.automaton_at(message.get_data1());
        self.handle_automaton_message(message.get_data2().trunc::<u32>(), message.get_data3().trunc::<u32>(), automaton)
    }
}

impl MessageTarget2Interface for AudioAmbienceManager {
    /// Dispatches on message type: occupant and lot messages to `handle_occupant_messages`, tuning to `read_tuning_values`, the railway crossing, the listener's move to `update_attention_rect`, automaton callbacks, focus, and the city's init and pre-shutdown. The type tests match exactly the arms of the match.
    /// Returns true except for pre-shutdown. A failed conversion to the standard message type cannot occur for a typed message.
    fn do_message(&self, message: &MessageRef) -> bool {
        match_msg!(message {
            msg::OccupantInserted(m) => {
                self.handle_occupant_messages(Some(&OccupantMessage::Inserted(m.occupant)));
                true
            }
            msg::OccupantRemoved(m) => {
                self.handle_occupant_messages(Some(&OccupantMessage::Removed(m.occupant)));
                true
            }
            msg::OccupantMoved(m) => {
                self.handle_occupant_messages(Some(&OccupantMessage::Moved(m.occupant)));
                true
            }
            msg::LotConditionChanged(m) => {
                let lot = OccupantMessage::LotCondition { lot: m.lot, old_condition: m.old_condition, data2: m.data2 };
                self.handle_occupant_messages(Some(&lot));
                true
            }
            msg::LotStateChanged(_) => {
                self.handle_occupant_messages(Some(&OccupantMessage::LotState));
                true
            }
            msg::ExemplarChanged(_) => {
                self.read_tuning_values();
                true
            }
            // No sender in the original (the catalog's RailwayCrossing is bare): its Object is null.
            msg::RailwayCrossing(_) => {
                self.handle_railway_crossing_message(None);
                true
            }
            msg::ListenerMoved(_) => {
                self.update_attention_rect();
                true
            }
            msg::AutomatonCallback(m) => {
                self.handle_automaton_message(m.event, m.data, self.automaton_at(m.automaton_ptr));
                true
            }
            msg::AppFocus(m) => {
                self.handle_focus_change(m.active.trunc::<u32>());
                true
            }
            msg::CityPostInit(_) => {
                self.handle_init_message();
                true
            }
            msg::CityPreShutdown(_) => {
                self.handle_shutdown_message();
                false
            }
            _ => true,
        })
    }
}

/// Framework service interface: reports the service id and priority 0 and the running flag, and forwards Init, Shutdown, `OnTick`, `OnIdle` and `GetServiceTickPriority` (which is 0).
impl av_base::framework::Service for AudioAmbienceManager {
    fn service_id(&self) -> u32 {
        self.get_service_id()
    }
    fn set_service_id(&self, id: u32) {
        AudioAmbienceManager::set_service_id(self, id);
    }
    fn service_priority(&self) -> i32 {
        self.get_service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        AudioAmbienceManager::is_service_running(self)
    }
    fn set_service_running(&self, running: bool) {
        AudioAmbienceManager::set_service_running(self, running);
    }
    fn init(&self) -> bool {
        AudioAmbienceManager::init(self)
    }
    fn shutdown(&self) -> bool {
        AudioAmbienceManager::shutdown(self)
    }
    fn on_tick(&self, n: u32) -> bool {
        AudioAmbienceManager::on_tick(self, n)
    }
    fn on_idle(&self, n: u32) -> bool {
        AudioAmbienceManager::on_idle(self, n)
    }
}

impl Object for AudioAmbienceManager {
    // Answers queries for the class's own ID and the system-service ID, each returning this with a reference added. Nothing else is provided, not even the manager's own service interface.
    // The class's own ID is its concrete face (generated by the faces tooling).
    // The system-service ID is not exposed as a face: the service methods are the manager's `Service` impl, and `SystemServiceInterface` takes `&mut self`, which a shared object cannot provide.
    framework::interfaces! { AudioAmbienceManager {
        dyn Object,
        struct AudioAmbienceManager,
    } }
}

/// The class's own ID, as its concrete face.
impl framework::object::InterfaceId for AudioAmbienceManager {
    const IID: u32 = CLSID_AUDIO_AMBIENCE_MANAGER;
}
framework::role_slot!(AudioAmbienceManager);

#[allow(clippy::type_complexity)]
#[cfg(test)]
mod state_tests {
    use super::*;

    fn ok<T: Send + Sync>() {}

    #[test]
    fn plain_state_is_send_and_sync() {
        ok::<AmbienceState>();
    }

    #[test]
    fn constructor_defaults() {
        let m = AudioAmbienceManager::new();
        assert_eq!(m.get_service_id(), 0xaa12f911);
        assert!(!m.is_service_running());
        assert!(m.is_enabled());
        assert_eq!(m.stage(), 0);
        assert_eq!(m.ref_count(), 0);
        assert_eq!(m.get_industrial_population(), 0);
        let st = m.st.borrow();
        assert_eq!((st.ri.valid, st.ri.flags, st.ri.state, st.ri.step), (1, 1, 1, 1));
        assert_eq!((st.timer_160.units, st.timer_178.units), (3, 4));
    }

    #[test]
    fn service_flags_round_trip_without_leaving_a_borrow() {
        let m = AudioAmbienceManager::new();
        m.set_service_id(7);
        m.set_service_running(true);
        assert_eq!(m.get_service_id(), 7);
        assert!(m.is_service_running());
        assert!(m.st.try_borrow_mut().is_ok());
    }

    #[test]
    fn focus_change_sets_the_stage() {
        let m = AudioAmbienceManager::new();
        m.handle_focus_change(0);
        assert_eq!(m.stage(), 4);
        m.handle_focus_change(1);
        assert_eq!(m.stage(), 1);
    }
}

#[cfg(test)]
mod tests_handlers_and_rail_crossing;

#[cfg(test)]
mod tests_do_event;
