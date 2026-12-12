//! Simulator service that drives the city's simulation clock, pauses, speed and per-agent scheduling.
//! Holds the started and in-tick flags, the city-founded flag, three pause counters (normal, hidden, emergency), the speed, the sim time, three frame timers, the ms-per-tick and frame-rate settings, the calibrator, the 11 interval data and marks, the game date, the speed thresholds, the float dilation vector, and the 11 agent sets with their iterators.
//! Each agent set is a `BTreeMap` keyed by the target's creation serial (0 for null), taken when the simulator first sees the target, so the agents of a set run in creation order wherever they were allocated. An iterator is the key of its node, with None meaning the end.
//! The three frame timers are `Timers` over `av_win::rz::ticks_ms`.
//! The cheat command line is split on spaces, with no quote handling.
//! High-resolution clocks use `mach_absolute_time`, the same source SDL2 uses on macOS; `set_perf_clock` replaces it in tests.

#![allow(clippy::new_without_default)]

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};
use std::rc::{Rc, Weak};

use ::av_lib::limit_timer::LimitTimerCalibrator;

use av_base::framework::{Service, ServiceRef};
use av_iface::{DateInterface, IStream, OStream, Object, SimulatorInterface, VariantInterface};
use av_win::controls::value_support::{Timer, timer_units};
use framework::EngineString;
use framework::cast::*;
use framework::date::{JulianDate, SharedDate};
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage, TargetRef};

/// Interface ID of the simulator's primary subobject, for query-interface lookups.
pub const IID_SIMULATOR: u32 = 0x8695664e;
/// Interface ID of the serializable subobject, returned by query-interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Service ID and priority this service registers with the system-service base at construction.
pub const SERVICE_SIMULATOR: u32 = 0x46956659;
/// Priority given to the system-service base when the simulator is constructed.
pub const SERVICE_PRIORITY_SIMULATOR: i32 = -2_000_000;
pub const SERVICE_PRIORITY: i32 = -2000000;
/// Class ID used to create the simulator.
pub const CLSID_SIMULATOR: u32 = 0x2990c1e5;

/// Message posted when the simulation speed is set; data1 is the new speed.
pub const MSG_SIM_SPEED: u32 = <msg::SimSpeed as MessageId>::ID;
/// Message posted on pause and on resume; data1 is 1 when paused, 0 when resumed.
pub const MSG_PAUSE: u32 = <msg::Pause as MessageId>::ID;
/// Messages posted on hidden pause and hidden resume.
pub const MSG_HIDDEN_PAUSE: u32 = <msg::HiddenPause as MessageId>::ID;
/// Messages posted on emergency pause and emergency resume.
pub const MSG_EMERGENCY_PAUSE: u32 = <msg::EmergencyPause as MessageId>::ID;
/// First interval message; interval i is sent as `MSG_INTERVAL_BASE` + i.
pub const MSG_INTERVAL_BASE: u32 = <msg::IntervalBase as MessageId>::ID;
/// Idle-time message sent to the agents of interval 10.
pub const MSG_IDLE: u32 = <msg::Idle as MessageId>::ID;
/// The city's post-init message; receiving it releases the hidden pause set at init.
pub const MSG_NOTIFY_RESUME: u32 = <msg::CityPostInit as MessageId>::ID;
/// Command ID for getting the simulation date, registered at init.
pub const MSG_GET_SIM_DATE: u32 = <msg::GetSimDate as MessageId>::ID;
/// Cheat notification message.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
pub const CHEAT_SET_TARGET_FRAME_RATE: u32 = 180387364; // Cheat-code identifier for the target frame rate command.
/// Key (type, group, instance) of the simulator tunables instance read at setup.
pub const TUNABLES_KEY: (u32, u32, u32) = (0x6534284a, 0xe7e2c2db, 0xe9590e52);
/// Tunable property holding the speed thresholds.
pub const PROP_SPEED_THRESHOLDS: u32 = 0x89590e6d;
pub const PROP_TIME_DILATION: u32 = 0x89590e6e;
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const CHEAT_SIMULATOR_DATE: u32 = -1971798273i32 as u32;
/// Notifications added at init and removed at shutdown, in the order listed.
pub const SUBSCRIPTIONS: msg::Subscriptions = msg::subscriptions![msg::CityPostInit, msg::GetSimDate];
/// The post-init notification alone; it is removed once the city's post-init message has been handled.
const POST_INIT: msg::Subscriptions = msg::subscriptions![msg::CityPostInit];

/// Text of the frame-rate cheat command, matching the game's own cheat strings.
pub const CHEAT_STRING_SET_TARGET_FRAME_RATE: &str = "FPS";
pub const CHEAT_STRING_SIMULATOR_DATE: &str = "SimDate";

/// The limit-timer conversion coefficients live in av_lib's `limit_timer` module, which owns the limit timer; they are re-exported here.
pub use ::av_lib::limit_timer::{limit_timer_coeffs, set_limit_timer_coeffs};

/// High-resolution clocks read by the Mac frame timer and the calibrator: `SDL_GetPerformanceCounter`, `SDL_GetPerformanceFrequency` and `mach_absolute_time`. Tests swap them for deterministic clocks. Test builds only; the game reads `framework::clock`.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct PerfClock {
    pub counter: Rc<dyn Fn() -> u64>,
    pub frequency: Rc<dyn Fn() -> u64>,
    pub mach_time: Rc<dyn Fn() -> u64>,
}

#[cfg(test)]
thread_local! {
    static PERF_CLOCK: RefCell<Option<PerfClock>> = const { RefCell::new(None) };
}

/// Swaps (or, with `None`, restores) the thread's clocks (tests).
#[cfg(test)]
pub(crate) fn set_perf_clock(c: Option<PerfClock>) {
    PERF_CLOCK.with(|p| *p.borrow_mut() = c);
}

#[cfg(test)]
fn perf_clock() -> Option<PerfClock> {
    PERF_CLOCK.with(|p| p.borrow().clone())
}

#[cfg(not(test))]
struct PerfClock {
    counter: fn() -> u64,
    frequency: fn() -> u64,
    mach_time: fn() -> u64,
}

#[cfg(not(test))]
fn perf_clock() -> Option<PerfClock> {
    None
}

/// `mach_absolute_time` (libSystem import), through the platform clock (`framework::clock`: virtual
/// in the test kernel's deterministic mode).
fn mach_absolute_time() -> u64 {
    if let Some(c) = perf_clock() {
        return (c.mach_time)();
    }
    framework::clock::mach_absolute_time()
}

/// Performance counter on macOS: `mach_absolute_time`, as SDL2 reads it.
fn sdl_get_performance_counter() -> u64 {
    if let Some(c) = perf_clock() {
        return (c.counter)();
    }
    framework::clock::sdl_get_performance_counter()
}

/// Performance frequency on macOS: denom * 1000000000 / numer, from `mach_timebase_info`.
fn sdl_get_performance_frequency() -> u64 {
    if let Some(c) = perf_clock() {
        return (c.frequency)();
    }
    framework::clock::sdl_get_performance_frequency()
}

/// Reads the current timer cycle from the SDL performance counter.
fn timer_get_timer_cycle() -> u64 {
    sdl_get_performance_counter()
}

/// Seconds per timer cycle: 1.0 / frequency.
fn timer_seconds_to_timer_cycles_ratio() -> f64 {
    1.0 / sdl_get_performance_frequency().to_f64_lossy()
}

/// Milliseconds per CPU cycle: 1000.0 / frequency.
fn timer_milliseconds_to_cpu_cycles_ratio() -> f64 {
    1000.0 / sdl_get_performance_frequency().to_f64_lossy()
}

/// This exists only in Avenue: deterministic test-kernel driver state; its schedule is the reference for
/// end-to-end runs.
pub mod e2e {
    use std::cell::Cell;

    /// av_e2e.c kSimSpeed (82).
    pub const SIM_SPEED: i32 = 2;
    /// av_e2e.c kMaxMsPerTick (83): `OnTick`'s 15 ms floor when kStepMs passed since the last tick.
    pub const MAX_MS_PER_TICK: u32 = 15;

    thread_local! {
        /// av_e2e.c `g_state == S_DRIVE`: a city was taken over; OnTick is one step per frame.
        pub(crate) static DRIVING: Cell<bool> = const { Cell::new(false) };
        /// av_e2e.c `g_steps`.
        pub(crate) static STEPS: Cell<u64> = const { Cell::new(0) };
        /// av_e2e.c `g_city_steps`: steps since the last takeover.
        pub(crate) static CITY_STEPS: Cell<u64> = const { Cell::new(0) };
    }

    /// True while a taken-over city is driven (deterministic mode).
    pub fn driving() -> bool {
        DRIVING.with(std::cell::Cell::get)
    }

    /// The city went away (`sc4e2e_scenario.c` `scenario_city_closed` 568): `OnTick` is the original's
    /// again until the next takeover.
    pub fn city_closed() {
        DRIVING.with(|d| d.set(false));
    }

    /// Sim steps since the process started.
    pub fn steps() -> u64 {
        STEPS.with(std::cell::Cell::get)
    }

    /// Sim steps since the last takeover.
    pub fn city_steps() -> u64 {
        CITY_STEPS.with(std::cell::Cell::get)
    }

    /// A function called with the step number.
    pub type StepHook = std::rc::Rc<dyn Fn(u64)>;

    thread_local! {
        /// Called right before each step with the step number (the test dylib logs its trace
        /// line at the same point): the test kernel's per-step trace.
        static BEFORE_STEP: std::cell::RefCell<Option<StepHook>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Sets (or clears) the function called right before each step.
    pub fn set_before_step(f: Option<StepHook>) {
        BEFORE_STEP.with(|h| *h.borrow_mut() = f);
    }

    pub(crate) fn before_step() {
        if let Some(f) = BEFORE_STEP.with(|h| h.borrow().clone()) {
            f(steps());
        }
    }

    thread_local! {
        /// Whether the automata run in the driven city ([`set_automata_running`]).
        static AUTOMATA_RUNNING: Cell<bool> = const { Cell::new(false) };
    }

    /// Lets the automata (vehicles, pedestrians, aircraft, watercraft) run in the driven city (`true`), or holds
    /// them paused at the takeover and before every step (`false`, the default). The test dylib holds them
    /// paused the same way; its `SC4E2E_AUTOMATA=1` switch lets them run, so the two binaries can be compared
    /// both ways.
    pub fn set_automata_running(on: bool) {
        AUTOMATA_RUNNING.with(|a| a.set(on));
    }

    /// Whether the automata run in the driven city ([`set_automata_running`]).
    pub fn automata_running() -> bool {
        AUTOMATA_RUNNING.with(Cell::get)
    }

    /// The automata manager's paused flag as the driver holds it: paused unless [`automata_running`].
    pub fn hold_automata() {
        av_automata::automata::set_sim_speed_paused(!automata_running());
    }
}

/// `d_100a1ac68`: frames per second per speed (read from the binary).
const FRAME_RATE_BY_SPEED: [i32; 3] = [30, 20, 15];

/// This exists only in Avenue: when a display period is set (windowed app only, never the test kernel or automated runs),
/// each frame's sim-loop budget is max(period - frame time, `MIN_SLICE_MS`), capped at the built-in cap.
/// The same passes run in the same order, cut into shorter slices with a draw between them.
/// Game time still follows the wall clock: the day advances on the day timer's wall-time threshold. Only how often the loop yields to the frame changes.
/// `max_ms_per_tick`, as written to save data, keeps its built-in value; the slice is held in `loop_slice`.
/// Setting `AVENUE_ORIGINAL_FPS_CAP=1` restores the built-in cap.
pub mod frame_decoupling {
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The display's frame period in ms; 0 = the original's cap.
    static PERIOD_MS: AtomicU32 = AtomicU32::new(0);

    /// Minimum slice per frame, so a costly frame still leaves the sim working.
    /// The slice is only an upper bound; the loop ends early once a full pass had no due work (`on_tick`).
    /// The floor is 1 ms (was 4). It keeps the bound non-zero when drawing took the whole period, since idle agents get a third of the budget as their time limit and would get nothing with 0 ms.
    pub const MIN_SLICE_MS: u32 = 1;

    /// An idle pass taking at least this many microseconds counts as having work.
    /// The idle message returns no did-something result, and an idle agent with nothing queued returns in a few microseconds, so elapsed time is the only signal.
    pub const IDLE_WORK_US: u128 = 100;

    /// Slice for one frame in the decoupled loop: the display period left after drawing (drawn ms), at least [`MIN_SLICE_MS`], plus repayment of owed sim time, never above `max_ms_per_tick` (the built-in cap).
    /// Repayment per frame is capped at half the period. Paying the whole debt in one frame made frame times alternate (17 ms / 45 ms at 60 Hz); spread over later frames, the sim still gets its time back within the ledger's wall second.
    /// Only the decoupled path calls this; the built-in cap and the test kernel never do.
    pub fn ledger_slice(period: u32, drawn: u32, max_ms_per_tick: u32, owed: u32) -> u32 {
        let base = period.saturating_sub(drawn).max(MIN_SLICE_MS).min(max_ms_per_tick);
        let repay = owed.min(period / 2);
        base.saturating_add(repay).min(max_ms_per_tick)
    }

    /// Pacing wait of the last frame in ms; `WAIT_UNFED` until the front end reports one.
    static LAST_WAIT_MS: AtomicU32 = AtomicU32::new(WAIT_UNFED);
    const WAIT_UNFED: u32 = u32::MAX;

    /// Time kept free at the end of a frame for presenting and compositing.
    pub const PRESENT_MARGIN_MS: f32 = 1.0;

    /// Reports how long the last frame spent waiting for the display (pacing), so the sim slice can be sized from the real draw cost. Any thread. Without reports the older ledger slice is used.
    pub fn note_pacing_wait_ms(ms: u32) {
        LAST_WAIT_MS.store(ms, Ordering::Relaxed);
    }

    /// The last reported pacing wait, if the front end reports it.
    pub fn pacing_wait_ms() -> Option<u32> {
        Some(LAST_WAIT_MS.load(Ordering::Relaxed)).filter(|&ms| ms != WAIT_UNFED)
    }

    /// Smooths the draw cost: one new sample moves the average a quarter of the way.
    pub fn smooth_draw_ms(avg: f32, sample: f32) -> f32 {
        if avg <= 0.0 { sample.max(0.0) } else { avg + (sample.max(0.0) - avg) * 0.25 }
    }

    /// Deadline-based slice for one frame: what is left of the period after the average draw cost and the present margin, at least [`MIN_SLICE_MS`] and never above `max_ms_per_tick`.
    /// Unlike [`ledger_slice`] it adds no repayment, so a heavy city is not pushed past the frame deadline.
    pub fn deadline_slice(period: u32, draw_avg_ms: f32, max_ms_per_tick: u32) -> u32 {
        let left = (f32::from(u16::try_from(period).unwrap_or(u16::MAX)) - PRESENT_MARGIN_MS - draw_avg_ms).max(0.0);
        (left as u32).max(MIN_SLICE_MS).min(max_ms_per_tick)
    }

    /// Sets the display's frame period (ms, `None` or 0: the original's cap). Any thread.
    pub fn set_display_period_ms(ms: Option<u32>) {
        PERIOD_MS.store(ms.unwrap_or(0), Ordering::Relaxed);
        LAST_WAIT_MS.store(WAIT_UNFED, Ordering::Relaxed);
    }

    /// The display's frame period, when the decoupled path is on.
    pub fn display_period_ms() -> Option<u32> {
        Some(PERIOD_MS.load(Ordering::Relaxed)).filter(|&ms| ms != 0)
    }
}

/// Exists only in Avenue (`AVENUE_FRAME_LOG=1`): every 300 frames of a city, the game day and how
/// many simulation passes ran (`TimePassage` + Agents + `IdleTime`), to compare the decoupled
/// loop's simulation throughput with the original cap's (B0417).
mod sim_log {
    use framework::cast::*;
    use std::cell::Cell;
    thread_local! {
        static ON: bool = std::env::var_os("AVENUE_FRAME_LOG").is_some();
        static PASSES: Cell<u64> = const { Cell::new(0) };
        static FRAMES: Cell<u32> = const { Cell::new(0) };
        static START: Cell<Option<(std::time::Instant, u32)>> = const { Cell::new(None) };
    }
    pub fn pass() {
        PASSES.with(|p| p.set(p.get() + 1));
    }
    pub fn frame(day: u32, slice: Option<u32>) {
        if !ON.with(|o| *o) {
            return;
        }
        let start = START.with(|s| {
            *s.get().get_or_insert_with(|| {
                let v = (std::time::Instant::now(), day);
                s.set(Some(v));
                v
            })
        });
        let n = FRAMES.with(|f| {
            f.set(f.get() + 1);
            f.get()
        });
        if n.is_multiple_of(300) {
            let secs = start.0.elapsed().as_secs_f64();
            let passes = PASSES.with(Cell::get);
            eprintln!(
                "avenue: sim-log day {day} (+{} in {secs:.1} s) passes {passes} ({:.0}/s) slice {slice:?}",
                day.saturating_sub(start.1),
                passes.to_f64_lossy() / secs
            );
        }
    }
}

/// Entry for one scheduled agent: its target, active flag, name and mask.
#[derive(Clone)]
pub struct AgentInfo {
    pub target: Option<TargetRef>,
    pub enabled: bool,
    /// Port (speed): the original copies the node's EngineString only by reference; `node` clones the
    /// whole `AgentInfo` on every agent visit of `SimulateAgents` / `SimulateIdleTime` (many per
    /// frame), so a shared `Rc<str>` keeps that clone free of heap allocations.
    pub name: Rc<str>,
    pub flags: u32,
}

/// The target's address (0 for null): which object it is, never where it comes in a set.
fn target_address(t: Option<&TargetRef>) -> usize {
    t.map_or(0, |r| Rc::as_ptr(r).cast::<()>() as usize)
}

/// The creation serials of the targets the simulator has seen, looked up by address and never
/// iterated. The weak reference keeps a dropped target's address from being given to another object,
/// so an address here always means the same target.
type AgentSerials = BTreeMap<usize, (Weak<dyn framework::message2::MessageTarget2Interface>, u64)>;

/// Weekday of a Julian day, computed via [`framework::date::SharedDate`].
fn week_day(jday: u32) -> u32 {
    SharedDate::new(jday).week_day()
}

// atoi from the C library: spaces, sign, digits.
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

/// Dropping the simulator frees its three frame timers, eleven agent sets, float vector, game date and service base. Nothing else happens; this is the automatic drop of the fields.
pub struct Simulator {
    me: Weak<Simulator>,
    st: RefCell<SimulatorState>,
    /// Scheduling priority of the system service, -2000000.
    service_priority: i32,
    day_timer: Timer,
    frame_timer: Timer,
    interval_data: RefCell<[u32; 11]>,
    interval_flag: RefCell<[u8; 11]>,
    /// The embedded game date returned by the simulation-date getter.
    date: Rc<SharedDate>,
    ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    speed_thresholds: RefCell<[u32; 3]>,
    dilation: RefCell<Vec<f32>>,
    agents: RefCell<[BTreeMap<u64, AgentInfo>; 11]>,
    iters: RefCell<[Option<u64>; 11]>,
    /// One serial per target for all the sets, kept after a removal so a re-added target returns to
    /// its place.
    serials: RefCell<AgentSerials>,
    tick_timer: Timer,
}

/// Plain-data members of `Simulator`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct SimulatorState {
    /// Service ID of the system-service base, set at construction and whenever it is changed.
    service_id: u32,
    /// Whether the service is currently running.
    service_running: bool,
    initialized: bool,
    in_tick: u8,
    city_established: u8,
    pause_count: i32,
    hidden_pause_count: i32,
    emergency_pause_count: i32,
    sim_speed: i32,
    sim_time: i32,
    pause_allowed: u8,
    max_ms_per_tick: u32,
    /// This exists only in Avenue ([`frame_decoupling`]): this `OnTick`'s loop budget when the
    /// display period is
    /// set; `None` (always outside `on_tick`, and in the test kernel) is `max_ms_per_tick`.
    loop_slice: Option<u32>,
    /// This exists only in Avenue: count of agent messages sent by the agent-scheduling passes (simulate agents and
    /// begin new interval).
    /// `on_tick` compares it across a pass to see whether any agent was due. Never read by the simulation logic itself.
    agent_sends: u32,
    /// This exists only in Avenue (B0417 sim budget ledger, decoupled path only): ms of sim loop
    /// time the original's cap would have given in the current wall second that a frame cut short
    /// while passes still had due work; paid back by raising later slices (bounded by
    /// `max_ms_per_tick`). Cleared when a frame ends because nothing was due, and every wall
    /// second. Never read by the original.
    sim_owed_ms: u32,
    /// Live decoupled path: smoothed draw cost of a frame (without sim slice or pacing wait) and the last slice's spent ms.
    draw_avg_ms: f32,
    last_slice_spent_ms: u32,
    /// This exists only in Avenue: start of the ledger's current wall second.
    sim_owed_since: Option<std::time::Instant>,
    mode: i32,
    day_threshold: u32,
    target_frame_rate: i32,
    speed_threshold_extra: i32,
    /// The limit timer calibrator (`LimitTimerCalibrator`).
    calibrator: LimitTimerCalibrator,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<SimulatorState>();
};

crate::plain_state::plain_state_accessors!(Simulator, st, {
    service_id / put_service_id: u32,
    service_running / put_service_running: bool,
    initialized / put_initialized: bool,
    in_tick / put_in_tick: u8,
    city_established / put_city_established: u8,
    pause_count / put_pause_count: i32,
    hidden_pause_count / put_hidden_pause_count: i32,
    emergency_pause_count / put_emergency_pause_count: i32,
    sim_speed / put_sim_speed: i32,
    sim_time / put_sim_time: i32,
    pause_allowed / put_pause_allowed: u8,
    max_ms_per_tick / put_max_ms_per_tick: u32,
    loop_slice / put_loop_slice: Option<u32>,
    agent_sends / put_agent_sends: u32,
    sim_owed_ms / put_sim_owed_ms: u32,
    draw_avg_ms / put_draw_avg_ms: f32,
    last_slice_spent_ms / put_last_slice_spent_ms: u32,
    sim_owed_since / put_sim_owed_since: Option<std::time::Instant>,
    mode / put_mode: i32,
    day_threshold / put_day_threshold: u32,
    target_frame_rate / put_target_frame_rate: i32,
    speed_threshold_extra / put_speed_threshold_extra: i32,
    calibrator / put_calibrator: LimitTimerCalibrator,
});

impl Simulator {
    /// At the end of construction, the limit timer's global coefficients are written from the calibrator value.
    pub fn new() -> Rc<Self> {
        let sim = Rc::new_cyclic(|me| Simulator {
            me: me.clone(),
            st: RefCell::new(SimulatorState {
                calibrator: LimitTimerCalibrator::new(
                    timer_milliseconds_to_cpu_cycles_ratio(),
                    timer_seconds_to_timer_cycles_ratio(),
                ),
                service_id: SERVICE_SIMULATOR,
                service_running: false,
                initialized: false,
                in_tick: 0,
                city_established: 0,
                pause_count: 0,
                hidden_pause_count: 0,
                emergency_pause_count: 0,
                sim_speed: 3,
                sim_time: 0,
                pause_allowed: 1,
                max_ms_per_tick: 15,
                loop_slice: None,
                agent_sends: 0,
                sim_owed_ms: 0,
                draw_avg_ms: 0.0,
                last_slice_spent_ms: 0,
                sim_owed_since: None,
                mode: 4,
                day_threshold: 100,
                target_frame_rate: 15,
                speed_threshold_extra: 100,
            }),
            service_priority: SERVICE_PRIORITY_SIMULATOR,
            day_timer: Timer::new(timer_units::MILLISECONDS),
            frame_timer: Timer::new(timer_units::MILLISECONDS),
            interval_data: RefCell::new([0; 11]),
            interval_flag: RefCell::new([0; 11]),
            date: SharedDate::new_rc(JulianDate::new(1, 1, 2000).jday()),
            ms2: RefCell::new(None),
            // 4294967301000: low 5000, high 1000; `speed_threshold_extra` = 100.
            speed_thresholds: RefCell::new([5000, 1000, 100]),
            dilation: RefCell::new(vec![0.0; 5]),
            agents: RefCell::new(Default::default()),
            iters: RefCell::new([None; 11]),
            serials: RefCell::new(BTreeMap::new()),
            tick_timer: Timer::new(timer_units::MILLISECONDS),
        });
        sim.publish_limit_timer_coeffs();
        sim
    }

    /// Test-only: returns the running simulator for the test kernel's deterministic driver (see [`e2e`]).
    /// It is found through the system service registry under the class's service id. Init registers it and Shutdown removes it.
    pub fn current() -> Option<Rc<Simulator>> {
        ctx().service::<Simulator>(SERVICE_SIMULATOR)
    }

    /// The deterministic-mode takeover, simulator part (av_e2e.c takeover 873-889, after each
    /// LoadCity): the limit timer coefficients fixed to the virtual clock (1 ms = `ms_to_mach(1)`
    /// units; `OnTick`'s calibrator no longer runs), sets the sim speed to `SIM_SPEED` (2),
    /// `Resume()` until the pause count is 0 and `HiddenResume()` until the hidden pause count is
    /// 0, and `Restart()` of the three timers. Starts driving: one step per frame.
    pub fn e2e_takeover(&self) {
        let ms2cyc = framework::clock::ms_to_mach(1).to_f32_lossy();
        set_limit_timer_coeffs(1.0f32 / ms2cyc, ms2cyc);
        SimulatorInterface::set_sim_speed(self, e2e::SIM_SPEED);
        // Bounded because Resume() does nothing while pauses are not allowed, which would otherwise spin forever.
        for _ in 0..1024 {
            if self.pause_count() <= 0 {
                break;
            }
            SimulatorInterface::resume(self);
        }
        for _ in 0..1024 {
            if self.hidden_pause_count() <= 0 {
                break;
            }
            SimulatorInterface::hidden_resume(self);
        }
        self.day_timer.restart();
        self.frame_timer.restart();
        self.tick_timer.restart();
        e2e::DRIVING.with(|d| d.set(true));
        e2e::CITY_STEPS.with(|c| c.set(0));
    }

    /// One pass of the tick body. Sets `max_ms_per_tick` to 15 (`kMaxMsPerTick`). When initialized and not already in a tick, it marks the tick as in progress, restarts, runs time passage and agents unless paused, and runs idle-time simulation unless hidden-paused.
    /// Every clock read advances the fake clock by kReadNs, and after the pass the clock advances by kStepMs. The calibrator and the wall-clock loop are left out.
    pub fn e2e_step(&self) {
        // av_e2e.c 1017: sbSimSpeedPaused held at 1 before every step (0 with `e2e::set_automata_running`).
        e2e::hold_automata();
        e2e::before_step();
        // Diagnostics: SC4TEST_TRACE_STEP=N logs the call site of every clock read of step N
        // (av_e2e.c SC4E2E_TRACE_STEP).
        let trace = std::env::var("SC4TEST_TRACE_STEP").ok().and_then(|v| v.parse::<u64>().ok()) == Some(e2e::steps());
        framework::clock::set_trace_read_sites(trace);
        {
            let _step = framework::clock::begin_step();
            self.put_max_ms_per_tick(e2e::MAX_MS_PER_TICK);
            if self.initialized() && self.in_tick() == 0 {
                self.put_in_tick(1);
                self.tick_timer.restart();
                if self.hidden_pause_count() <= 0 {
                    if self.pause_count() <= 0 {
                        self.simulate_time_passage();
                        self.simulate_agents();
                        av_mods::site::tick(|| self.mod_tick(), self.max_ms_per_tick().to_f32_lossy()); // mod hook: Hook::Tick (no mod: not called)
                    }
                    if self.hidden_pause_count() <= 0 {
                        self.simulate_idle_time();
                    }
                }
                self.put_in_tick(0);
            }
        }
        framework::clock::set_trace_read_sites(false);
        e2e::STEPS.with(|c| c.set(c.get() + 1));
        e2e::CITY_STEPS.with(|c| c.set(c.get() + 1));
        framework::clock::advance_ms(framework::clock::STEP_MS);
    }

    /// The pause counters (`pause_count` and `hidden_pause_count`), for the driver's "paused"
    /// warning (av_e2e.c 1009).
    pub fn pause_counts(&self) -> (i32, i32) {
        (self.pause_count(), self.hidden_pause_count())
    }

    /// Publishes the calibrator value as `sCyclesToMillisecsCoeff`, and its reciprocal as `sMillisecsToCyclesCoeff`.
    fn publish_limit_timer_coeffs(&self) {
        let v = self.calibrator().estimate;
        set_limit_timer_coeffs(v, 1.0f32 / v);
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    pub fn read_simulator_tunable_values(&self) -> bool {
        *self.speed_thresholds.borrow_mut() = [5000, 1000, 100];
        self.put_speed_threshold_extra(100);
        // Unlike the original game, this tests whether the resource manager is present; if it is
        // not, the function
        // returns false (a failed GetResource).
        if ctx().try_rm().is_none() {
            return false;
        }
        let key = av_iface::PersistResourceKey {
            type_id: TUNABLES_KEY.0,
            group_id: TUNABLES_KEY.1,
            instance_id: TUNABLES_KEY.2,
        };
        // Get the resource as an `ISCResExemplar`.
        let Some(ex) = av_iface::sl::get_resource::<dyn av_iface::ResExemplarInterface>(&key) else { return false };
        // Converting to the property holder (`as_isc_property_holder`): the original does not test
        // for null.
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test)");
        // Gets the speed thresholds property (`get_property`) and its value (`get_property_value`),
        // reads it as a uint32 reference (`ref_uint32`) and, with a count of 3, reads the three
        // thresholds.
        if let Some(p) = h.get_property(PROP_SPEED_THRESHOLDS) {
            let v = p.get_property_value();
            let src = v.uint32_values();
            if src.len() == 3 && v.get_count() == 3 {
                let mut th = self.speed_thresholds.borrow_mut();
                for (i, t) in th.iter_mut().enumerate() {
                    *t = src[i];
                }
            }
        }
        // The five floats written directly into the vector's buffer (the original does not change the size).
        {
            let mut d = self.dilation.borrow_mut();
            d[0] = 0.0;
            d[1] = 1.0;
            d[2] = 1.5;
            d[3] = 2.0;
            d[4] = 1.0;
        }
        // Returns the result of reading the property as a float array.
        ::av_lib::property::PropertyHelp::get_property_value_float32_array(
            &*h,
            PROP_TIME_DILATION,
            &mut self.dilation.borrow_mut(),
        )
    }

    pub fn post_message_server_message(&self, msg_type: u32, d1: u32, d2: u32, d3: u32) {
        let msg = StandardMessage::new();
        msg.set_type(msg_type);
        msg.set_data(1, u64::from(d1));
        msg.set_data(2, u64::from(d2));
        msg.set_data(3, u64::from(d3));
        let msg: MessageRef = msg;
        let ms2 = self.ms2.borrow().clone().expect("cSC4Simulator +0x120 (spMS2)");
        ms2.message_post(&msg, false);
    }

    pub fn do_set_sim_speed(&self, speed: i32) {
        if (speed.cast_unsigned()) <= 2 {
            self.put_target_frame_rate(FRAME_RATE_BY_SPEED[speed.wrap::<usize>()]);
            self.put_sim_speed(speed);
            self.put_day_threshold(self.speed_thresholds.borrow()[speed.wrap::<usize>()]);
            self.day_timer.restart();
            self.post_message_server_message(MSG_SIM_SPEED, self.sim_speed().cast_unsigned(), 0, 0);
        }
    }

    pub fn simulate_time_passage(&self) {
        *self.interval_flag.borrow_mut() = [0; 11];
        let size = |i: usize| self.agents.borrow()[i].len();
        if size(1) != 0 || size(0) != 0 {
            return;
        }
        let elapsed = self.day_timer.get_elapsed_time();
        let thr = self.day_threshold();
        let at_end: [bool; 11] = {
            let it = self.iters.borrow();
            std::array::from_fn(|i| it[i].is_none())
        };
        let next = JulianDate::from_jday(self.date.day_number().wrapping_add(1));
        let wd1 = week_day(next.jday()) == 1;
        let dom1 = next.day_of_month() == 1;
        let doy1 = next.day_of_year() == 1;
        let ge = elapsed >= thr;
        let mut data = *self.interval_data.borrow();
        let mut flags = [0u8; 11];
        let mode = self.mode();
        let do_b;
        if at_end[2] && (ge || mode != 2) {
            if mode == 2 {
                self.day_timer.restart();
            }
            if size(2) != 0 {
                flags[2] = 1;
                data[2] = data[2].wrapping_add(1);
                do_b = data[2] >= 60;
            } else {
                data[2] = 60;
                do_b = true;
            }
        } else {
            do_b = data[2] >= 60;
        }
        if do_b && at_end[3] {
            let mode = self.mode();
            if ge || mode != 3 {
                data[2] = 0;
                if mode == 3 {
                    self.day_timer.restart();
                }
                if size(3) != 0 {
                    flags[3] = 1;
                    data[3] = data[3].wrapping_add(1);
                } else {
                    data[3] = 24;
                }
            }
        }
        let finish = |data: [u32; 11], flags: [u8; 11]| {
            *self.interval_data.borrow_mut() = data;
            *self.interval_flag.borrow_mut() = flags;
        };
        let mode = self.mode();
        if data[3] < 24 || (!ge && mode == 4) || !at_end[4] {
            return finish(data, flags);
        }
        for (flag, e) in [(wd1, at_end[5]), (dom1, at_end[6]), (doy1, at_end[7])] {
            if flag && !e {
                return finish(data, flags);
            }
        }
        data[3] = 0;
        if mode == 4 {
            self.day_timer.restart();
        }
        flags[4] = 1;
        // Advances the current day number by one day, wrapping on overflow.
        self.date.set_4(self.date.day_number().wrapping_add(1));
        let d = JulianDate::from_jday(self.date.day_number());
        data[4] = d.day_of_year();
        let dn = d.jday();
        finish(data, flags);
        self.post_message_server_message(MSG_INTERVAL_BASE + 4, dn, 0, data[4]);
        if week_day(dn) == 1 {
            let w = d.day_of_year().wrapping_sub(1) / 7 + 1;
            self.interval_flag.borrow_mut()[5] = 1;
            self.interval_data.borrow_mut()[5] = w;
            self.post_message_server_message(MSG_INTERVAL_BASE + 5, dn, 0, w);
        }
        if d.day_of_month() == 1 {
            let m = d.month();
            self.interval_flag.borrow_mut()[6] = 1;
            self.interval_data.borrow_mut()[6] = m;
            self.post_message_server_message(MSG_INTERVAL_BASE + 6, dn, 0, m);
            av_mods::site::month(|| avenue_mod_api::MonthEvent {
                date: avenue_mod_api::Date {
                    day_number: dn,
                    day: d.day_of_month().trunc::<u8>(),
                    month: m.trunc::<u8>(),
                    year: d.year(),
                },
            }); // mod hook: Hook::Month (no mod: not called)
        }
        if d.day_of_year() == 1 {
            let y = d.year();
            self.interval_flag.borrow_mut()[7] = 1;
            self.interval_data.borrow_mut()[7] = y;
            self.post_message_server_message(MSG_INTERVAL_BASE + 7, dn, 0, y);
        }
        if av_mods::site::active() {
            mod_day_ready(&d);
        }
    }

    /// Handles the typed-date cheat. Setting the typed date and then running the time-passage step would land the cheat one day late, because that step advances a day.
    /// The date is set and then the day step runs, so the cheat lands one day after the typed date, as in the original.
    /// A `SimDate` line a mod registered the code for is the mod's (`CheatCode`), and the game leaves its date as it is.
    pub fn do_cheat_code(&self, id: u32, text: &str) -> bool {
        self.do_cheat_code_with(id, text, crate::win_cheat_code_entry::mod_cheat)
    }

    /// [`Self::do_cheat_code`] with the offer of a `SimDate` line to the mods given: `mod_cheat` answers whether a mod
    /// took the line.
    fn do_cheat_code_with(&self, id: u32, text: &str, mod_cheat: impl FnOnce(&str) -> bool) -> bool {
        let argv: Vec<&str> = text.split_whitespace().collect();
        if id == CHEAT_SIMULATOR_DATE {
            if mod_cheat(text) {
                return true;
            }
            if argv.len() >= 3 {
                let m = atoi(argv[1]).cast_unsigned();
                let dd = atoi(argv[2]).cast_unsigned();
                let y = if argv.len() >= 4 {
                    atoi(argv[3]).cast_unsigned()
                } else {
                    JulianDate::from_jday(self.date.day_number()).year()
                };
                let typed = JulianDate::to_jday(m, dd, y);
                self.date.set_4(typed);
                self.simulate_time_passage();
            }
        } else if id == CHEAT_SET_TARGET_FRAME_RATE && argv.len() >= 2 {
            self.put_target_frame_rate(atoi(argv[1]));
        }
        true
    }

    pub fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::CityPostInit(_) => {
                let ms2 = self.ms2.borrow().clone().expect("+0x120");
                if let Some(t) = self.target() {
                    POST_INIT.remove(&*ms2, &t);
                }
                SimulatorInterface::hidden_resume(self);
                true
            }
            msg::GetSimDate(_) => {
                // Gets the input and output parameter sets through the command face of the message
                // (a command dispatcher message). Data 1/2 store only the object's address (gz_command.rs), not
                // a `*const Rc<dyn ..>`.
                let face = av_iface::sl::command_message_face(msg)
                    .expect("GetSimulationDate without cGZMessage2CommandDispatcherMessage: the original reads null");
                let (pi, po) = (face.command_parameters(), face.command_output());
                let date: &dyn DateInterface = &*self.date;
                for i in 0..6u32 {
                    // Compares the parameter string with no case (`compare_parameter_string`); the first
                    // one that matches nothing ends it.
                    let cmp = |s: &std::ffi::CStr| pi.compare_parameter_string(i, s.as_ptr(), false).trunc::<u8>() != 0;
                    let v = if cmp(c"year") {
                        date.year()
                    } else if cmp(c"month") {
                        date.month()
                    } else if cmp(c"day of month") {
                        date.day_of_month()
                    } else if cmp(c"day of week") {
                        date.week_day()
                    } else if cmp(c"day of year") {
                        date.day_of_year()
                    } else if cmp(c"number") {
                        date.day_number()
                    } else {
                        return true;
                    };
                    // Creates an variant holding an unsigned int, with its parameter set.
                    let var = ::av_lib::property::VariantCom::new();
                    var.set_val_uint32(v);
                    po.set_parameter(i, &var);
                }
                true
            }
            msg::Cheat(m) => {
                let text = msg.get_string().unwrap_or_default();
                self.do_cheat_code(m.cheat_id, &text);
                true
            }
            _ => true,
        })
    }

    pub fn send_agent_message(info: &AgentInfo, msg_type: u32, d1: u32, d2: u32, d3: u32) -> bool {
        let msg = StandardMessage::new();
        msg.set_type(msg_type);
        msg.set_data(1, u64::from(d1));
        msg.set_data(2, u64::from(d2));
        msg.set_data(3, u64::from(d3));
        let msg: MessageRef = msg;
        info.target.as_ref().expect("AgentInfo +0x20 null").do_message(&msg)
    }

    /// The set key of a target the simulator has seen (0 for null), None for one it has not.
    fn agent_key(&self, t: Option<&TargetRef>) -> Option<u64> {
        match t {
            None => Some(0),
            Some(_) => self.serials.borrow().get(&target_address(t)).map(|(_, serial)| *serial),
        }
    }

    /// The set key of a target: the creation serial its object was stamped with when it was built
    /// ([`framework::libcxx::creation_serial_of`]), so every set walks its agents in the order the
    /// objects were created, whatever order they registered in. A target built without a stamp (a
    /// test double, an object made outside the class factories) takes the next creation serial the
    /// first time it registers, which places it after every object created before that moment.
    fn assign_agent_key(&self, t: Option<&TargetRef>) -> u64 {
        let Some(r) = t else { return 0 };
        let address = target_address(t);
        self.serials
            .borrow_mut()
            .entry(address)
            .or_insert_with(|| {
                let serial = framework::libcxx::creation_serial_of(address as *const ())
                    .unwrap_or_else(framework::libcxx::next_creation_serial);
                (Rc::downgrade(r), serial)
            })
            .1
    }

    fn succ(&self, i: usize, key: u64) -> Option<u64> {
        self.agents.borrow()[i].range((Excluded(key), Unbounded)).next().map(|(k, _)| *k)
    }

    fn begin(&self, i: usize) -> Option<u64> {
        self.agents.borrow()[i].keys().next().copied()
    }

    fn node(&self, i: usize, key: u64) -> Option<AgentInfo> {
        self.agents.borrow()[i].get(&key).cloned()
    }

    /// The agents of set `set` in the order the simulation visits them, as (target address, name,
    /// flags, enabled); empty for a set index out of range. The test kernel compares the members
    /// with the original's and the order between runs.
    pub fn agent_list(&self, set: usize) -> Vec<(usize, Rc<str>, u32, bool)> {
        self.agents
            .borrow()
            .get(set)
            .map(|s| {
                s.values().map(|a| (target_address(a.target.as_ref()), a.name.clone(), a.flags, a.enabled)).collect()
            })
            .unwrap_or_default()
    }

    /// Repeats the send until the agent accepts the message.
    pub fn begin_new_interval(&self, i: usize) {
        if self.agents.borrow()[i].is_empty() {
            return;
        }
        let dn = self.date.day_number();
        loop {
            let cur = self.iters.borrow()[i];
            let Some(k) = cur else { break };
            let nx = self.succ(i, k);
            self.iters.borrow_mut()[i] = nx;
            if let Some(info) = self.node(i, k)
                && info.enabled
            {
                let d3 = self.interval_data.borrow()[i];
                while {
                    self.put_agent_sends(self.agent_sends().wrapping_add(1)); // port-only (B0417)
                    !Self::send_agent_message(&info, MSG_INTERVAL_BASE + i.trunc::<u32>(), dn, 0, d3)
                } {}
            }
        }
        if !self.agents.borrow()[i].is_empty() {
            let b = self.begin(i);
            self.iters.borrow_mut()[i] = b;
        }
    }

    /// Walks the agent sets in order, sending each agent its message. Set 10 is excluded: the walk stops when it reaches it.
    /// If set 1 is not empty, it begins a new interval at 0 and returns to 0.
    /// In set 0 the node is erased even if the agent returned false. The walk then moves to the key's successor, since the freed node can no longer be used.
    pub fn simulate_agents(&self) {
        for i in 2..8 {
            if self.interval_flag.borrow()[i] != 0 {
                self.begin_new_interval(i);
            }
        }
        let dn = self.date.day_number();
        let mut set_idx: usize = 0;
        // This exists only in Avenue (B0281, decoupled path only): whether this call sent a message
        // yet.
        let mut sent = false;
        loop {
            let ready =
                |set_idx: usize| !self.agents.borrow()[set_idx].is_empty() && self.iters.borrow()[set_idx].is_some();
            let mut process = self.iters.borrow()[set_idx].is_some();
            if !process {
                if set_idx <= 1 {
                    if self.agents.borrow()[set_idx].is_empty() {
                        set_idx += 1;
                        process = ready(set_idx);
                    } else {
                        self.begin_new_interval(0);
                        set_idx = 0;
                        process = true;
                    }
                } else {
                    set_idx += 1;
                    if set_idx == 10 {
                        return;
                    }
                    process = ready(set_idx);
                }
            }
            let cur = if process { self.iters.borrow()[set_idx] } else { None };
            if let Some(k) = cur {
                match self.node(set_idx, k) {
                    Some(info) if info.enabled => {
                        let d3 = self.interval_data.borrow()[set_idx];
                        self.put_agent_sends(self.agent_sends().wrapping_add(1)); // port-only (B0417)
                        sent = true;
                        if Self::send_agent_message(&info, MSG_INTERVAL_BASE + set_idx.trunc::<u32>(), dn, 0, d3) {
                            let c = self.iters.borrow()[set_idx];
                            let nx = c.and_then(|c| self.succ(set_idx, c));
                            self.iters.borrow_mut()[set_idx] = nx;
                        }
                    }
                    _ => {
                        let nx = self.succ(set_idx, k);
                        self.iters.borrow_mut()[set_idx] = nx;
                    }
                }
                if set_idx == 0 {
                    let removed = self.agents.borrow_mut()[0].remove(&k);
                    drop(removed);
                    let at = self.iters.borrow()[0] == Some(k);
                    if at {
                        let nx = self.succ(0, k);
                        self.iters.borrow_mut()[0] = nx;
                    }
                }
            }
            // On the decoupled path, a [`frame_decoupling`] slice can be used up before the walk starts (1 ms floor). Returning after the first step would leave sets 2-9 unvisited, so no agent hears the day and the day is never ended.
            // So on a slice the walk keeps the full per-tick budget (`max_ms_per_tick`) until its first send. This guarantees at least one agent per pass while staying bounded if a non-empty set 1 sends nothing. Without a slice the normal check applies.
            let budget = if sent { self.loop_budget() } else { self.max_ms_per_tick() };
            if self.tick_timer.get_elapsed_time() >= budget {
                return;
            }
        }
    }

    pub fn simulate_idle_time(&self) -> u32 {
        if self.hidden_pause_count() > 0 || self.agents.borrow()[10].is_empty() {
            return 0;
        }
        if self.iters.borrow()[10].is_none() {
            let b = self.begin(10);
            self.iters.borrow_mut()[10] = b;
        }
        let dn = self.date.day_number();
        let budget_total = self.loop_budget();
        let mut elapsed = self.tick_timer.get_elapsed_time();
        while self.loop_budget() > elapsed {
            let slice_cap = budget_total / 3;
            let budget_now = self.loop_budget();
            let cur = self.iters.borrow()[10];
            let Some(k) = cur else { return elapsed };
            let mut nx = self.succ(10, k);
            self.iters.borrow_mut()[10] = nx;
            if let Some(info) = self.node(10, k) {
                if framework::clock::trace_read_sites() {
                    framework::clock::diag_log(&format!("A {} enabled={}", info.name, info.enabled));
                }
                if info.enabled {
                    let budget = budget_now.wrapping_sub(elapsed).min(slice_cap);
                    let paused = u32::from(self.pause_count() > 0);
                    elapsed = u32::from(Self::send_agent_message(&info, MSG_IDLE, dn, paused, budget));
                    nx = self.iters.borrow()[10];
                }
            }
            if nx.is_none() {
                return elapsed;
            }
            elapsed = self.tick_timer.get_elapsed_time();
        }
        elapsed
    }

    /// The sim loop's budget in ms: `max_ms_per_tick`, as the original reads it in
    /// `OnTick`, `SimulateAgents` and `SimulateIdleTime`, unless this `OnTick` runs a shorter
    /// [`frame_decoupling`] slice (port-only, B0417).
    fn loop_budget(&self) -> u32 {
        self.loop_slice().unwrap_or_else(|| self.max_ms_per_tick())
    }

    /// This exists only in Avenue: the value `Hook::Tick` gets (docs/ARCHITECTURE.md, "Mods");
    /// plain reads, built only when a mod is loaded.
    fn mod_tick(&self) -> avenue_mod_api::TickEvent {
        avenue_mod_api::TickEvent { date: self.mod_date(), speed: self.sim_speed().trunc::<u8>() }
    }

    /// This exists only in Avenue: `avenue_mod_api::Date` of the simulator's date (day number, day of
    /// month, month, year).
    fn mod_date(&self) -> avenue_mod_api::Date {
        avenue_mod_api::Date {
            day_number: self.date.day_number(),
            day: self.date.day_of_month().trunc::<u8>(),
            month: self.date.month().trunc::<u8>(),
            year: self.date.year(),
        }
    }

    pub fn on_tick(&self, _n: u32) -> bool {
        // Deterministic mode (test kernel): the dylib's my_service_ontick (av_e2e.c 1000) while a
        // taken-over city is open: one step instead of the calibrated wall-clock loop.
        if e2e::driving() {
            if ctx().try_city().is_none() {
                e2e::city_closed();
            } else {
                self.e2e_step();
                return true;
            }
        }
        // Reads the timer cycle counter before the system clock.
        let cycle = timer_get_timer_cycle();
        let mach = mach_absolute_time();
        let mut cal = self.calibrator();
        cal.tick(cycle, mach);
        self.put_calibrator(cal);
        self.publish_limit_timer_coeffs();
        let frame_ms = self.frame_timer.get_elapsed_time().cast_signed();
        self.frame_timer.restart();
        let fps = if self.pause_count() <= 0 && self.hidden_pause_count() <= 0 { self.target_frame_rate() } else { 30 };
        let tick_ms = 1000 / fps - frame_ms;
        self.put_max_ms_per_tick(if tick_ms > 14 { tick_ms.cast_unsigned() } else { 15 });
        // This exists only in Avenue (B0417, [`frame_decoupling`]): a shorter slice so the frame
        // ends at the display's period; unset, the loop uses max_ms_per_tick as the original does.
        let slice = frame_decoupling::display_period_ms().map(|period| {
            let drawn = frame_ms.max(0).cast_unsigned();
            if let Some(wait) = frame_decoupling::pacing_wait_ms() {
                // The front end reports the pacing wait: size the slice to the frame deadline from the real draw cost.
                let sample = drawn.saturating_sub(self.last_slice_spent_ms()).saturating_sub(wait).to_f32_lossy();
                let avg = frame_decoupling::smooth_draw_ms(self.draw_avg_ms(), sample);
                self.put_draw_avg_ms(avg);
                return frame_decoupling::deadline_slice(period, avg, self.max_ms_per_tick());
            }
            // Budget ledger: when earlier frames this wall second were cut short at their slice with work still due, that time is owed back to the simulation.
            // It is repaid now, never above `max_ms_per_tick`, so wall time per game day does not fall below what the full per-tick cap would give, even on a large city where the frame slice is only 1 ms.
            // The repayment is spread over frames (`ledger_slice`: at most half a period each) rather than taken in one long frame.
            let now = std::time::Instant::now();
            if self.sim_owed_since().is_none_or(|t| now.duration_since(t).as_millis() >= 1000) {
                self.put_sim_owed_since(Some(now));
                self.put_sim_owed_ms(0);
            }
            let max = self.max_ms_per_tick();
            let owed = self.sim_owed_ms();
            let slice = frame_decoupling::ledger_slice(period, drawn, max, owed);
            let base = frame_decoupling::ledger_slice(period, drawn, max, 0);
            // What this frame repays leaves the ledger; the rest waits for the next frames.
            self.put_sim_owed_ms(owed - (slice - base).min(owed));
            slice
        });
        self.put_loop_slice(slice);
        if self.initialized() && self.in_tick() == 0 {
            self.put_in_tick(1);
            self.tick_timer.restart();
            let live_decoupled = !framework::clock::deterministic() && self.loop_slice().is_some();
            let slice_start = live_decoupled.then(std::time::Instant::now);
            while self.hidden_pause_count() <= 0 {
                let _perf = framework::perf::span(framework::perf::Phase::SimSlice); // port-only frame-log phase, one pass
                // This exists only in Avenue (B0417, decoupled path only): what a pass changed, to
                // end the loop when nothing was due. The passes themselves are untouched.
                let decoupled = self.loop_slice().is_some();
                let before =
                    decoupled.then(|| (self.date.day_number(), *self.interval_data.borrow(), self.agent_sends()));
                let mut worked = false;
                if self.pause_count() <= 0 {
                    self.simulate_time_passage();
                    self.simulate_agents();
                    av_mods::site::tick(|| self.mod_tick(), self.max_ms_per_tick().to_f32_lossy()); // mod hook: Hook::Tick (no mod: not called)
                    if let Some((day, data, sends)) = before {
                        // A pass counts as having worked when the date or interval counters moved or an interval flag was raised (time passage), or when a message was sent (agents and new intervals).
                        worked = day != self.date.day_number()
                            || data != *self.interval_data.borrow()
                            || self.interval_flag.borrow().iter().any(|&f| f != 0)
                            || sends != self.agent_sends();
                    }
                }
                if self.hidden_pause_count() <= 0 {
                    let count_idle_work = decoupled && !(live_decoupled && self.pause_count() > 0);
                    let t0 = count_idle_work.then(std::time::Instant::now);
                    self.simulate_idle_time();
                    if let Some(t0) = t0 {
                        worked |= t0.elapsed().as_micros() >= frame_decoupling::IDLE_WORK_US;
                    }
                }
                sim_log::pass();
                // On the live decoupled path while paused, run at most one idle pass per frame and
                // yield immediately instead of spinning until the slice timer expires.
                if live_decoupled && self.pause_count() > 0 {
                    self.put_sim_owed_ms(0);
                    break;
                }
                let budget_reached = if let Some(start) = slice_start {
                    start.elapsed().as_micros() >= u128::from(self.loop_budget()) * 1000
                        || self.tick_timer.get_elapsed_time() >= self.loop_budget()
                } else {
                    self.tick_timer.get_elapsed_time() >= self.loop_budget()
                };
                if budget_reached {
                    // Port (speed, B0417 ledger): cut at the slice with due work left; the
                    // original would have kept going up to max_ms_per_tick.
                    if decoupled && worked {
                        let spent = self.tick_timer.get_elapsed_time();
                        let short = self.max_ms_per_tick().saturating_sub(spent);
                        self.put_sim_owed_ms(short.min(self.max_ms_per_tick()));
                    }
                    break;
                }
                // When nothing was due in a pass, yield to the frame instead of spinning until the budget runs out.
                if decoupled && !worked {
                    self.put_sim_owed_ms(0); // caught up: nothing is owed
                    break;
                }
            }
            self.put_last_slice_spent_ms(self.tick_timer.get_elapsed_time());
            self.put_in_tick(0);
            sim_log::frame(self.date.day_number(), self.loop_slice());
        }
        self.put_loop_slice(None);
        // The original reads the time from the frame timer and discards it before the final
        // restart.
        let _ = self.frame_timer.get_elapsed_time();
        self.frame_timer.restart();
        true
    }

    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        s.set_uint8(self.in_tick());
        s.set_uint8(self.city_established());
        s.set_sint32(self.pause_count());
        s.set_sint32(self.sim_speed());
        s.set_sint32(self.sim_time());
        s.set_uint32(self.max_ms_per_tick());
        for i in 0..11 {
            s.set_uint32(self.interval_data.borrow()[i]);
            // Writes the flag as a single byte.
            s.set_uint8(self.interval_flag.borrow()[i]);
        }
        // Writes the date as a 32-bit day number.
        s.set_uint32(self.date.day_number());
        !s.get_error()
    }

    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver > 4 {
            return false;
        }
        let (mut b, mut v, mut u) = (0u8, 0i32, 0u32);
        s.get_uint8(&mut b);
        self.put_in_tick(b);
        s.get_uint8(&mut b);
        self.put_city_established(b);
        s.get_sint32(&mut v);
        self.put_pause_count(v);
        s.get_sint32(&mut v);
        self.put_sim_speed(v);
        s.get_sint32(&mut v);
        self.put_sim_time(v);
        s.get_uint32(&mut u);
        self.put_max_ms_per_tick(u);
        for i in 0..11 {
            s.get_uint32(&mut u);
            self.interval_data.borrow_mut()[i] = u;
            // Reads a flag from a single byte.
            s.get_uint8(&mut b);
            self.interval_flag.borrow_mut()[i] = u8::from(b != 0);
        }
        if ver <= 3 {
            // Reads a timer value through a temporary timer that is discarded afterwards. It is reset, its units and elapsed time are set, then it is started (which reads the clock once) or stopped.
            // Reading therefore advances the deterministic test clock.
            let t = Timer::new(4);
            t.reset();
            let mut q = 0u64;
            s.get_uint8(&mut b);
            t.set_units(u32::from(b));
            s.get_uint64(&mut q);
            t.set_elapsed_time(q);
            s.get_uint8(&mut b);
            if b != 0 {
                t.start();
            } else {
                t.stop();
            }
        }
        // Reads a date from a 32-bit day number.
        s.get_uint32(&mut u);
        self.date.set_4(u);
        !s.get_error()
    }

    pub fn get_sim_start_date_static(d: &dyn DateInterface) {
        d.set_2(1, 1, 2000);
    }

    /// For avenue and tests: the message server that Init takes from `SL::spMS2`.
    pub fn set_message_server(&self, ms2: Option<Rc<dyn MessageServer2Interface>>) {
        *self.ms2.borrow_mut() = ms2;
    }

    /// For tests: the interval data, the interval flags and the date.
    pub fn interval_state(&self) -> ([u32; 11], [u8; 11], u32) {
        (*self.interval_data.borrow(), *self.interval_flag.borrow(), self.date.day_number())
    }

    pub fn set_mode(&self, mode: i32, threshold: u32, jday: u32) {
        self.put_mode(mode);
        self.put_day_threshold(threshold);
        self.date.set_4(jday);
    }
}

/// `SL::spCommandServer` as CommandServerInterface.
fn sl_command_server() -> Option<Rc<dyn ::av_lib::command_support::CommandServerReg>> {
    ctx().try_command_server()
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Test-only face: the class itself, keyed by its class id, for the deterministic driver's [`Simulator::current`].
/// The regular interface query does not answer it.
impl framework::object::InterfaceId for Simulator {
    const IID: u32 = CLSID_SIMULATOR;
}
framework::role_slot!(Simulator);

impl Object for Simulator {
    // Interfaces this class exposes through query. Reference counting uses the default unknown behaviour: the last release frees the object with no other side effect.
    framework::interfaces! { Simulator {
        dyn SimulatorInterface,
        struct Simulator,
        dyn av_iface::Serializable,
        id <dyn framework::system_service::SystemServiceInterface as framework::object::InterfaceId>::IID => |o| Rc::clone(o) as framework::DynObj,
        dyn Object,
    } }
}

/// Serialization interface, used to save and load the simulator's state.
impl av_iface::Serializable for Simulator {
    fn write(&self, stream: &dyn OStream) -> bool {
        Simulator::write(self, stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        Simulator::read(self, stream)
    }
    framework::gzclsid! {
        /// Returns the class id for the simulator: `CLSID_SC4_SIMULATOR`.
        return CLSID_SIMULATOR
    }
}

/// The system service interface, as the framework calls it.
impl Service for Simulator {
    /// Returns this service's ID.
    fn service_id(&self) -> u32 {
        self.st.borrow().service_id
    }
    /// Sets this service's ID.
    fn set_service_id(&self, id: u32) {
        self.put_service_id(id);
    }
    /// Returns this service's priority.
    fn service_priority(&self) -> i32 {
        self.service_priority
    }
    /// Returns the tick priority, which is always 0.
    fn service_tick_priority(&self) -> i32 {
        0
    }
    /// Returns whether the service is running.
    fn is_service_running(&self) -> bool {
        self.service_running()
    }
    /// Sets whether the service is running.
    fn set_service_running(&self, running: bool) {
        self.put_service_running(running);
    }
    /// Forwards to the simulator's init logic.
    fn init(&self) -> bool {
        SimulatorInterface::init(self)
    }
    /// Forwards to the simulator's shutdown logic.
    fn shutdown(&self) -> bool {
        SimulatorInterface::shutdown(self)
    }
    /// Forwards a tick of `n` to the simulator's tick handler.
    fn on_tick(&self, n: u32) -> bool {
        Simulator::on_tick(self, n)
    }
    /// Idle handler: always returns true and ignores `n`.
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

impl framework::message2::MessageTarget2Interface for Simulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        Simulator::do_message(self, msg)
    }
}

/// `DayReady` for the day that just passed, with its day, week, month and year messages posted. The event is built
/// only when a mod listens.
fn mod_day_ready(d: &JulianDate) {
    av_mods::site::with_session(|mods, world, out| {
        if mods.wants(avenue_mod_api::Hook::DayReady) {
            let date = avenue_mod_api::Date {
                day_number: d.jday(),
                day: d.day_of_month().trunc::<u8>(),
                month: d.month().trunc::<u8>(),
                year: d.year(),
            };
            mods.day_ready(world, &mut avenue_mod_api::DayEvent { date }, out);
        }
    });
}

/// Whether a mod silences the sound. The sound manager does not know what a sound is played for, so an id listed in
/// any scope is silent everywhere.
fn mod_silences(sound: u32) -> bool {
    use avenue_mod_api::SoundScope::{Demolition, Everywhere, NetworkConstruction, Zoning};
    av_mods::site::active()
        && av_mods::site::with_mods(|mods| {
            [Everywhere, NetworkConstruction, Demolition, Zoning]
                .into_iter()
                .any(|scope| mods.is_sound_suppressed(sound, scope))
        }) == Some(true)
}

impl SimulatorInterface for Simulator {
    /// Initialises the simulator.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        // This exists only in Avenue: mods may silence sounds of the city.
        ::av_audio::audio_sound_manager::set_sound_filter(Some(mod_silences));
        self.put_hidden_pause_count(1);
        self.read_simulator_tunable_values();
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = self.target() {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
        }
        if let Some(cs) = sl_command_server() {
            // Registers the GetSimulationDate command.
            cs.register_command(MSG_GET_SIM_DATE, "GetSimulationDate", None);
        }
        // The 11 iterators = end().
        *self.iters.borrow_mut() = [None; 11];
        if self.sim_speed() == 3 {
            SimulatorInterface::set_sim_speed(self, 0);
        } else {
            self.do_set_sim_speed(self.sim_speed());
        }
        // Starts the day timer by recording the current SDL tick count, leaving the accumulated time untouched.
        self.day_timer.start();
        self.frame_timer.start();
        // Registers the simulator as a framework system service and adds it to the framework's tick list, so `on_tick` runs every frame. Skipped when no framework is present (unit tests build a simulator without one).
        // Registering through the context lets the framework's service lookup find this simulator, so pausing it via that lookup hidden-pauses it.
        // The city-close path pauses it this way so a late hidden-resume from the model background loader cannot reach a null message target.
        // Shutdown removes it from that lookup (`link_framework`).
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            let svc: ServiceRef = me.clone();
            av_iface::services::ctx().add_system_service(&fw, svc.clone(), me as Rc<dyn Object>);
            fw.add_to_tick(svc);
        }
        let Some(ccm) = ctx().try_ccm() else { return true };
        let me = self.target().expect("this+0x38 (cIGZMessageTarget2)");
        // Registers the cheat code (`register_cheat_code`) and adds the notification (`add_notification2`)
        // for `CHEAT_STRING_SET_TARGET_FRAME_RATE`.
        ccm.register_cheat_code(CHEAT_SET_TARGET_FRAME_RATE, CHEAT_STRING_SET_TARGET_FRAME_RATE);
        ccm.add_notification2(&me, CHEAT_SET_TARGET_FRAME_RATE);
        // Checks whether debug functionality is enabled (`get_debug_functionality_enabled`); the
        // original does not test the app object.
        let app = ctx().sc4();
        if !app.get_debug_functionality_enabled() {
            return true;
        }
        ccm.register_cheat_code(CHEAT_SIMULATOR_DATE, CHEAT_STRING_SIMULATOR_DATE);
        ccm.add_notification2(&me, CHEAT_SIMULATOR_DATE);
        true
    }

    /// Shuts down the simulator.
    /// This also ends the test driver's drive of the city ([`e2e::city_closed`]): the city that
    /// owns this simulator is closing. The framework ticks a copy of its tick list, so a simulator
    /// shut down by an earlier service in a frame (a script's `QuitCity`) is still ticked once in
    /// that frame. The closed city also stays in the city slot, so `on_tick` cannot tell from the
    /// slot that the city is gone, and it would make one more driven step.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        e2e::city_closed();
        self.put_initialized(false);
        if let Some(ccm) = ctx().try_ccm() {
            let me = self.target().expect("this+0x38 (cIGZMessageTarget2)");
            // Removes the notification (`remove_notification2`) and unregisters the cheat code
            // (`unregister_cheat_code`), one code at a time.
            ccm.remove_notification2(&me, CHEAT_SET_TARGET_FRAME_RATE);
            ccm.unregister_cheat_code(CHEAT_SET_TARGET_FRAME_RATE);
            ccm.remove_notification2(&me, CHEAT_SIMULATOR_DATE);
            ccm.unregister_cheat_code(CHEAT_SIMULATOR_DATE);
        }
        self.date.set_4(JulianDate::new(1, 1, 2000).jday());
        self.put_sim_speed(3);
        SimulatorInterface::remove_all_agents(self);
        let ms2 = self.ms2.borrow_mut().take();
        if let (Some(ms2), Some(t)) = (ms2, self.target()) {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        if let Some(cs) = sl_command_server() {
            // Unregisters the command.
            cs.unregister_command(MSG_GET_SIM_DATE);
        }
        // Removes the simulator from the framework's tick list and service registry when a framework is present. The base service shutdown just returns true.
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            let svc: ServiceRef = me;
            fw.remove_from_tick(&svc);
            fw.remove_system_service(&svc);
        }
        true
    }

    /// Gets the simulation start date.
    fn get_sim_start_date(&self, out_date: &dyn DateInterface) {
        out_date.set_2(1, 1, 2000);
    }

    /// Returns the simulator's live date object (the date subobject of its internal date), shared rather than copied.
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(self.date.clone() as Rc<dyn DateInterface>)
    }

    /// Gets the simulation date as individual integer fields.
    fn get_sim_date_fields(
        &self,
        out_year: Option<&mut i32>,
        out_month: Option<&mut i32>,
        out_day_of_month: Option<&mut i32>,
        out_day_of_year: Option<&mut i32>,
        out_week_day: Option<&mut i32>,
    ) {
        let d = JulianDate::from_jday(self.date.day_number());
        if let Some(p) = out_year {
            *p = d.year().cast_signed();
        }
        if let Some(p) = out_month {
            *p = d.month().cast_signed();
        }
        if let Some(p) = out_day_of_month {
            *p = d.day_of_month().cast_signed();
        }
        if let Some(p) = out_day_of_year {
            *p = d.day_of_year().cast_signed();
        }
        if let Some(p) = out_week_day {
            *p = week_day(d.jday()).cast_signed();
        }
    }

    /// Returns the simulation date as a single number.
    fn get_sim_date_number(&self) -> i32 {
        self.date.day_number().cast_signed()
    }

    /// Pauses the simulation.
    fn pause(&self) {
        let v = self.pause_count();
        self.put_pause_count(v.wrapping_add(1));
        if v == 0 {
            self.post_message_server_message(MSG_PAUSE, 1, 0, 0);
        }
    }

    /// Pauses the simulation (hidden variant).
    fn hidden_pause(&self) {
        let v = self.hidden_pause_count();
        self.put_hidden_pause_count(v.wrapping_add(1));
        if v == 0 {
            self.post_message_server_message(MSG_HIDDEN_PAUSE, 1, 0, 0);
        }
    }

    /// Pauses the simulation in emergency mode.
    fn emergency_pause(&self) {
        SimulatorInterface::pause(self);
        if self.pause_allowed() != 0 {
            self.put_pause_allowed(0);
        }
        let v = self.emergency_pause_count();
        self.put_emergency_pause_count(v.wrapping_add(1));
        if v == 0 {
            self.post_message_server_message(MSG_EMERGENCY_PAUSE, 1, 0, 0);
        }
    }

    /// Resumes the simulation.
    fn resume(&self) {
        if self.pause_allowed() == 0 {
            return;
        }
        let v = self.pause_count().wrapping_sub(1);
        self.put_pause_count(v);
        if v == 0 {
            self.post_message_server_message(MSG_PAUSE, 0, 0, 0);
        }
    }

    /// Resumes the simulation from a hidden pause.
    fn hidden_resume(&self) {
        let v = self.hidden_pause_count().wrapping_sub(1);
        self.put_hidden_pause_count(v);
        if v == 0 {
            self.post_message_server_message(MSG_HIDDEN_PAUSE, 0, 0, 0);
        }
    }

    /// Resumes the simulation from an emergency pause.
    fn emergency_resume(&self) {
        if self.pause_allowed() != 1 {
            self.put_pause_allowed(1);
        }
        SimulatorInterface::resume(self);
        let v = self.emergency_pause_count().wrapping_sub(1);
        self.put_emergency_pause_count(v);
        if v == 0 {
            self.post_message_server_message(MSG_EMERGENCY_PAUSE, 0, 0, 0);
        }
    }

    /// Returns whether the simulation is paused.
    fn is_paused(&self) -> bool {
        self.pause_count() > 0
    }
    /// Returns whether the simulation is hidden-paused.
    fn is_hidden_paused(&self) -> bool {
        self.hidden_pause_count() > 0
    }
    /// Returns whether the simulation is emergency-paused.
    fn is_emergency_paused(&self) -> bool {
        self.emergency_pause_count() > 0
    }
    /// Returns whether any kind of pause is active.
    fn is_any_paused(&self) -> bool {
        self.pause_count() > 0 || self.hidden_pause_count() > 0 || self.emergency_pause_count() > 0
    }

    /// Adds an agent entry for the given target at the given index. A negative index is ignored.
    fn add_agent(&self, target_ref: Option<&TargetRef>, index: i32, name: &EngineString, flags: u32) -> bool {
        if (0..=10).contains(&index) {
            let mask = if self.city_established() < 1 { 1 } else { 2 };
            let info = AgentInfo {
                target: target_ref.cloned(),
                enabled: (mask & flags) != 0,
                name: Rc::from(name.as_str()),
                flags,
            };
            let key = self.assign_agent_key(target_ref);
            self.agents.borrow_mut()[index.wrap::<usize>()].entry(key).or_insert(info);
        }
        true
    }

    /// Removes the agent for the target at the given index. A negative index is refused (returns false) rather than read out of bounds; valid indices are 0 to 10.
    fn remove_agent(&self, target_ref: Option<&TargetRef>, index: i32) -> bool {
        if !(0..=10).contains(&index) {
            return false;
        }
        let i = index.wrap::<usize>();
        let Some(key) = self.agent_key(target_ref) else { return false };
        if !self.agents.borrow()[i].contains_key(&key) {
            return false;
        }
        if self.iters.borrow()[i] == Some(key) {
            let nx = self.succ(i, key);
            self.iters.borrow_mut()[i] = nx;
        }
        let removed = self.agents.borrow_mut()[i].remove(&key);
        drop(removed);
        true
    }

    /// Removes the agent entry for the given target.
    fn remove_agent_by_target(&self, target_ref: Option<&TargetRef>) -> bool {
        let mut any = false;
        for i in 0..11 {
            any |= SimulatorInterface::remove_agent(self, target_ref, i);
        }
        any
    }

    /// Removes all agents.
    fn remove_all_agents(&self) -> bool {
        for i in 0..11 {
            SimulatorInterface::remove_all_agents_by_int(self, i);
        }
        true
    }

    /// Clears all agents at the given index. A negative index is ignored; valid indices run from 0 to 10.
    fn remove_all_agents_by_int(&self, index: i32) -> bool {
        if (0..=10).contains(&index) {
            let old = std::mem::take(&mut self.agents.borrow_mut()[index.wrap::<usize>()]);
            self.iters.borrow_mut()[index.wrap::<usize>()] = None;
            drop(old);
        }
        true
    }

    /// Collects the names of all registered agents into the given vector.
    fn enumerate_agents_by_name(&self, out_names: &mut Vec<EngineString>) {
        out_names.clear();
        let agents = self.agents.borrow();
        for set in agents.iter() {
            for info in set.values() {
                if !out_names.iter().any(|s| s.as_str().as_bytes() == info.name.as_bytes()) {
                    out_names.push(EngineString::from_str(&info.name));
                }
            }
        }
    }

    /// Returns whether the named agent is enabled.
    fn get_agent_enabled(&self, name: &EngineString) -> bool {
        let agents = self.agents.borrow();
        agents
            .iter()
            .any(|set| set.values().any(|i| EngineString::from_str(&i.name).is_equal(name, false) && i.enabled))
    }

    /// Enables or disables the named agent.
    fn set_agent_enabled(&self, name: &EngineString, enabled: bool) {
        for set in self.agents.borrow_mut().iter_mut() {
            for i in set.values_mut() {
                if EngineString::from_str(&i.name).is_equal(name, false) {
                    i.enabled = enabled;
                }
            }
        }
    }

    /// Returns the current simulation speed.
    fn get_sim_speed(&self) -> i32 {
        self.sim_speed()
    }

    /// Sets the simulation speed and returns a success flag.
    fn set_sim_speed(&self, sim_speed: i32) -> bool {
        if self.pause_allowed() == 0 {
            return false;
        }
        if self.sim_speed() != sim_speed {
            self.do_set_sim_speed(sim_speed);
        }
        true
    }

    /// Returns the current simulation time.
    fn get_sim_time(&self) -> i32 {
        self.sim_time()
    }
    fn set_sim_time(&self, sim_time: i32) {
        self.put_sim_time(sim_time);
    }
    fn set_max_milliseconds_per_tick(&self, max_milliseconds: u32) {
        self.put_max_ms_per_tick(max_milliseconds);
    }

    /// Returns the animation time dilation, read from a five-entry table stored on the simulator.
    fn get_animation_time_dilation(&self) -> f32 {
        let idx = if SimulatorInterface::is_emergency_paused(self) || ctx().vehicle_manager().is_driving_mode() {
            4
        } else if SimulatorInterface::is_paused(self) {
            0
        } else {
            match SimulatorInterface::get_sim_speed(self) {
                2 => 3,
                1 => 2,
                _ => 1,
            }
        };
        self.dilation.borrow()[idx]
    }

    fn set_city_established(&self, established: bool) {
        if (self.city_established() != 0) == established {
            return;
        }
        self.put_city_established(u8::from(established));
        let mask = if self.city_established() < 1 { 1 } else { 2 };
        for set in self.agents.borrow_mut().iter_mut() {
            for i in set.values_mut() {
                i.enabled = (i.flags & mask) != 0;
            }
        }
    }
}

pub fn get_gzclsid() -> u32 {
    CLSID_SIMULATOR
}

/// Tests that build a simulator write the limit timer's global coefficients, so this lock serializes them within the test binary.
#[cfg(test)]
pub(crate) static SIM_GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests_r_o0_13 {
    use super::*;

    /// The sim date getter returns a reference to the same date the simulator advances, not a copy. Date comparison yields a signed three-way result.
    #[test]
    fn get_sim_date_is_live_member() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let sim = Simulator::new();
        let d = sim.get_sim_date().unwrap();
        assert_eq!(d.day_number(), JulianDate::new(1, 1, 2000).jday());
        sim.set_mode(4, 100, JulianDate::new(3, 15, 2001).jday());
        assert_eq!((d.month(), d.day_of_month(), d.year()), (3, 15, 2001));
        assert_eq!(d.day_number().cast_signed(), sim.get_sim_date_number());
        let o = SharedDate::new(d.day_number() + 1);
        assert_eq!(d.compare_to(&o), 0xffff_ffff);
        assert_eq!(o.compare_to(&*d), 1);
        assert_eq!(d.compare_to(&*d), 0);
        assert!(d.lt(&o) && !o.lt(&*d));
    }
}

/// Per-visit node copies of the agent walks share the agent's name instead of copying it. Name-keyed lookups still see the name stored when an agent was added.
#[cfg(test)]
mod tests_agent_node {
    use super::*;

    struct Idle;
    impl framework::message2::MessageTarget2Interface for Idle {
        fn do_message(&self, _: &MessageRef) -> bool {
            true
        }
    }

    #[test]
    fn node_copy_shares_the_name_and_name_lookups_still_work() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let sim = Simulator::new();
        let t: TargetRef = Rc::new(Idle);
        assert!(SimulatorInterface::add_agent(&*sim, Some(&t), 10, &EngineString::from_str("idle agent"), 3));
        let key = sim.agent_key(Some(&t)).expect("the simulator has seen the target");
        let a = sim.node(10, key).expect("the agent added to set 10");
        let b = sim.node(10, key).expect("the agent added to set 10");
        // Two visits, one name allocation: the copy is a reference count, not a new string.
        assert!(Rc::ptr_eq(&a.name, &b.name));
        assert_eq!(&*a.name, "idle agent");
        let mut names = Vec::new();
        SimulatorInterface::enumerate_agents_by_name(&*sim, &mut names);
        assert_eq!(names.iter().map(EngineString::as_str).collect::<Vec<_>>(), ["idle agent"]);
        // Mask 3 with an unestablished city (mask 1): enabled; then off and on again by name.
        assert!(SimulatorInterface::get_agent_enabled(&*sim, &EngineString::from_str("IDLE AGENT")));
        SimulatorInterface::set_agent_enabled(&*sim, &EngineString::from_str("idle agent"), false);
        assert!(!sim.node(10, key).expect("still there").enabled);
        SimulatorInterface::set_agent_enabled(&*sim, &EngineString::from_str("idle agent"), true);
        assert!(sim.node(10, key).expect("still there").enabled);
    }
}

/// Init registers the simulator with the framework as a system service and tick participant, so the framework's idle/tick path reaches the simulator's tick handler through the service wrapper. Shutdown unregisters it from both.
#[cfg(test)]
mod tests_framework_tick;

/// The mod hooks of the simulator (docs/ARCHITECTURE.md, "Mods"): no mod, no call and the same run;
/// the example mod's month hook in a headless run.
#[cfg(test)]
mod tests_mod_hooks;

/// A mod's suppressed sounds reach the sound filter the simulator installs.
#[cfg(test)]
mod tests_mod_sounds;

/// B0535: the agents of a set run in creation order, not in the order of their addresses.
#[cfg(test)]
mod tests_agent_order;

/// The `SimDate` cheat, handled by the game or by a mod that registered the cheat code.
#[cfg(test)]
mod tests_simdate_cheat;

/// B0537: the driver holds the automata paused before every step unless they are let run.
#[cfg(test)]
mod tests_e2e_automata {
    use super::*;

    /// Behaviour: a driven step holds the automata manager's paused flag at 1 by default and at 0 once
    /// `e2e::set_automata_running(true)`, and back at 1 after `set_automata_running(false)`.
    /// Why: the original's test dylib (av_e2e.c) forces `AutomataManager::sbSimSpeedPaused` to 1 before
    /// every step, and its `SC4E2E_AUTOMATA=1` switch forces it to 0 instead (the runner's recordings of
    /// scenarios/evidence/original-automata ran both ways), so the port needs the same two settings to
    /// compare vehicles with the original.
    #[test]
    fn a_step_holds_the_automata_paused_unless_they_are_let_run() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let sim = Simulator::new();
        av_automata::automata::set_sim_speed_paused(false);
        sim.e2e_step();
        assert!(av_automata::automata::sim_speed_paused(), "paused by default");
        e2e::set_automata_running(true);
        sim.e2e_step();
        assert!(!av_automata::automata::sim_speed_paused(), "running when let run");
        e2e::set_automata_running(false);
        sim.e2e_step();
        assert!(av_automata::automata::sim_speed_paused(), "paused again");
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<SimulatorState>();
    }
}

/// W401 §3.2: on the live decoupled path a paused frame runs one idle pass and yields, and the
/// slice is measured against a sub-millisecond deadline instead of the integer-ms tick timer.
#[cfg(test)]
mod tests_paused_idle {
    use super::*;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    /// An idle agent whose every idle message busy-works for `cost` and is counted.
    struct HeavyIdle {
        passes: Rc<Cell<u32>>,
        cost: Duration,
    }
    impl framework::message2::MessageTarget2Interface for HeavyIdle {
        fn do_message(&self, m: &MessageRef) -> bool {
            if m.get_type() == MSG_IDLE {
                self.passes.set(self.passes.get() + 1);
                if framework::clock::deterministic() {
                    framework::clock::advance_ms(5);
                }
                // The pass always takes `cost` of real time: the loop counts an idle pass as work by its wall time
                // (`IDLE_WORK_US`), so a pass that only moved the deterministic clock would count as work only when
                // it ran cold (the first simulator test of the process) and the test would depend on test order.
                let t0 = Instant::now();
                while t0.elapsed() < self.cost {
                    std::hint::spin_loop();
                }
            }
            true
        }
    }

    struct Ms2;
    impl MessageServer2Interface for Ms2 {
        fn message_send(&self, _: &MessageRef) -> bool {
            true
        }
        fn message_post(&self, _: &MessageRef, _: bool) -> bool {
            true
        }
        fn add_notification(&self, _: &TargetRef, _: u32) -> bool {
            true
        }
        fn remove_notification(&self, _: &TargetRef, _: u32) -> bool {
            true
        }
        fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
            true
        }
        fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
            true
        }
        fn on_tick(&self, _: u32) -> bool {
            true
        }
        fn get_message_queue_size(&self) -> u32 {
            0
        }
        fn set_always_clear_queue_on_tick(&self, _: bool) {}
    }

    /// Reads of the ms clock per elapsed millisecond: the integer-ms tick timer stays below the
    /// 1 ms slice for many passes, so only the pass logic decides when the loop ends.
    const READS_PER_MS: u32 = 400;

    /// A simulator with one heavy idle agent (`cost` per idle pass), a 1 ms display period and the
    /// given pause count. Returns the idle pass counter.
    fn heavy_idle_sim(cost: Duration, paused: i32) -> (Rc<Simulator>, Rc<Cell<u32>>) {
        ::av_lib::limit_timer::reset_limit_timer_coeffs();
        let reads = Rc::new(Cell::new(0u32));
        av_win::rz::set_clock(Some(Rc::new(move || {
            reads.set(reads.get() + 1);
            reads.get() / READS_PER_MS
        })));
        set_perf_clock(Some(PerfClock {
            counter: Rc::new(|| 1_000_000_000),
            frequency: Rc::new(|| 1_000_000_000),
            mach_time: Rc::new(|| 1_000_000_000),
        }));
        ctx().set_ms2(Some(Rc::new(Ms2)));
        ctx().set_ccm(None);
        ctx().set_command_server(None);
        let sim = Simulator::new();
        let passes = Rc::new(Cell::new(0));
        let t: TargetRef = Rc::new(HeavyIdle { passes: passes.clone(), cost });
        assert!(SimulatorInterface::add_agent(&*sim, Some(&t), 10, &EngineString::from_str("heavy idle"), 3));
        sim.put_initialized(true);
        sim.put_pause_count(paused);
        frame_decoupling::set_display_period_ms(Some(1));
        (sim, passes)
    }

    fn teardown() {
        frame_decoupling::set_display_period_ms(None);
        ctx().set_ms2(None);
        av_win::rz::set_clock(None);
        set_perf_clock(None);
    }

    /// Behaviour: paused, decoupled, live: one `on_tick` runs exactly one idle pass and yields.
    /// Why: a heavy idle pass (>= `IDLE_WORK_US`) used to count as work, so the paused loop kept
    /// spinning until the integer-ms tick timer crossed the 1 ms slice, burning 1-2 ms per frame.
    #[test]
    fn paused_decoupled_frame_runs_one_idle_pass() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _live = framework::clock::deterministic_on_this_thread(false);
        let (sim, passes) = heavy_idle_sim(Duration::from_micros(150), 1);
        let t0 = Instant::now();
        assert!(sim.on_tick(0));
        let took = t0.elapsed();
        teardown();
        assert_eq!(passes.get(), 1, "one idle pass per paused frame");
        assert!(took < Duration::from_millis(1), "a paused frame yields right after its idle pass: {took:?}");
        assert_eq!(sim.sim_owed_ms(), 0, "a paused frame owes the sim nothing");
    }

    /// Behaviour: running (not paused), decoupled, live: the loop ends at the real 1 ms slice
    /// deadline even though the integer-ms tick timer has not moved yet.
    /// Why: the integer-ms timer overshoots short slices by up to a whole millisecond boundary.
    #[test]
    fn running_decoupled_frame_ends_at_the_sub_ms_deadline() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _live = framework::clock::deterministic_on_this_thread(false);
        let (sim, passes) = heavy_idle_sim(Duration::from_micros(150), 0);
        assert!(sim.on_tick(0));
        teardown();
        // 1 ms / 150 us: at most 7 passes fit before the deadline (one more may straddle it).
        assert!((1..=8).contains(&passes.get()), "passes bounded by the 1 ms deadline: {}", passes.get());
    }

    /// Behaviour: deterministic mode keeps the original loop: idle work still counts as work and
    /// only the tick timer ends the loop, so the paused frame runs several idle passes.
    #[test]
    fn deterministic_paused_loop_is_untouched() {
        let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _det = framework::clock::deterministic_on_this_thread(true);
        let (sim, passes) = heavy_idle_sim(Duration::from_micros(150), 1);
        // Advance both the ms clock and the perf counter with each pass so the deterministic
        // tick timer crosses the 1 ms slice cleanly after 3 idle passes regardless of test order.
        let p_ms = passes.clone();
        av_win::rz::set_clock(Some(Rc::new(move || 100 + p_ms.get() / 3)));
        let p_perf = passes.clone();
        let p_mach = passes.clone();
        set_perf_clock(Some(PerfClock {
            counter: Rc::new(move || 1_000_000_000 + u64::from(p_perf.get()) * 350_000),
            frequency: Rc::new(|| 1_000_000_000),
            mach_time: Rc::new(move || 1_000_000_000 + u64::from(p_mach.get()) * 350_000),
        }));
        assert!(sim.on_tick(0));
        teardown();
        assert!(passes.get() > 1, "deterministic mode runs until the tick timer: {}", passes.get());
    }
}
