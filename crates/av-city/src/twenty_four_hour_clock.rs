//! Hour clock system service. It keeps the time of day in seconds, the visual hour, the count of pauses and hidden pauses, and a magnification factor clamped between its minimum and maximum. It also keeps the start-of-night and start-of-day hours, a day/night notice flag, a visual mode, and a reference count.
//! The string field and the trailing object that Shutdown would release are only ever zero, so the Shutdown branch is dead and neither is stored.
//! The timer is [`Timer`]: it accumulates in milliseconds and reports elapsed time in microseconds, with the multiply by 1000 done in 32 bits.
//! Command-line messages are split on spaces.

#![allow(clippy::new_without_default)]

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::{
    IStream, OStream, Object, Percentage, PropertyHolderInterface, Serializable, TwentyFourHourClockInterface,
    VisualTimeMode,
};
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

/// Answers the hour clock interface with the object itself.
pub const IID_24_HOUR_CLOCK: u32 = 0x681bd53a;
/// Answers the serializable interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Answers the message target interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Answers the system service interface with the embedded service.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;
/// Constructs the underlying system service with an ID and a priority.
pub const SERVICE_24_HOUR_CLOCK: u32 = 0xa7e7f92a;
pub const SERVICE_PRIORITY: i32 = -2000000;
/// Returns the class identifier for this object.
pub const CLSID_24_HOUR_CLOCK: u32 = 0xa7e7f929;

/// Messages posted by the hour setter and by the visual time change.
pub const MSG_HOUR_CHANGED: u32 = <msg::HourChanged as MessageId>::ID; // 1148682800
pub const MSG_MINUTE_CHANGED: u32 = <msg::MinuteChanged as MessageId>::ID; // 1148682801
pub const MSG_VISUAL_HOUR_CHANGED: u32 = <msg::VisualHourChanged as MessageId>::ID; // 1148682802
pub const MSG_VISUAL_MINUTE_CHANGED: u32 = <msg::VisualMinuteChanged as MessageId>::ID; // 1148682803
pub const MSG_DAY_NIGHT: u32 = <msg::DayNight as MessageId>::ID; // 1148682804
pub const MSG_PAUSE: u32 = <msg::ClockPause as MessageId>::ID; // 1148682805
pub const MSG_HIDDEN_PAUSE: u32 = <msg::ClockHiddenPause as MessageId>::ID; // 1148682806
/// Cheat-code message delivered to the clock's message handler.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// IDs of the two cheats registered during init.
pub const CHEAT_SET_24_HOUR_CLOCK_TIME: u32 = 0x281f7858; // 673151064
pub const CHEAT_PAUSE_24_HOUR_CLOCK: u32 = 0xc9b73fbb; // -910737477
/// Text that triggers the set-time cheat.
pub const CHEAT_SET_24_HOUR_CLOCK_TIME_STRING: &str = "WhatTimeIzIt";
/// Text that triggers the pause cheat.
pub const CHEAT_PAUSE_24_HOUR_CLOCK_STRING: &str = "Stopwatch";

/// Resource key used to load the simulator tunables, requested as an exemplar.
pub const TUNABLES_TYPE: u32 = 0x6534284a;
pub const TUNABLES_GROUP: u32 = 0xe7e2c2db;
pub const TUNABLES_INSTANCE: u32 = 0xe9590e52;
/// Exemplar properties, in the order of `ReadSimulatorTunableValues`.
pub const PROP_TIME_MAGNIFICATION: u32 = 0x897e709f; // float -> SetTimeMagnification
pub const PROP_EVENT_HOUR_0: u32 = 0x09b73421; // u32 -> +0x78
pub const PROP_EVENT_HOUR_1: u32 = 0x09b73422; // u32 -> +0x7c

// Timer and SDL_GetTicks moved to av_render (step 3a); callers move in step 6.
pub use ::av_render::timer::sdl_get_ticks;
pub use ::av_render::timer::{Timer, set_fake_ticks};

// ---------------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------------

/// `SL::spMS2` as MessageServer2Interface (same access as av_ui simulator).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// libc atoi: spaces, sign, digits (wrapping).
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i32 = 0;
    for c in rest.bytes().take_while(u8::is_ascii_digit) {
        v = v.wrapping_mul(10).wrapping_add(i32::from(c - b'0'));
    }
    if neg { v.wrapping_neg() } else { v }
}

use framework::x86::cvttss2si64;

use framework::x86::cvttss2si as cvttss2si32;

/// Night test: an hour is night when its offset from the night-start hour is less than the offset of the day-start hour. The arithmetic wraps within 24 hours and uses u32.
fn is_night_hour(h: u32, night: u32, day: u32) -> bool {
    let hour_off = h.wrapping_add(24).wrapping_sub(night);
    let day_off = day.wrapping_add(24u32.wrapping_sub(night));
    hour_off % 24 < day_off % 24
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u32;
use framework::cast::*;

// ---------------------------------------------------------------------------------------------
// TwentyFourHourClock
// ---------------------------------------------------------------------------------------------

pub struct TwentyFourHourClock {
    /// Self handle: Init/Shutdown/`do_message` are interface methods called through `&dyn` that hand the
    /// clock to the framework and the message server, so no `Rc` reaches them (docs/ARCHITECTURE.md).
    me: Weak<TwentyFourHourClock>,
    /// Plain-data clock state (everything except the counted handle and the timer).
    st: RefCell<ClockState>,
    /// A counted class (its last release runs Shutdown, `COUNTED_CLASSES`).
    ref_count: framework::refcount::RefCount,
    timer: RefCell<Timer>,
}

/// Plain-data scalars of the 24-hour clock. `Send + Sync`; only ever copied in or out of the
/// `RefCell` by the generated accessors, so no borrow is held across a call out of this object.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClockState {
    service_id: u32,
    service_priority: i32,
    service_tick_priority: i32,
    service_running: bool,
    initialized: bool,
    pause_count: i32,
    hidden_pause_count: i32,
    magnification: f32,
    magnification_min: f32,
    magnification_max: f32,
    /// Seconds of the day.
    time_percentage: u32,
    visual_time_percentage: u32,
    event_hours: [u32; 2],
    day_night_notifications: bool,
    visual_time_mode: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ClockState>();
};

impl ClockState {
    /// Boot values: noon, magnification 100 in [0.05, 2000], night at 20h and day at 4h.
    fn initial() -> Self {
        ClockState {
            service_id: SERVICE_24_HOUR_CLOCK,
            service_priority: SERVICE_PRIORITY,
            service_tick_priority: SERVICE_PRIORITY,
            service_running: false,
            initialized: false,
            pause_count: 0,
            hidden_pause_count: 0,
            magnification: f32::from_bits(1120403456),
            magnification_min: f32::from_bits(1028443341),
            magnification_max: f32::from_bits(1157234688),
            time_percentage: 43200,
            visual_time_percentage: 43200,
            event_hours: [20, 4],
            day_night_notifications: true,
            visual_time_mode: 0,
        }
    }
}

/// Generates a copy-out getter and a copy-in setter per state field, so a borrow never spans
/// the evaluation of a setter's argument.
macro_rules! state_accessors {
    ($($f:ident : $t:ty => $get:ident, $set:ident;)*) => {
        impl TwentyFourHourClock {
            $(
                fn $get(&self) -> $t { self.st.borrow().$f }
                #[allow(dead_code)] // not every field is written outside construction
                fn $set(&self, v: $t) { self.st.borrow_mut().$f = v; }
            )*
        }
    };
}
state_accessors! {
    service_id: u32 => s_service_id, set_s_service_id;
    service_priority: i32 => s_service_priority, set_s_service_priority;
    service_tick_priority: i32 => s_service_tick_priority, set_s_service_tick_priority;
    service_running: bool => s_service_running, set_s_service_running;
    initialized: bool => s_initialized, set_s_initialized;
    pause_count: i32 => s_pause_count, set_s_pause_count;
    hidden_pause_count: i32 => s_hidden_pause_count, set_s_hidden_pause_count;
    magnification: f32 => s_magnification, set_s_magnification;
    magnification_min: f32 => s_magnification_min, set_s_magnification_min;
    magnification_max: f32 => s_magnification_max, set_s_magnification_max;
    time_percentage: u32 => s_time_percentage, set_s_time_percentage;
    visual_time_percentage: u32 => s_visual_time_percentage, set_s_visual_time_percentage;
    event_hours: [u32; 2] => s_event_hours, set_s_event_hours;
    day_night_notifications: bool => s_day_night_notifications, set_s_day_night_notifications;
    visual_time_mode: u32 => s_visual_time_mode, set_s_visual_time_mode;
}

thread_local! {
    static CURRENT_CLOCK: RefCell<std::rc::Weak<TwentyFourHourClock>> = const { RefCell::new(std::rc::Weak::new()) };
}

impl TwentyFourHourClock {
    /// Constructs the clock with magnification 100.0, minimum 0.05, and maximum 2000.0. The time of day starts at 43200 seconds (noon), the start-of-night hour is 20 and the start-of-day hour is 4, and day/night notices are on.
    pub fn new() -> Rc<Self> {
        let c = Self::new_inner();
        CURRENT_CLOCK.with(|w| *w.borrow_mut() = Rc::downgrade(&c));
        c
    }

    /// This exists only in Avenue: the 24-hour clock built last on this thread (the open city's),
    /// for the test kernel's deterministic takeover.
    pub fn current() -> Option<Rc<Self>> {
        CURRENT_CLOCK.with(|w| w.borrow().upgrade())
    }

    /// Restarts the timer on the boot clock. The idle handler adds the timer's elapsed time to the time of day, so this restart sets the starting point for that elapsed time.
    pub fn e2e_restart_timer(&self) {
        self.timer.borrow_mut().restart();
    }

    fn new_inner() -> Rc<Self> {
        Rc::new_cyclic(|me| TwentyFourHourClock {
            me: me.clone(),
            st: RefCell::new(ClockState::initial()),
            ref_count: framework::refcount::RefCount::new(0),
            timer: RefCell::new(Timer::new(3)),
        })
    }

    /// Destructor: the fields are released by Drop, so nothing is done here.
    pub fn drop_d2(&self) {}

    /// Loads the simulator tunables from the resource with the given key and type, without checking the resource manager first. If the resource is missing, returns 0. If it is found, applies the tunables through its property holder and releases that holder.
    pub fn read_simulator_tunable_values(&self) -> u64 {
        if ctx().try_rm().is_none() {
            // Unlike the original game, this does not follow the null pointer: avenue does not install
            // the spRM yet.
            return 0;
        }
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return 0 };
        let key = av_iface::PersistResourceKey {
            type_id: TUNABLES_TYPE,
            group_id: TUNABLES_GROUP,
            instance_id: TUNABLES_INSTANCE,
        };
        let Some(res) = rm.get_resource(&key, 0xa521_60f5) else { return 0 };
        let ex = res
            .role::<dyn av_iface::ResExemplarInterface>()
            .unwrap_or_else(|| panic!("GetResource(0xa52160f5) did not return a cISCResExemplar"));
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test)");
        self.apply_tunables(&*h);
        // Release: the drop of `ex`.
        0
    }

    /// After loading, the magnification starts from its current value and is always applied through the time-magnification setter. The two event hours are stored directly as the start-of-night and start-of-day hours.
    pub fn apply_tunables(&self, h: &dyn PropertyHolderInterface) {
        let mut l44 = self.s_magnification();
        prop_f32(h, PROP_TIME_MAGNIFICATION, &mut l44);
        TwentyFourHourClockInterface::set_time_magnification(self, l44);
        let mut ev = self.s_event_hours();
        prop_u32(h, PROP_EVENT_HOUR_0, &mut ev[0]);
        self.set_s_event_hours(ev);
        prop_u32(h, PROP_EVENT_HOUR_1, &mut ev[1]);
        self.set_s_event_hours(ev);
    }

    /// Does nothing without a server message service. Otherwise posts a standard message with the given type and this clock as sender, carrying two data words, with a zero second argument.
    pub fn post_message_server_message(&self, msg_type: u32, d2: u32, d3: u32) {
        let Some(ms2) = sl_ms2() else { return };
        let msg = StandardMessage::new();
        msg.set_type(msg_type);
        msg.set_data(1, std::ptr::from_ref::<Self>(self) as u64);
        msg.set_unknown(self.me.upgrade().map(|r| {
            framework::concrete_slot::published::<dyn av_iface::TwentyFourHourClockInterface>(r) as Rc<dyn Object>
        }));
        msg.set_data(2, u64::from(d2));
        msg.set_data(3, u64::from(d3));
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
    }

    pub fn change_visual_time(&self, percentage: u32) {
        if self.s_visual_time_percentage() == percentage {
            return;
        }
        let mut old_hour = TwentyFourHourClockInterface::get_visual_hour(self);
        let old_minute = TwentyFourHourClockInterface::get_visual_minute(self);
        self.set_s_visual_time_percentage(percentage);
        let mut new_hour = TwentyFourHourClockInterface::get_visual_hour(self);
        let cur_hour = TwentyFourHourClockInterface::get_visual_hour(self);
        let (minute_bucket, msg_id);
        if cur_hour == old_hour {
            minute_bucket = TwentyFourHourClockInterface::get_visual_minute(self);
            if old_minute / 5 == minute_bucket / 5 {
                return;
            }
            msg_id = MSG_VISUAL_MINUTE_CHANGED;
        } else {
            self.post_message_server_message(MSG_VISUAL_HOUR_CHANGED, new_hour, 0);
            self.post_message_server_message(MSG_VISUAL_MINUTE_CHANGED, new_hour, 0);
            if !self.s_day_night_notifications() {
                return;
            }
            if old_hour == u32::MAX {
                old_hour = TwentyFourHourClockInterface::get_visual_hour(self);
            }
            let [lo, hi] = self.s_event_hours();
            if new_hour == u32::MAX {
                new_hour = TwentyFourHourClockInterface::get_visual_hour(self);
            }
            let was_night = is_night_hour(old_hour, lo, hi);
            let night = is_night_hour(new_hour, lo, hi);
            if was_night == night {
                return;
            }
            new_hour = u32::from(!night);
            minute_bucket = 0;
            msg_id = MSG_DAY_NIGHT;
        }
        self.post_message_server_message(msg_id, new_hour, minute_bucket);
    }

    /// Handles only the cheat message. Its data identifies the cheat, and the text comes through the message's string.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let id = msg::match_msg!(msg {
            msg::Cheat(m) => m.cheat_id,
            _ => return true,
        });
        if id != CHEAT_SET_24_HOUR_CLOCK_TIME && id != CHEAT_PAUSE_24_HOUR_CLOCK {
            return true;
        }
        let text = msg.get_string().unwrap_or_default();
        let argv: Vec<&str> = text.split_whitespace().collect();
        if argv.len() < 2 {
            return true;
        }
        if id == CHEAT_SET_24_HOUR_CLOCK_TIME {
            TwentyFourHourClockInterface::set_hour(self, atoi(argv[1]).cast_unsigned());
            return true;
        }
        // Lowercases the word, then compares it with the known words by length and then content.
        let word = argv[1].to_ascii_lowercase();
        match word.as_str() {
            "pause" => {
                TwentyFourHourClockInterface::pause(self, true);
            }
            "resume" => {
                TwentyFourHourClockInterface::pause(self, false);
            }
            "magnify" if argv.len() >= 3 => {
                TwentyFourHourClockInterface::set_time_magnification(self, atoi(argv[2]).to_f32_lossy());
            }
            _ => {}
        }
        true
    }
}

/// Interface answered by the embedded [`av_base::Service`]. The class itself is the concrete face of that subobject.
impl framework::object::InterfaceId for TwentyFourHourClock {
    const IID: u32 = IID_IGZ_SYSTEM_SERVICE;
}
framework::role_slot!(TwentyFourHourClock);

impl Object for TwentyFourHourClock {
    // Answers the hour clock, serializable, message target, system service and unknown interfaces, returning the matching face of the object. Other IDs go to the base unknown-object query. The typed query does not add a reference, since the Rc is the reference.
    // AddRef increments the count. Release decrements it while the count is at least 2. The last release runs shutdown and drops the object, leaving the count at 0 and returning 0.
    framework::interfaces! { TwentyFourHourClock [ref_count => |o| { TwentyFourHourClockInterface::shutdown(o); o.ref_count.set(0); }] {
        dyn TwentyFourHourClockInterface,
        dyn Serializable,
        dyn framework::message2::MessageTarget2Interface,
        struct TwentyFourHourClock,
        dyn Object,
    } }
}

impl framework::message2::MessageTarget2Interface for TwentyFourHourClock {
    fn do_message(&self, msg: &MessageRef) -> bool {
        TwentyFourHourClock::do_message(self, msg)
    }
}

impl Serializable for TwentyFourHourClock {
    /// Writes the clock's state to the stream. The format is version 2.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        s.set_sint32(self.s_pause_count());
        s.set_float32(self.s_magnification());
        s.set_float32(self.s_magnification_max());
        s.set_uint32(self.s_time_percentage());
        let [lo, hi] = self.s_event_hours();
        s.set_uint32(lo);
        s.set_uint32(hi);
        !s.get_error()
    }

    /// Reads the state from the stream. Streams of version 1 or older contain a timer, which is read into a temporary and discarded after the time of day is read.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        let mut i = self.s_pause_count();
        s.get_sint32(&mut i);
        self.set_s_pause_count(i);
        let mut f = self.s_magnification();
        s.get_float32(&mut f);
        self.set_s_magnification(f);
        let mut f = self.s_magnification_max();
        s.get_float32(&mut f);
        self.set_s_magnification_max(f);
        let mut u = self.s_time_percentage();
        s.get_uint32(&mut u);
        self.set_s_time_percentage(u);
        if ver <= 1 {
            let mut l64 = Timer::new(4);
            ::av_lib::load_save_help::read_rz_timer(s, &mut l64);
        }
        let mut ev = self.s_event_hours();
        s.get_uint32(&mut ev[0]);
        self.set_s_event_hours(ev);
        s.get_uint32(&mut ev[1]);
        self.set_s_event_hours(ev);
        !s.get_error()
    }

    framework::gzclsid! {
        return CLSID_24_HOUR_CLOCK
    }
}

impl av_base::Service for TwentyFourHourClock {
    /// Returns the service identifier.
    fn service_id(&self) -> u32 {
        self.s_service_id()
    }
    /// Sets the service identifier.
    fn set_service_id(&self, id: u32) {
        self.set_s_service_id(id);
    }
    /// Returns the service priority.
    fn service_priority(&self) -> i32 {
        self.s_service_priority()
    }
    /// Returns the service's tick priority.
    fn service_tick_priority(&self) -> i32 {
        self.s_service_tick_priority()
    }
    /// Reports whether the service is running.
    fn is_service_running(&self) -> bool {
        self.s_service_running()
    }
    /// Sets whether the service is running.
    fn set_service_running(&self, running: bool) {
        self.set_s_service_running(running);
    }
    fn init(&self) -> bool {
        TwentyFourHourClockInterface::init(self)
    }
    fn shutdown(&self) -> bool {
        TwentyFourHourClockInterface::shutdown(self)
    }
    fn on_tick(&self, _n: u32) -> bool {
        true
    }
    /// Idle tick: adds the timer's elapsed time, converted to seconds and scaled by the magnification, to the time of day.
    fn on_idle(&self, _n: u32) -> bool {
        if self.s_pause_count() > 0 || self.s_hidden_pause_count() > 0 {
            return true;
        }
        let elapsed = self.timer.borrow().get_elapsed_time();
        // Converts the value to a float, scales it from microseconds to seconds, applies the magnification, and truncates the result to a 32-bit integer.
        let scaled = elapsed.to_f32_lossy() * 1e-6f32 * self.s_magnification();
        let secs = cvttss2si32(scaled).cast_unsigned();
        if secs < 61 {
            return true;
        }
        let step = secs.min(1200);
        let mut cur_hour = TwentyFourHourClockInterface::get_hour(self);
        let old_minute = TwentyFourHourClockInterface::get_minute(self);
        let new_percentage = step.wrapping_add(self.s_time_percentage());
        self.set_s_time_percentage(if new_percentage <= 86399 { new_percentage } else { new_percentage % 86400 });
        let new_hour = TwentyFourHourClockInterface::get_hour(self);
        let new_minute;
        if cur_hour == new_hour {
            new_minute = TwentyFourHourClockInterface::get_minute(self);
            if old_minute / 5 != new_minute / 5 {
                self.post_message_server_message(MSG_MINUTE_CHANGED, cur_hour, new_minute);
            }
        } else {
            self.post_message_server_message(MSG_HOUR_CHANGED, new_hour, 0);
            cur_hour = new_hour;
            new_minute = 0;
            self.post_message_server_message(MSG_MINUTE_CHANGED, cur_hour, new_minute);
        }
        if self.s_visual_time_mode() == 0 {
            self.change_visual_time(self.s_time_percentage());
        }
        self.timer.borrow_mut().restart();
        true
    }
}

impl TwentyFourHourClockInterface for TwentyFourHourClock {
    /// Initialises the service and registers it with the framework: it is added as a system service and to the idle handler, the two cheats are registered, the timer is started with no pause applied, and the simulator tunables are loaded.
    fn init(&self) -> bool {
        if self.s_initialized() {
            return true;
        }
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            fw.add_system_service(me.clone() as av_base::ServiceRef);
            fw.add_to_on_idle(me as av_base::ServiceRef);
        }
        if let Some(ccm) = ctx().try_ccm() {
            // Registers each cheat code with the cheat manager and adds a notification handler for it, targeting this object.
            let me = self.me.upgrade().expect("cSC424HourClock alive") as framework::message2::TargetRef;
            ccm.register_cheat_code(CHEAT_SET_24_HOUR_CLOCK_TIME, CHEAT_SET_24_HOUR_CLOCK_TIME_STRING);
            ccm.add_notification2(&me, CHEAT_SET_24_HOUR_CLOCK_TIME);
            ccm.register_cheat_code(CHEAT_PAUSE_24_HOUR_CLOCK, CHEAT_PAUSE_24_HOUR_CLOCK_STRING);
            ccm.add_notification2(&me, CHEAT_PAUSE_24_HOUR_CLOCK);
        }
        if self.s_pause_count() == 0 && self.s_hidden_pause_count() == 0 {
            self.timer.borrow_mut().start();
        }
        self.read_simulator_tunable_values();
        self.set_s_initialized(true);
        true
    }

    /// The second-field branch in shutdown is dead code; see the module docs.
    fn shutdown(&self) -> bool {
        if !self.s_initialized() {
            return true;
        }
        self.timer.borrow_mut().reset();
        self.set_s_time_percentage(0);
        if let Some(ccm) = ctx().try_ccm() {
            // Removes the notification (`remove_notification2`) and unregisters the cheat code
            // (`unregister_cheat_code`) per cheat.
            let me = self.me.upgrade().expect("cSC424HourClock alive") as framework::message2::TargetRef;
            ccm.remove_notification2(&me, CHEAT_SET_24_HOUR_CLOCK_TIME);
            ccm.unregister_cheat_code(CHEAT_SET_24_HOUR_CLOCK_TIME);
            ccm.remove_notification2(&me, CHEAT_PAUSE_24_HOUR_CLOCK);
            ccm.unregister_cheat_code(CHEAT_PAUSE_24_HOUR_CLOCK);
        }
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            let me = me as av_base::ServiceRef;
            fw.remove_from_on_idle(&me);
            fw.remove_system_service(&me);
        }
        self.set_s_initialized(false);
        true
    }

    fn set_visual_time_mode(&self, mode: VisualTimeMode) {
        if self.s_visual_time_mode() == mode.0 {
            return;
        }
        self.set_s_visual_time_mode(mode.0);
        match mode.0 {
            0 => self.change_visual_time(self.s_time_percentage()),
            2 => self.change_visual_time(0),
            1 => self.change_visual_time(43200),
            _ => {}
        }
    }

    fn get_visual_time_mode(&self) -> VisualTimeMode {
        VisualTimeMode(self.s_visual_time_mode())
    }

    /// Returns the current time as a fraction of the day: the stored u32 value divided by 86400, the number of seconds in a day.
    fn get_time_percentage(&self) -> f32 {
        self.s_time_percentage().to_f32_lossy() / 86400.0f32
    }

    /// Sets the time from a fraction of the day: the percentage is multiplied by 86400 and truncated to an integer. The low 32 bits of that result are then taken modulo 86400, so the time wraps within one day.
    fn set_time_percentage(&self, percentage: &Percentage) {
        let v = cvttss2si64(percentage.0 * 86400.0f32).trunc::<u32>();
        self.set_s_time_percentage(v % 86400);
    }

    fn get_visual_time_percentage(&self) -> f32 {
        self.s_visual_time_percentage().to_f32_lossy() / 86400.0f32
    }

    fn get_hour(&self) -> u32 {
        self.s_time_percentage() / 3600
    }

    fn set_hour(&self, hour: u32) {
        let old_hour = TwentyFourHourClockInterface::get_hour(self);
        let new_hour = if hour <= 23 { hour } else { hour % 24 };
        if new_hour == old_hour {
            return;
        }
        self.set_s_time_percentage(new_hour.wrapping_mul(3600));
        self.post_message_server_message(MSG_HOUR_CHANGED, new_hour, 0);
        self.post_message_server_message(MSG_MINUTE_CHANGED, new_hour, 0);
    }

    fn get_visual_hour(&self) -> u32 {
        self.s_visual_time_percentage() / 3600
    }

    fn get_minute(&self) -> u32 {
        let percentage = self.s_time_percentage();
        let hour = TwentyFourHourClockInterface::get_hour(self);
        hour.wrapping_mul(3600u32.wrapping_neg()).wrapping_add(percentage) / 60
    }

    /// Sets the minute: the new time is the current hour times 3600 plus the given minute times 60.
    fn set_minute(&self, minute: u32) {
        let clamped = if minute <= 59 { minute } else { minute % 60 };
        let h = TwentyFourHourClockInterface::get_hour(self).wrapping_mul(3600);
        self.set_s_time_percentage(clamped.wrapping_mul(60).wrapping_add(h));
    }

    fn get_visual_minute(&self) -> u32 {
        let percentage = self.s_visual_time_percentage();
        let hour = TwentyFourHourClockInterface::get_visual_hour(self);
        hour.wrapping_mul(3600u32.wrapping_neg()).wrapping_add(percentage) / 60
    }

    fn get_seconds(&self) -> i32 {
        let percentage = self.s_time_percentage().cast_signed();
        let hour_part =
            (TwentyFourHourClockInterface::get_hour(self).cast_signed()).wrapping_mul(-3600).wrapping_add(percentage);
        (TwentyFourHourClockInterface::get_minute(self).cast_signed()).wrapping_mul(-60).wrapping_add(hour_part)
    }

    /// Sets the seconds: the new time is the current hour times 3600, plus the given seconds, plus the current minute times 60.
    fn set_seconds(&self, seconds: u32) {
        let clamped = if seconds <= 59 { seconds } else { seconds % 60 };
        let hour_secs = TwentyFourHourClockInterface::get_hour(self).wrapping_mul(3600).wrapping_add(clamped);
        let m = TwentyFourHourClockInterface::get_minute(self);
        self.set_s_time_percentage(m.wrapping_mul(60).wrapping_add(hour_secs));
    }

    fn get_visual_seconds(&self) -> i32 {
        let percentage = self.s_visual_time_percentage().cast_signed();
        let hour_part = (TwentyFourHourClockInterface::get_visual_hour(self).cast_signed())
            .wrapping_mul(-3600)
            .wrapping_add(percentage);
        (TwentyFourHourClockInterface::get_visual_minute(self).cast_signed()).wrapping_mul(-60).wrapping_add(hour_part)
    }

    /// Returns the hour of the first or second scheduled event (index 0 or 1). Any other index returns 0.
    fn get_event_hour(&self, index: i32) -> i32 {
        match index {
            0 => self.s_event_hours()[0].cast_signed(),
            1 => self.s_event_hours()[1].cast_signed(),
            _ => 0,
        }
    }

    fn get_time_magnification(&self, out_magnification: &mut f32) {
        *out_magnification = self.s_magnification();
    }

    /// Stores the magnification and clamps it to the configured range: it is raised to the minimum if below it, and lowered to the maximum if above it. NaN is stored unchanged.
    fn set_time_magnification(&self, x1: f32) -> bool {
        self.set_s_magnification(x1);
        let min_mag = self.s_magnification_min();
        if min_mag > x1 {
            self.set_s_magnification(min_mag);
        }
        let max_mag = self.s_magnification_max();
        if self.s_magnification() > max_mag {
            self.set_s_magnification(max_mag);
        }
        true
    }

    fn get_time_magnification_min_max(&self, out_min: &mut f32, out_max: &mut f32) {
        *out_min = self.s_magnification_min();
        *out_max = self.s_magnification_max();
    }

    /// The new maximum is the larger of the two arguments (x1 if x1 > x2, otherwise x2).
    fn set_time_magnification_min_max(&self, x1: f32, x2: f32) -> bool {
        self.set_s_magnification_min(x1);
        self.set_s_magnification_max(if x1 > x2 { x1 } else { x2 });
        true
    }

    fn pause(&self, paused: bool) -> bool {
        let count = self.s_pause_count();

        let state = if paused {
            self.set_s_pause_count(count.wrapping_add(1));
            if count != 0 {
                return true;
            }
            if self.s_hidden_pause_count() == 0 {
                self.timer.borrow_mut().stop();
            }
            1
        } else {
            if count <= 0 {
                return true;
            }
            let new_count = count - 1;
            self.set_s_pause_count(new_count);
            if new_count != 0 {
                return true;
            }
            if self.s_hidden_pause_count() == 0 {
                self.timer.borrow_mut().start();
            }
            0
        };
        self.post_message_server_message(MSG_PAUSE, state, 0);
        true
    }

    fn is_paused(&self) -> bool {
        self.s_pause_count() > 0
    }

    fn hidden_pause(&self, hidden: bool) -> bool {
        let count = self.s_hidden_pause_count();

        let state = if hidden {
            self.set_s_hidden_pause_count(count.wrapping_add(1));
            if count != 0 {
                return true;
            }
            if self.s_pause_count() == 0 {
                self.timer.borrow_mut().stop();
            }
            1
        } else {
            if count <= 0 {
                return true;
            }
            let new_count = count - 1;
            self.set_s_hidden_pause_count(new_count);
            if new_count != 0 {
                return true;
            }
            if self.s_pause_count() == 0 {
                self.timer.borrow_mut().start();
            }
            0
        };
        self.post_message_server_message(MSG_HIDDEN_PAUSE, state, 0);
        true
    }

    fn is_hidden_paused(&self) -> bool {
        self.s_hidden_pause_count() > 0
    }

    fn is_night(&self) -> bool {
        let [lo, hi] = self.s_event_hours();
        is_night_hour(TwentyFourHourClockInterface::get_visual_hour(self), lo, hi)
    }

    /// When enabling, posts the day/night transition notification with value 1 if it is currently day.
    fn enable_day_night_transition_notifications(&self, enabled: bool) {
        if self.s_day_night_notifications() == enabled {
            return;
        }
        self.set_s_day_night_notifications(enabled);
        if !enabled {
            return;
        }
        let [lo, hi] = self.s_event_hours();
        let night = is_night_hour(TwentyFourHourClockInterface::get_visual_hour(self), lo, hi);
        self.post_message_server_message(MSG_DAY_NIGHT, u32::from(!night), 0);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_behaviour;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn clock_state_is_send_sync_and_boots_at_noon() {
        fn ok<T: Send + Sync>() {}
        ok::<ClockState>();
        let s = ClockState::initial();
        assert_eq!(s.time_percentage, 43200);
        assert_eq!(s.event_hours, [20, 4]);
        assert!(s.day_night_notifications && !s.initialized && !s.service_running);
        assert!(s.magnification_min < s.magnification && s.magnification < s.magnification_max);
    }

    #[test]
    fn accessors_round_trip_without_overlapping_borrows() {
        let c = TwentyFourHourClock::new_inner();
        c.set_s_pause_count(c.s_pause_count() + 2);
        assert_eq!(c.s_pause_count(), 2);
        c.set_s_event_hours([1, 2]);
        assert_eq!(c.s_event_hours(), [1, 2]);
    }
}
