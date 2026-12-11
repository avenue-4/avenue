//! The single platform clock, and the deterministic-mode switch of the test kernel.
//!
//! Every wall-clock reader goes through this module: `mach_absolute_time` and what SDL derives from it (SDL_GetTicks, SDL_GetPerformanceCounter/Frequency), the C library `time()` and `clock()`, and the Unix time of file stamps. In a normal run each function is the real platform call.
//!
//! The game is not reproducible by itself (wall-clock work budgets, RNG seeds from `time()`). A fixed schedule pins those sources, and [`set_deterministic`] makes this port follow the same schedule. The test kernel (crates/av-test) turns it on; the game binary never does:
//!
//! - `time()` returns [`FIXED_EPOCH`] and `clock()` returns 0 on every thread. The Lua `os.time`/`os.date` keep the real time, and they do here too: the vendored Lua calls the C library directly.
//! - A virtual mach clock applies on the game thread (the thread that installed it). Inside a city load or a simulation step ([`StepGuard`]) every read advances [`READ_NS`] and returns the new value; elsewhere nothing moves between reads. The driver advances it between frames ([`advance_ms`]: [`STEP_MS`] between two sim steps). A load arms it on a whole millisecond of SDL's tick epoch ([`arm_for_load`]), so every timer threshold (milliseconds of SDL_GetTicks) falls on the same read in every run. Units are nanoseconds: `mach_timebase_info` reports 1/1, so one unit is 1 ns.
//!
//! Between loads (boot, region view) the clock follows the real one; the driver advances it per frame instead (deterministic as well; nothing is simulated there).

use crate::cast::*;
use crate::thread_state::THREAD_STATE;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// av_e2e.c kFixedEpoch (line 80): what `time()` returns, 2001-09-09 01:46:40 UTC.
pub const FIXED_EPOCH: i64 = 1_000_000_000;
/// av_e2e.c kReadNs (line 143): virtual time per clock read inside a load or a sim step.
pub const READ_NS: u64 = 100_000;
/// av_e2e.c kStepMs (line 81): virtual milliseconds between two sim steps.
pub const STEP_MS: u64 = 10_000;
/// Mach time units per millisecond on the virtual clock. The timebase is 1/1, so one unit is one nanosecond.
pub const NS_PER_MS: u64 = 1_000_000;
/// SDL's `start_mach` on the virtual clock (any whole millisecond; only differences are read).
pub const VIRTUAL_SDL_START: u64 = 1_000 * NS_PER_MS;

static DETERMINISTIC: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The switch of one thread when [`deterministic_on_this_thread`] set it; `None`: the
    /// process-wide switch.
    static THREAD_DETERMINISTIC: Cell<Option<bool>> = const { Cell::new(None) };
}

/// True in the test kernel's deterministic mode (or on a thread that turned it on for itself,
/// [`deterministic_on_this_thread`]).
pub fn deterministic() -> bool {
    THREAD_DETERMINISTIC.with(Cell::get).unwrap_or_else(|| DETERMINISTIC.load(Ordering::Relaxed))
}

/// Sets the switch for the calling thread only, until the returned guard drops; other threads
/// keep the process-wide value. Tests that check both modes use it, so tests running in
/// parallel threads never see each other's mode. This exists only in Avenue.
#[must_use = "the thread's mode ends when the guard drops"]
pub fn deterministic_on_this_thread(on: bool) -> ThreadDeterministic {
    let previous = THREAD_DETERMINISTIC.with(|c| c.replace(Some(on)));
    ThreadDeterministic { previous }
}

/// Guard of [`deterministic_on_this_thread`]: puts the thread's previous mode back on drop.
pub struct ThreadDeterministic {
    previous: Option<bool>,
}

impl Drop for ThreadDeterministic {
    fn drop(&mut self) {
        THREAD_DETERMINISTIC.with(|c| c.set(self.previous));
    }
}

/// The switch. On: fixed `time()`/`clock()`, the e2e `rand()` (`libc_rand`), RNG statics
/// reseeded at every takeover (random), and the takeover / one-step-per-frame of the app; the
/// virtual clock itself is per thread ([`install_virtual`]).
pub fn set_deterministic(on: bool) {
    DETERMINISTIC.store(on, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------------------------
// The real platform
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod mach {
    #[repr(C)]
    #[derive(Default)]
    pub struct TimebaseInfo {
        pub numer: u32,
        pub denom: u32,
    }
    unsafe extern "C" {
        pub fn mach_absolute_time() -> u64;
        pub fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
    }
}

fn real_mach() -> u64 {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: libSystem function without arguments.
        unsafe { mach::mach_absolute_time() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        static T0: OnceLock<std::time::Instant> = OnceLock::new();
        T0.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
    }
}

fn real_timebase() -> (u32, u32) {
    #[cfg(target_os = "macos")]
    {
        static TB: OnceLock<(u32, u32)> = OnceLock::new();
        *TB.get_or_init(|| {
            let mut tb = mach::TimebaseInfo::default();
            // SAFETY: writes only the struct passed.
            unsafe { mach::mach_timebase_info(&raw mut tb) };
            if tb.numer == 0 || tb.denom == 0 { (1, 1) } else { (tb.numer, tb.denom) }
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        (1, 1)
    }
}

/// SDL's `start_mach` (taken at `SDL_Init`; here at the first SDL clock call of the process).
fn real_sdl_start() -> u64 {
    static START: OnceLock<u64> = OnceLock::new();
    *START.get_or_init(real_mach)
}

// ---------------------------------------------------------------------------------------------
// The virtual clock (per thread)
// ---------------------------------------------------------------------------------------------

/// The plain counters of the virtual clock, changed under one borrow.
#[derive(Default)]
struct VirtState {
    now: u64,
    /// > 0 inside a load or a sim step: every read advances READ_NS.
    in_step: u32,
    /// Reads made inside steps (av_e2e.c `g_reads`, diagnostics).
    reads: u64,
    /// > 0 inside a blocking wait on the clock ([`begin_wait`]): every read advances READ_NS.
    in_wait: u32,
}

struct Virtual {
    st: RefCell<VirtState>,
    /// Called on every read; returns extra units to advance first (the kernel's modal-loop
    /// watchdog, `av_win::headless::VirtualClock`).
    hook: RefCell<Option<Rc<dyn Fn() -> u64>>>,
}

thread_local! {
    static VIRTUAL: RefCell<Option<Rc<Virtual>>> = const { RefCell::new(None) };
}

fn virt() -> Option<Rc<Virtual>> {
    VIRTUAL.try_with(|v| v.borrow().clone()).ok().flatten()
}

/// Installs the virtual clock on this thread at `start_ms` milliseconds of SDL ticks (kept when
/// one is already installed: only the time moves to `start_ms`).
pub fn install_virtual(start_ms: u32) {
    let now = VIRTUAL_SDL_START + u64::from(start_ms) * NS_PER_MS;
    if let Some(v) = virt() {
        v.st.borrow_mut().now = now;
        return;
    }
    let v = Rc::new(Virtual { st: RefCell::new(VirtState { now, ..VirtState::default() }), hook: RefCell::new(None) });
    let _ = VIRTUAL.try_with(|c| *c.borrow_mut() = Some(v));
}

/// Back to the real clock on this thread.
pub fn uninstall_virtual() {
    let _ = VIRTUAL.try_with(|c| *c.borrow_mut() = None);
}

/// True when this thread reads the virtual clock.
pub fn is_virtual() -> bool {
    virt().is_some()
}

/// The per-read hook (see [`Virtual::hook`]); `None` removes it.
pub fn set_read_hook(f: Option<Rc<dyn Fn() -> u64>>) {
    if let Some(v) = virt() {
        *v.hook.borrow_mut() = f;
    }
}

/// Advances the virtual clock by `ms` (between frames / steps). No effect on the real clock.
pub fn advance_ms(ms: u64) {
    advance_units(ms * NS_PER_MS);
}

/// Advances the virtual clock by `units` (ns).
pub fn advance_units(units: u64) {
    if let Some(v) = virt() {
        let mut st = v.st.borrow_mut();
        st.now = st.now.wrapping_add(units);
    }
}

/// The virtual clock now, without a read (None: real clock on this thread).
pub fn virtual_now() -> Option<u64> {
    virt().map(|v| v.st.borrow().now)
}

/// Clock reads made inside steps since the clock was installed.
pub fn step_reads() -> u64 {
    virt().map_or(0, |v| v.st.borrow().reads)
}

/// `sc4e2e_scenario.c` `vclock_arm` (487) / av_e2e.c `boot_on_idle` (975): the clock moves to the
/// next whole millisecond of SDL's tick epoch, `start + ((now - start) / ms + 1) * ms`, never
/// behind what it already returned.
pub fn arm_for_load() {
    if let Some(v) = virt() {
        let ms = NS_PER_MS;
        let mut st = v.st.borrow_mut();
        st.now = VIRTUAL_SDL_START + ((st.now - VIRTUAL_SDL_START) / ms + 1) * ms;
    }
}

/// Inside a load or a sim step while alive (av_e2e.c `g_in_step`): every virtual read advances
/// [`READ_NS`]. Nests.
pub struct StepGuard(Option<Rc<Virtual>>);

/// Starts a [`StepGuard`] (no effect on a thread with the real clock).
pub fn begin_step() -> StepGuard {
    let v = virt();
    if let Some(v) = &v {
        v.st.borrow_mut().in_step += 1;
    }
    StepGuard(v)
}

impl Drop for StepGuard {
    fn drop(&mut self) {
        if let Some(v) = &self.0 {
            let mut st = v.st.borrow_mut();
            st.in_step = st.in_step.saturating_sub(1);
        }
    }
}

/// True inside a [`StepGuard`].
pub fn in_step() -> bool {
    virt().is_some_and(|v| v.st.borrow().in_step > 0)
}

/// Test kernel only. Keeps a blocking wait on the clock making progress by polling `SDL_GetTicks` between sleeps until the wanted time has passed. In the game the wall clock moves during such a wait, but the virtual clock does not move between reads outside a step, so without this the wait would never end.
/// Inside a [`WaitGuard`] every read advances [`READ_NS`]. This is deterministic, as inside a step, but not counted in [`step_reads`]. The time spent waiting is what other timers on this clock see afterwards. No effect on a thread with the real clock. Guards nest.
pub struct WaitGuard(Option<Rc<Virtual>>);

/// Starts a [`WaitGuard`].
pub fn begin_wait() -> WaitGuard {
    let v = virt();
    if let Some(v) = &v {
        v.st.borrow_mut().in_wait += 1;
    }
    WaitGuard(v)
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        if let Some(v) = &self.0 {
            let mut st = v.st.borrow_mut();
            st.in_wait = st.in_wait.saturating_sub(1);
        }
    }
}

/// This exists only in Avenue, in the test kernel (B0330). It is alive while the 3D view draws
/// its frame. The kernel's allocation arena (crates/av-test/src/arena.rs) serves what is
/// allocated meanwhile from a region of its own, so the draw path's buffers, whose sizes depend
/// on what the renderer drew before, never sit between the simulation's objects and never move
/// them to other addresses. No effect outside the kernel. Nests.
pub struct PresentationGuard(());

/// Starts a [`PresentationGuard`].
pub fn begin_presentation() -> PresentationGuard {
    let _ = THREAD_STATE.try_with(|tls| tls.presentation.set(tls.presentation.get() + 1));
    PresentationGuard(())
}

impl Drop for PresentationGuard {
    fn drop(&mut self) {
        let _ = THREAD_STATE.try_with(|tls| tls.presentation.set(tls.presentation.get().saturating_sub(1)));
    }
}

/// True inside a [`PresentationGuard`] on this thread.
pub fn in_presentation() -> bool {
    THREAD_STATE.try_with(|tls| tls.presentation.get() > 0).unwrap_or(false)
}

fn virtual_read(v: &Virtual) -> u64 {
    // The hook runs before any borrow of the state: it may read the clock itself.
    let hook = v.hook.borrow().clone();
    let extra = hook.map_or(0, |h| h());
    let (now, trace) = {
        let mut st = v.st.borrow_mut();
        st.now = st.now.wrapping_add(extra);
        if st.in_step > 0 {
            st.now = st.now.wrapping_add(READ_NS);
            st.reads += 1;
            (st.now, Some(st.reads))
        } else {
            if st.in_wait > 0 {
                st.now = st.now.wrapping_add(READ_NS);
            }
            (st.now, None)
        }
    };
    if let Some(reads) = trace
        && (THREAD_STATE.try_with(|tls| std::cell::Cell::get(&tls.trace_read_sites)).unwrap_or(false)
            || reads <= trace_reads_upto())
    {
        log_read_site();
    }
    now
}

/// Diagnostics (the test kernel's `SC4TEST_TRACE_STEP`, av_e2e.c `SC4E2E_TRACE_STEP)`: while on, every
/// clock read inside a step logs its call site (`R f < g < ...`) to stderr.
pub fn set_trace_read_sites(on: bool) {
    let _ = THREAD_STATE.try_with(|tls| tls.trace_read_sites.set(on));
}

/// Diagnostics: `SC4TEST_TRACE_READS_UPTO=N` logs the call site of the first N reads made inside
/// loads and steps (the city load's reads come first).
fn trace_reads_upto() -> u64 {
    static UPTO: OnceLock<u64> = OnceLock::new();
    *UPTO.get_or_init(|| std::env::var("SC4TEST_TRACE_READS_UPTO").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Whether [`set_trace_read_sites`] is on.
pub fn trace_read_sites() -> bool {
    THREAD_STATE.try_with(|tls| std::cell::Cell::get(&tls.trace_read_sites)).unwrap_or(false)
}

fn log_read_site() {
    let bt = std::backtrace::Backtrace::force_capture().to_string();
    let mut names = Vec::new();
    for line in bt.lines() {
        let l = line.trim();
        // "N: path::to::fn" lines (the "at file:line" lines are skipped).
        let Some((_, name)) = l.split_once(": ") else { continue };
        if l.starts_with("at ") || name.starts_with("std::") || name.starts_with("core::") || name.contains("backtrace")
        {
            continue;
        }
        let short = name.rsplit("::").find(|p| !(p.len() == 17 && p.starts_with('h'))).unwrap_or(name);
        if matches!(
            short,
            "log_read_site" | "virtual_read" | "mach_absolute_time" | "mach_ns" | "sdl_get_ticks" | "ticks"
        ) {
            continue;
        }
        names.push(short.to_string());
        if names.len() >= 6 {
            break;
        }
    }
    diag_log(&format!("R {}", names.join(" < ")));
}

/// Diagnostics: appends a line to the file `SC4TEST_DIAG` names (nothing without it). The test
/// kernel's workers keep only the end of stderr.
pub fn diag_log(line: &str) {
    use std::io::Write;
    if let Some(p) = std::env::var_os("SC4TEST_DIAG")
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{line}");
    }
}

// ---------------------------------------------------------------------------------------------
// The readers
// ---------------------------------------------------------------------------------------------

/// `mach_absolute_time()` (libSystem): one clock read.
pub fn mach_absolute_time() -> u64 {
    match virt() {
        Some(v) => virtual_read(&v),
        None => real_mach(),
    }
}

/// One `mach_absolute_time()` read in nanoseconds, for code that uses a fixed 1e6 cycles-per-millisecond coefficient (timebase 1/1). Same value as [`mach_absolute_time`] on the virtual clock.
pub fn mach_ns() -> u64 {
    mach_to_ns(mach_absolute_time())
}

/// `mach_timebase_info` as (numer, denom); 1/1 on the virtual clock.
pub fn mach_timebase_info() -> (u32, u32) {
    if is_virtual() { (1, 1) } else { real_timebase() }
}

/// Milliseconds to mach units (av_e2e.c `ms_to_mach` 145: `ms * 1e6 * denom / numer`).
pub fn ms_to_mach(ms: u64) -> u64 {
    let (numer, denom) = mach_timebase_info();
    ms * NS_PER_MS * u64::from(denom) / u64::from(numer)
}

/// Mach units to nanoseconds.
pub fn mach_to_ns(units: u64) -> u64 {
    let (numer, denom) = mach_timebase_info();
    (u128::from(units) * u128::from(numer) / u128::from(denom)).trunc::<u64>()
}

/// Milliseconds since the SDL tick epoch: `(mach_absolute_time() - start_mach) * numer / denom / 1000000`, from one clock read. The game's timers count in these milliseconds.
pub fn sdl_get_ticks() -> u32 {
    if let Some(v) = virt() {
        ((virtual_read(&v) - VIRTUAL_SDL_START) / NS_PER_MS).trunc::<u32>()
    } else {
        let start = real_sdl_start();
        (mach_to_ns(real_mach().wrapping_sub(start)) / NS_PER_MS).trunc::<u32>()
    }
}

/// The raw `mach_absolute_time()` value, as `SDL_GetPerformanceCounter` reports it.
pub fn sdl_get_performance_counter() -> u64 {
    mach_absolute_time()
}

/// The performance counter frequency: `denom * 1000000000 / numer`.
pub fn sdl_get_performance_frequency() -> u64 {
    let (numer, denom) = mach_timebase_info();
    u64::from(denom).wrapping_mul(1_000_000_000) / u64::from(numer)
}

/// `time(NULL)`: seconds since the Unix epoch; [`FIXED_EPOCH`] in deterministic mode.
pub fn c_time() -> i64 {
    if deterministic() {
        return FIXED_EPOCH;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs().cast_signed())
}

/// The C library `clock()`: CPU time of the whole process in microseconds (`CLOCKS_PER_SEC` =
/// 1000000 on macOS), on every OS ([`crate::os::process_cpu_time_micros`]); 0 in deterministic
/// mode (`av_e2e.c` `my_clock`: CPU time is never reproducible). See `crate::time::c_clock`.
pub fn c_clock() -> u64 {
    if deterministic() {
        return 0;
    }
    crate::os::process_cpu_time_micros()
}

/// Wall time since the Unix epoch, for what the original stamps with `time()` (file dates,
/// cookies): `time()` seconds with the real sub-second part, the fixed epoch in deterministic
/// mode.
pub fn unix_time() -> std::time::Duration {
    if deterministic() {
        return std::time::Duration::from_secs(FIXED_EPOCH as u64);
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

/// A point on the platform clock for port-side elapsed-time measurements that stand for a
/// Timer / mach read of the original (replaces `std::time::Instant` in game code, which would
/// read the wall clock behind the virtual one's back).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Instant(u64);

impl Instant {
    /// One `mach_absolute_time` read.
    pub fn now() -> Instant {
        Instant(mach_absolute_time())
    }

    /// Nanoseconds since `self` (one read).
    pub fn elapsed_ns(&self) -> u64 {
        mach_to_ns(mach_absolute_time().wrapping_sub(self.0))
    }

    /// Milliseconds since `self` (one read).
    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed_ns() / NS_PER_MS
    }

    /// Microseconds since `self` (one read).
    pub fn elapsed_us(&self) -> u64 {
        self.elapsed_ns() / 1000
    }
}

#[cfg(test)]
mod tests;
