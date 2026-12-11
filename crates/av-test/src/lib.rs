//! Headless test kernel (design: .tasks/drafts/test-kernel-design.md, sections 2-3).
//!
//! One boot of the PRODUCTION wiring (`Framework::s_init` with `Application`, as
//! `crates/avenue/src/bin/avenue/main.rs` does); the only fakes are the platform edges: the
//! software `Window` screen, a `WinEventQueue` fed only by the UI crawler's synthetic input
//! ([`ui`], through the winit translator; no OS window), a fixed display, the
//! null GPU (`graphic::wgpu_driver::NullDriver`; `SC4TEST_GPU=1` for the headless wgpu one), the
//! virtual `Window` clock of `av_win::headless` and the app switches of `avenue::headless` (no OS
//! alert, no audio device, popups off). Cities are entered and left through the game's own
//! command server (`LoadRegion`, `LoadCity`, `QuitCity`); the user directory is the original's
//! `-UserDir:<dir>` switch (prefs.rs), so saves never touch the owner's files.
//!
//! [`KernelHost`] is the [`runner::Host`] of the Lua scenario suite (`scenarios/`, `tests/
//! scenarios.rs`): one per worker process, on the runner's 64 MB-stack game thread (the runner owns
//! the process shape, the wall-clock timeout and the RSS guard). It runs each scenario through the
//! game's own script server, as `-LuaScript:` does, with the port-only [`lua`] table installed.

/// Deterministic mode: the game thread's bump arena (pointer order == allocation order).
pub mod arena;

/// When a requested screenshot is captured: after the next input step, never in the turn that asked.
/// The original captures at the buffer swap, after the frame's input and paint, so a shot asked
/// for after a mouse move shows that move's result.
mod shot_gate {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::path::PathBuf;

    /// Shots taken from the request slot, each waiting for one more input step, in request order.
    #[derive(Default)]
    pub struct Gate {
        held: VecDeque<(PathBuf, u64)>,
    }

    impl Gate {
        /// `pending` are newly requested shots (in request order) and `pumps` the input steps done
        /// so far. Returns the shots to capture now, oldest first: every one requested before the
        /// latest input step. A newer request never drops an older one still waiting.
        pub fn poll(&mut self, pending: Vec<PathBuf>, pumps: u64) -> Vec<PathBuf> {
            self.held.extend(pending.into_iter().map(|p| (p, pumps)));
            let mut due = Vec::new();
            while let Some((_, at)) = self.held.front()
                && *at < pumps
            {
                due.extend(self.held.pop_front().map(|(p, _)| p));
            }
            due
        }

        /// Every shot still waiting, then `pending` (newly requested), oldest first, whatever
        /// the input steps: the shots to capture before the screen stops showing what they asked
        /// for.
        pub fn release_all(&mut self, pending: Vec<PathBuf>) -> Vec<PathBuf> {
            let mut out: Vec<PathBuf> = self.held.drain(..).map(|(p, _)| p).collect();
            out.extend(pending);
            out
        }
    }

    /// Writes one shot from the screen as last painted.
    pub type Writer = std::rc::Rc<dyn Fn(&std::path::Path)>;

    thread_local! {
        static GATE: RefCell<Gate> = RefCell::new(Gate::default());
        static PUMPS: Cell<u64> = const { Cell::new(0) };
        static WRITER: RefCell<Option<Writer>> = const { RefCell::new(None) };
    }

    /// The writer [`release_before_city_close`] captures with (the kernel's screen).
    pub fn set_writer(w: Option<Writer>) {
        WRITER.with(|s| *s.borrow_mut() = w);
    }

    /// Whether the script command `name` closes the city (`QuitCity`).
    pub fn closes_city(name: &str) -> bool {
        name == "QuitCity"
    }

    /// Before a command that closes the city runs: every shot asked for so far is written now,
    /// from the screen as last painted, which still shows the city. Held for the next input
    /// step instead, a shot asked for right before leaving would capture the region screen.
    pub fn release_before_city_close() {
        let shots = GATE.with(|g| g.borrow_mut().release_all(crate::lua::take_pending_shots()));
        if shots.is_empty() {
            return;
        }
        if let Some(w) = WRITER.with(|s| s.borrow().clone()) {
            for p in &shots {
                w(p);
            }
        }
    }

    /// One input step (event pump turn) happened.
    pub fn count_pump() {
        PUMPS.with(|p| p.set(p.get() + 1));
    }

    /// The shots due now, oldest first.
    pub fn due() -> Vec<PathBuf> {
        let pumps = PUMPS.with(Cell::get);
        GATE.with(|g| g.borrow_mut().poll(crate::lua::take_pending_shots(), pumps))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A shot requested in turn N (after that turn's input step) is captured only after turn
        /// N+1's input step. Before the gate the shot was taken in the requesting turn, one input
        /// step behind what the original's swap-time capture shows.
        #[test]
        fn shot_waits_for_the_next_input_step() {
            let none: Vec<PathBuf> = Vec::new();
            let mut g = Gate::default();
            assert_eq!(g.poll(vec![], 5), none);
            // Turn 5: input step done (pumps = 5), the script asks for a shot.
            assert_eq!(g.poll(vec!["a.png".into()], 5), none);
            // Still turn 5 (frame end): no new input step yet.
            assert_eq!(g.poll(vec![], 5), none);
            // Turn 6: its input step ran, then paint: capture.
            assert_eq!(g.poll(vec![], 6), vec![PathBuf::from("a.png")]);
            assert_eq!(g.poll(vec![], 7), none);
        }

        /// Two shots asked in one step are both captured after the next input step, in request
        /// order; neither replaces the other.
        #[test]
        fn two_requests_in_one_step_are_both_captured_in_order() {
            let mut g = Gate::default();
            assert!(g.poll(vec!["a.png".into()], 5).is_empty());
            assert!(g.poll(vec!["b.png".into()], 5).is_empty());
            assert_eq!(g.poll(vec![], 6), vec![PathBuf::from("a.png"), PathBuf::from("b.png")]);
            assert!(g.poll(vec![], 7).is_empty());
        }

        /// A shot asked in every step (frames(1) then shot, as the every-frame goldens do) is each
        /// captured one step later: a new request does not drop the one still waiting.
        #[test]
        fn a_shot_every_step_writes_every_shot() {
            let mut g = Gate::default();
            assert!(g.poll(vec!["1.png".into()], 5).is_empty());
            assert_eq!(g.poll(vec!["2.png".into()], 6), vec![PathBuf::from("1.png")]);
            assert_eq!(g.poll(vec!["3.png".into()], 7), vec![PathBuf::from("2.png")]);
            assert_eq!(g.poll(vec![], 8), vec![PathBuf::from("3.png")]);
        }

        /// A shot asked for right before `QuitCity` (wind_turbine's last zoom shot, spin12) is
        /// released at once, held ones first, so it is captured while the city is still on
        /// screen; before, it waited for the next input step, which already showed the region.
        #[test]
        fn shots_are_released_before_the_city_closes() {
            let mut g = Gate::default();
            assert!(g.poll(vec!["a.png".into()], 5).is_empty());
            assert_eq!(g.release_all(vec!["b.png".into()]), vec![PathBuf::from("a.png"), PathBuf::from("b.png")]);
            assert!(g.poll(vec![], 6).is_empty(), "a released shot is not captured again");
            assert!(closes_city("QuitCity"));
            assert!(!closes_city("LoadCity"));
        }

        /// The release writes every shot through the writer, in request order, and leaves
        /// nothing for the next frame.
        #[test]
        fn release_before_city_close_writes_through_the_writer() {
            let written = std::rc::Rc::new(RefCell::new(Vec::<PathBuf>::new()));
            let w = written.clone();
            set_writer(Some(std::rc::Rc::new(move |p: &std::path::Path| w.borrow_mut().push(p.to_path_buf()))));
            let pumps = PUMPS.with(Cell::get);
            GATE.with(|g| g.borrow_mut().poll(vec!["held.png".into()], pumps));
            release_before_city_close();
            set_writer(None);
            assert_eq!(*written.borrow(), vec![PathBuf::from("held.png")]);
            assert!(due().is_empty());
        }
    }
}
#[cfg(test)]
mod build_hygiene;
/// The runtime registry census (AVENUE_CENSUS=1, sc4kit registry-census).
pub mod census;
pub mod invariants;

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub mod lua;
pub mod mayor;
pub mod parity;
pub mod pcm;
pub mod recording;
pub mod robot;
pub mod runner;
/// Save records with per-process bytes taken out, for the save -> reload -> save invariant.
pub mod save_records;
pub mod sim_trace;
pub mod step_trace;
mod thread_state;
pub mod trace;
pub mod ui;

use framework::cast::*;

/// The host's system answers, except that a backing store is always reported (see [`Kernel::boot`]).
struct KernelSystemInfo;
impl avenue::config_rule_manager::ConfigSystemInfo for KernelSystemInfo {
    fn user_name(&self) -> String {
        HostSystemInfo.user_name()
    }
    fn module_name(&self) -> String {
        HostSystemInfo.module_name()
    }
    fn module_version(&self) -> String {
        HostSystemInfo.module_version()
    }
    fn system_version(&self) -> String {
        HostSystemInfo.system_version()
    }
    fn cpu_name(&self) -> String {
        HostSystemInfo.cpu_name()
    }
    fn host_name(&self) -> String {
        HostSystemInfo.host_name()
    }
    fn cpu_flags(&self) -> u32 {
        HostSystemInfo.cpu_flags()
    }
    fn cpu_speed(&self) -> u32 {
        HostSystemInfo.cpu_speed()
    }
    fn screen_mode(&self) -> [u32; 3] {
        HostSystemInfo.screen_mode()
    }
    fn system_memory(&self) -> (u32, u32) {
        // A small or busy host (a CI Windows VM) would make the Graphics Rules pick `$Medium`
        // for cars and sims; report at least what a Mac gives, so every OS selects `$High`.
        const MIN_TOTAL_MB: u32 = 8192;
        const MIN_FREE_MB: u32 = 4096;
        let (total, free) = HostSystemInfo.system_memory();
        (total.max(MIN_TOTAL_MB), free.max(MIN_FREE_MB))
    }
    fn graphic_memory(&self, which: u32) -> u32 {
        // The headless graphics system has no video-memory callback and reports 0, which makes
        // the shipped graphics rules pick the software driver (and "Cars/Sims Low") on some
        // OSes. Report at least 512 MB so every OS selects the same hardware rules.
        const MIN_HEADLESS_VRAM_MB: u32 = 512;
        let reported = HostSystemInfo.graphic_memory(which);
        if reported > 0 {
            return reported;
        }
        let (total, free) = avenue::mac_display::video_memory_info();
        match which {
            0 => free.max(MIN_HEADLESS_VRAM_MB),
            2 => total.max(MIN_HEADLESS_VRAM_MB),
            _ => 0,
        }
    }
    fn driver_info(&self) -> avenue::config_rule_manager::DriverInfo {
        HostSystemInfo.driver_info()
    }
    fn antialiasing_enabled(&self) -> bool {
        HostSystemInfo.antialiasing_enabled()
    }
    fn driver_description(&self) -> String {
        HostSystemInfo.driver_description()
    }
    fn backing_store(&self) -> bool {
        true
    }
}
use av_base::Framework;
use av_iface::CommandParameterSetInterface;
use av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID;
use av_win::headless::{ModalPolicy, ModalWatchdog, VirtualClock};
use avenue::platform::HostSystemInfo;
use framework::string::EngineString;

/// A command's result value, typed by its variant.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some((*i).to_f64_lossy()),
            Value::Float(f) => Some(*f),
            Value::Bool(b) => Some(i64::from(*b).to_f64_lossy()),
            Value::Str(s) => s.parse().ok(),
        }
    }
}

/// `ExecuteCommand`'s status and its output parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct CmdResult {
    pub status: i32,
    pub results: Vec<Value>,
}

impl CmdResult {
    pub fn fail(status: i32) -> CmdResult {
        CmdResult { status, results: vec![] }
    }
}

/// CommandParameterSet's status parameter ID (`av_lib::gz_command::STATUS_PARAMETER_ID`).
const STATUS_PARAMETER_ID: u32 = av_lib::command::STATUS_PARAMETER_ID;

/// Screen size of the kernel (the bin's default window).
pub const W: u32 = 1024;
pub const H: u32 = 768;

/// Network type names, as `PlaceNetwork` reads them: indices 0..8 are the base types; 9..12 are the Rush Hour types.
pub const NETWORK_NAMES: [&str; 13] = [
    "Road",
    "Rail",
    "Highway",
    "Street",
    "Pipe",
    "PowerLine",
    "Avenue",
    "Subway",
    "LightRail",
    "Monorail",
    "OneWayRoad",
    "DirtRoad",
    "GroundHighway",
];

/// The environment variable that turns every skip of a game test into a failure. The merge gate
/// (`tools/sc4kit/gate.py`) sets it: a gate that passed must have run every test it names, and a
/// machine without the game data (or without a fixture) would otherwise pass it with nothing run.
pub const NO_SKIP_ENV: &str = "AVENUE_NO_SKIP";

/// True when [`NO_SKIP_ENV`] is set to anything but empty or `0`: a test that cannot run here must fail.
pub fn skips_fail() -> bool {
    std::env::var(NO_SKIP_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The Steam install's `GameData`, or `AVENUE_GAMEDATA`. None: no game data on this machine, and the
/// caller skips its test. Under [`NO_SKIP_ENV`] there is no such skip: no game data panics here,
/// so every test that asks fails instead of passing with nothing run.
pub fn game_data() -> Option<String> {
    let gd = std::env::var("AVENUE_GAMEDATA")
        .ok()
        .or_else(|| framework::install_dir::default_game_data_dir().map(|p| p.to_string_lossy().into_owned()));
    let found = gd.filter(|gd| Path::new(gd).is_dir());
    assert!(
        found.is_some() || !skips_fail(),
        "no GameData (AVENUE_GAMEDATA or the Steam install) and {NO_SKIP_ENV} is set: the test cannot run, and a skip would pass it"
    );
    found
}

/// Ends a `harness = false` test binary that cannot run here. Prints libtest's lines with each of
/// `tests` reported as ignored (`why` given) and exits 0, so the skip shows in the summary's count;
/// under [`NO_SKIP_ENV`] they are reported as failed and the exit status is 101.
pub fn skip_binary(tests: &[&str], why: &str) -> ! {
    let n = tests.len();
    println!("\nrunning {n} tests");
    let fail = skips_fail();
    for t in tests {
        if fail {
            println!("test {t} ... FAILED (skipped: {why}; {NO_SKIP_ENV} is set)");
        } else {
            println!("test {t} ... ignored, {why}");
        }
    }
    if fail {
        println!("\ntest result: FAILED. 0 passed; {n} failed; 0 ignored; 0 measured; 0 filtered out\n");
        std::process::exit(101)
    }
    println!("\ntest result: ok. 0 passed; 0 failed; {n} ignored; 0 measured; 0 filtered out\n");
    std::process::exit(0)
}

/// Resident size of this process in bytes (`proc_pid_rusage`, `RUSAGE_INFO_V0`).
#[cfg(target_os = "macos")]
pub fn rss_bytes() -> u64 {
    // SAFETY: `rusage_info_v0` is a plain C struct of integers, valid when all-zero.
    let mut info: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    let p = (&raw mut info).cast::<libc::rusage_info_t>();
    // SAFETY: `getpid` has no preconditions.
    let pid = unsafe { libc::getpid() };
    // SAFETY: the buffer is a rusage_info_v0, the flavor asked for, and outlives the call.
    let status = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, p) };
    if status == 0 { info.ri_resident_size } else { 0 }
}

/// Resident size of this process in bytes: the working set (`K32GetProcessMemoryInfo`, Windows).
#[cfg(windows)]
pub fn rss_bytes() -> u64 {
    /// `PROCESS_MEMORY_COUNTERS`; the `usize` fields make it the right size on 32/64-bit and arm64.
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    }
    // SAFETY: the struct is plain integers, valid when all-zero.
    let mut c: ProcessMemoryCounters = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    // SAFETY: the pseudo-handle is always valid and `c` is a correctly sized, writable struct.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok != 0 { c.working_set_size as u64 } else { 0 }
}

/// Resident size of this process in bytes: /proc/self/status VmRSS (Linux); 0 where the
/// platform has neither (the memory guard then never trips).
#[cfg(not(any(target_os = "macos", windows)))]
pub fn rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let l = s.lines().find(|l| l.starts_with("VmRSS:"))?;
            l["VmRSS:".len()..].trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
        .map_or(0, |kb| kb * 1024)
}

pub fn rss_mb() -> u64 {
    rss_bytes() >> 20
}

/// Where the workers' `-UserDir:` directories live (`$TMPDIR/av-test/<pid>`, ~130 MB each once
/// `CopyNewUserRegions` filled it).
pub fn user_dirs_root() -> PathBuf {
    std::env::temp_dir().join("av-test")
}

/// kill(pid, 0): the process exists (or is someone else's).
#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: kill with signal 0 only checks that the process exists.
    (unsafe { libc::kill(pid, 0) }) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// OpenProcess + GetExitCodeProcess: the process exists and has not exited yet (or is owned by
/// another privilege level, which `OpenProcess` reports as access denied).
#[cfg(windows)]
fn process_exists(pid: u32) -> bool {
    use std::ffi::c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const STILL_ACTIVE: u32 = 259;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    // SAFETY: plain Win32 calls; the handle is checked for null and closed exactly once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut exit_code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE
    }
}

/// Without a way to probe processes every worker counts as alive: its user dir stays.
#[cfg(not(any(unix, windows)))]
fn process_exists(_pid: u32) -> bool {
    true
}

/// Removes the user dirs of worker processes that are gone: a worker never tears down (it exits
/// without running the game's destructors), so it cannot remove its own.
pub fn remove_stale_user_dirs() {
    let Ok(rd) = std::fs::read_dir(user_dirs_root()) else { return };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let alive = pid == std::process::id() || process_exists(pid);
        if !alive {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Removes a user dir left by an earlier, dead process that had the same pid (the OS recycles
/// pids quickly across many short-lived workers, and the dir name is the pid), so a new worker
/// never inherits its regions or saves. Only the first call per path in this process wipes; a later
/// boot in the same process keeps what this process wrote. A caller that stages files in the dir
/// before [`Kernel::boot`] calls this first, so the boot keeps them.
pub fn discard_inherited_user_dir(dir: &Path) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let first = SEEN.get_or_init(Default::default).lock().unwrap().insert(dir.to_path_buf());
    if first {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Makes the folder `source` (the value of `AVENUE_TEST_PLUGINS_DIR`) the `Plugins/` of `user_dir`:
/// a symlink on Unix, a copy elsewhere. Does nothing when `source` is unset or empty, or when this
/// process already staged it.
fn stage_plugins(user_dir: &Path, source: Option<&std::ffi::OsStr>) -> Result<(), String> {
    let Some(source) = source.filter(|s| !s.is_empty()) else { return Ok(()) };
    let source = Path::new(source);
    if !source.is_dir() {
        return Err(format!("AVENUE_TEST_PLUGINS_DIR is not a directory: {}", source.display()));
    }
    let target = user_dir.join("Plugins");
    if target.symlink_metadata().is_ok() {
        return Ok(());
    }
    link_or_copy_dir(source, &target).map_err(|e| format!("plugins dir {}: {e}", source.display()))
}

#[cfg(unix)]
fn link_or_copy_dir(source: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source.canonicalize()?, target)
}

#[cfg(not(unix))]
fn link_or_copy_dir(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let to = target.join(entry.file_name());
        if entry.path().is_dir() {
            link_or_copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// Which UI the booted game shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UiMode {
    /// The game's own native UI, as in every scenario and every existing end-to-end test.
    #[default]
    Classic,
    /// The HTML HUD of the named theme (`default`) over the game, driven on every frame with no GPU. Needs the
    /// `blitz-ui` feature: booting without it fails.
    Html(String),
}

impl UiMode {
    /// The mode the environment asks for: `SC4TEST_HTML_UI=<theme>` with the `blitz-ui` feature, classic otherwise.
    #[must_use]
    pub fn from_env() -> UiMode {
        if !cfg!(feature = "blitz-ui") {
            return UiMode::Classic;
        }
        match std::env::var("SC4TEST_HTML_UI") {
            Ok(theme) if !theme.trim().is_empty() && !theme.trim().eq_ignore_ascii_case("classic") => {
                UiMode::Html(theme.trim().to_owned())
            }
            _ => UiMode::Classic,
        }
    }
}

/// Kernel options.
pub struct KernelConfig {
    /// The `-UserDir:` directory (created; its `Regions/` is filled from GameData/Regions on the first boot by the game's own region-copy step).
    pub user_dir: PathBuf,
    /// Virtual milliseconds per frame (and per clock read inside a modal loop).
    pub frame_ms: u32,
    /// Clock reads one modal loop may take before the watchdog fails the case.
    pub max_nested_reads: u64,
    /// The headless wgpu driver (a real Metal device) instead of the null one.
    pub gpu: bool,
    /// The deterministic-mode switch (`framework::clock::set_deterministic`): fixed `time()`/`clock()`, the e2e dylib's `rand()`, and a virtual clock schedule with the takeover after every `LoadCity` and one sim step per frame. On by default; `SC4TEST_WALLCLOCK=1` turns it off.
    pub deterministic: bool,
    /// `NCT_GetWindowMaxSizes` (B0395): the largest window the graphic system may choose. None:
    /// the kernel's 1024x768 (the classic size every scenario runs at).
    pub window_max: Option<(i32, i32)>,
    /// The UI the game shows: classic unless a test asks for an HTML theme (or `SC4TEST_HTML_UI` names one).
    pub ui: UiMode,
}

impl Default for KernelConfig {
    fn default() -> Self {
        KernelConfig {
            // B0330: a fixed-width name, so every worker's paths (the user dir, its regions and
            // saves) have the same length and the game thread's allocations the same sizes; with
            // the bare pid a 4-digit and a 5-digit worker moved every later arena block.
            user_dir: user_dirs_root().join(format!("{:010}", std::process::id())),
            frame_ms: 33,
            max_nested_reads: 200_000,
            gpu: std::env::var_os("SC4TEST_GPU").is_some(),
            deterministic: std::env::var_os("SC4TEST_WALLCLOCK").is_none(),
            window_max: None,
            ui: UiMode::from_env(),
        }
    }
}

thread_local! {
    /// The front end's driver, when the kernel booted with `SC4TEST_FRONT_DRIVER=1` and `SC4TEST_GPU=1`.
    static FRONT_DRIVER: std::cell::RefCell<Option<Rc<graphic::wgpu_driver::FrontDriver>>> =
        const { std::cell::RefCell::new(None) };
}

/// The front end's driver of this thread's kernel (`SC4TEST_GPU=1` with `SC4TEST_FRONT_DRIVER=1`), for tests that
/// run the game's per-frame steps by hand.
#[must_use]
pub fn front_driver() -> Option<Rc<graphic::wgpu_driver::FrontDriver>> {
    FRONT_DRIVER.with(|f| f.borrow().clone())
}

/// The booted game, at the region screen or in a city.
pub struct Kernel {
    pub fw: Rc<Framework>,
    pub app: Rc<avenue::Application>,
    pub wm: Rc<av_win::mgr::WindowManager>,
    pub gs: Rc<av_win::graphic_bind::GGraphicSystem>,
    pub queue: Rc<av_win::platform::WinEventQueue>,
    /// Kept alive: the queue's other end (nobody sends).
    _sender: av_win::platform::CanvasEventSender,
    /// The virtual clock of the deterministic mode; None in the wall-clock mode (B0311), which
    /// runs on the real platform clock as the game does.
    pub clock: Option<Rc<VirtualClock>>,
    frame_ms: u32,
    /// Wall-clock mode: when the last frame started (each frame lasts at least `frame_ms`).
    frame_start: Cell<Option<Instant>>,
    deterministic: bool,
    frame_no: Cell<u64>,
    pub user_dir: PathBuf,
    pub game_data: PathBuf,
    /// Boot wall time (`s_init` to the region screen).
    pub boot_time: Duration,
    /// Whether the HTML HUD is driven on every frame ([`UiMode::Html`]).
    #[cfg_attr(not(feature = "blitz-ui"), allow(dead_code))]
    html_ui: bool,
}

impl Kernel {
    /// Boots once to the region screen. Runs on a big-stack game thread; `AVENUE_GAMEDATA` must be
    /// set before any thread starts (the runner's test main does it).
    pub fn boot(cfg: KernelConfig) -> Result<Kernel, String> {
        // The kernel's own housekeeping runs before the arena. What it allocates depends on the other workers (the stale user dirs it lists), so in the arena it moved every later game object by an amount that changed with the suite's load; and the animation tick manager's buckets, hashed by `address >> 3`, ticked construction occupants in another order.
        let t0 = Instant::now();
        let game_data = PathBuf::from(game_data().ok_or("no GameData (AVENUE_GAMEDATA)")?);
        remove_stale_user_dirs();
        // Deterministic mode: from here on this thread allocates from the arena (arena.rs).
        if cfg.deterministic && !arena::enter_game_thread() {
            return Err("deterministic mode: the allocation arena could not be reserved".into());
        }
        discard_inherited_user_dir(&cfg.user_dir);
        std::fs::create_dir_all(cfg.user_dir.join("Regions")).map_err(|e| format!("user dir: {e}"))?;
        stage_plugins(&cfg.user_dir, std::env::var_os("AVENUE_TEST_PLUGINS_DIR").as_deref())?;
        // B0574: the game's temporary files (a region city's thumbnails while the region loads)
        // go to a folder of this worker, not to the system's, which every process on the machine
        // shares (framework::os::set_temp_folder). Inside the user dir, so its name has the same
        // length in every worker and it goes with the stale user dirs.
        let temp = cfg.user_dir.join("SystemTemp");
        std::fs::create_dir_all(&temp).map_err(|e| format!("temp dir: {e}"))?;
        framework::os::set_temp_folder(Some(temp.to_string_lossy().as_bytes()));
        let ud_str = format!("{}/", cfg.user_dir.display()).replace("//", "/");

        avenue::headless::before_init();
        // Exists only in Avenue (tooling): the kernel reads none of the owner's mods (an empty
        // folder of its own user dir, unless AVENUE_MODS / AVENUE_MODS_SETTINGS name others): with avenue
        // a dependency the boot's own `cfg!(test)` guard is off, and every kernel test ran his
        // enabled mods.
        avenue::mod_boot::isolate(&cfg.user_dir.join("mods"));
        framework::clock::set_deterministic(cfg.deterministic);
        // The wall-clock mode runs on the real platform clock. On the virtual clock, which only moves between frames (and inside the deterministic mode's loads and steps), the first simulator tick after a load never ended: it loops the simulation until its timer reaches maxMillisecondsPerTick, and that timer never moved. In the game the wall clock moves while the loop runs.
        let clock = if cfg.deterministic {
            let c = VirtualClock::new(1000, cfg.frame_ms, cfg.max_nested_reads, ModalPolicy::Budget);
            c.install();
            Some(c)
        } else {
            VirtualClock::uninstall();
            None
        };

        let (queue, sender) = av_win::platform::WinEventQueue::new();
        let fw = Framework::new();
        let app = avenue::Application::new("SimCity 4");
        fw.set_application(app.clone());
        let (wm, gs) = av_win::graphic_bind::setup(W, H).ok_or("Graphic draw system")?;
        queue.wait.set(Duration::ZERO);
        queue.set_canvas_rect(framework::math::Rect::new(0, 0, W.cast_signed(), H.cast_signed()));
        wm.set_canvas(Some(queue.clone()));
        // The UI crawler's OS (crate::ui): synthetic input through the winit translator on the
        // queue's sender, released per pump turn by the event pump below (which is
        // av_win::platform::install_event_pump's plus that release), and its SDL key/mouse state
        // where the game reads GetKeyState / GetAsyncKeyState, as the bin wires it
        // (avenue main.rs: Keyboard, the text edit's SDL hooks, the city scroll control).
        let key_state = ui::install_input(sender.clone(), W, H);
        // The bin's trackpad gestures (avenue main.rs).
        avenue::trackpad::install();
        wm.keyboard().set_key_state_source(Some(Rc::new(key_state.clone())));
        {
            let (m, b) = (key_state.clone(), key_state.clone());
            av_win::controls::text_edit::set_sdl_mod_state_hook(Some(Rc::new(move || m.sdl_mod_state())));
            av_win::controls::text_edit::set_sdl_mouse_state_hook(Some(Rc::new(move || b.sdl_mouse_state())));
        }
        avenue::view_input_control_city_scroll::set_key_state_source(Some(Rc::new(key_state)));
        {
            let q = Rc::downgrade(&queue);
            fw.set_event_pump(move |_fw| {
                ui::on_pump();
                shot_gate::count_pump();
                if let Some(q) = q.upgrade() {
                    q.pump_turn();
                }
                true
            });
        }
        let window_max = cfg.window_max.unwrap_or((W.cast_signed(), H.cast_signed()));
        avenue::platform::set_display(Some(Rc::new(avenue::platform::FixedDisplay {
            current: (W, H, 32),
            window_max,
            natives: vec![(W, H)],
        })));
        // The bin's screen hook (avenue main.rs): Window's screen and the queue at the mode the
        // canvas set (avenue::canvas_mode).
        {
            let (gs, queue) = (gs.clone(), queue.clone());
            avenue::canvas_mode::set_screen_hook(Some(Rc::new(move |w, h, _| {
                avenue::canvas_mode::resize_gzwin_screen(&gs, &queue, w, h);
            })));
        }
        // The driver's video modes: the windowed sizes and the largest window (no full screen
        // display modes: the list the kernel always had at 1024x768).
        let (modes, max) = (Vec::new(), (window_max.0.cast_unsigned(), window_max.1.cast_unsigned()));
        if cfg.gpu && std::env::var_os("SC4TEST_FRONT_DRIVER").is_some() {
            // The front end's driver type (`FrontDriver`), with the retained static scene installed as the game
            // does, so the live-only paths (the endless horizon) can be drawn and shot.
            let d = graphic::wgpu_driver::FrontDriver::new_backend_headless_display_ready(modes, max)
                .ok_or("headless wgpu driver")?;
            avenue::platform::add_gdriver(d.clone());
            avenue::render_3d::set_port_static_scene_driver(Some(d.clone()));
            FRONT_DRIVER.with(|f| *f.borrow_mut() = Some(d.clone()));
            let (gs2, d2) = (gs.clone(), d.clone());
            avenue::platform::set_compose_3d(Some(Rc::new(move |area| {
                avenue::platform::compose_driver_frame(&gs2, &d, area);
            })));
            let gs3 = gs.clone();
            av_win::draw_support::set_compose_window_3d(Some(Rc::new(move |area| {
                avenue::platform::compose_driver_window(&gs3, &d2, area);
            })));
        } else if cfg.gpu {
            let d = graphic::wgpu_driver::WgpuDriver::new_headless_display_ready(modes, max)
                .ok_or("headless wgpu driver")?;
            avenue::platform::add_gdriver(d.clone());
            // The 3D frame under the GUI, as the bin wires it (platform::set_compose_3d), so the
            // software screen `sc4test.shot` captures holds what the window would show.
            let (gs2, d2) = (gs.clone(), d.clone());
            avenue::platform::set_compose_3d(Some(Rc::new(move |area| {
                avenue::platform::compose_driver_frame(&gs2, &d, area);
            })));
            // The 3D a window draws in its paint (the advisor heads), over the GUI, as the bin wires it.
            let gs3 = gs.clone();
            av_win::draw_support::set_compose_window_3d(Some(Rc::new(move |area| {
                avenue::platform::compose_driver_window(&gs3, &d2, area);
            })));
        } else {
            let d = graphic::wgpu_driver::NullDriver::new_null_display_ready(modes, max);
            // sc4test.draws(): the mayor soak checks that city frames reach the sink.
            mayor::set_null_driver(Some(d.clone()));
            avenue::platform::add_gdriver(d);
        }

        // Test kernels behave like a real machine with a backing store: the renderer's framebuffer is
        // not created headless, and a missing one would make the shipped rules force software mode.
        if !avenue::config_rule_manager::has_config_system_info() {
            avenue::config_rule_manager::set_config_system_info(Some(Rc::new(KernelSystemInfo)));
        }
        let args = vec!["SimCity 4".to_string(), "-w".to_string(), format!("-UserDir:{ud_str}")];
        if !fw.s_init(&args, false) {
            return Err(format!("sInit failed; not ported: {:?}", avenue::not_ported::reported()));
        }
        // A shot released before `QuitCity` is written from the screen as last painted.
        {
            let gs = gs.clone();
            shot_gate::set_writer(Some(Rc::new(move |path: &Path| {
                let (w, h) = gs.physical_size();
                if let Err(e) = lua::write_png(path, w, h, &gs.screen_rgba()) {
                    eprintln!("av-test: shot {e}");
                }
            })));
        }
        // Drain `sc4test.shot` on every framework tick (priority 0, like `PresentTick` in avenue) so
        // screenshots requested while a modal dialog is open (`ModalMessageLoop` -> `fw.on_idle()`)
        // are written right after WindowManager paints the dialog instead of waiting for the modal to close.
        {
            struct ShotTick(Rc<av_win::graphic_bind::GGraphicSystem>);
            impl av_base::Service for ShotTick {
                fn service_id(&self) -> u32 {
                    0x0DE0_0003
                }
                fn set_service_id(&self, _id: u32) {}
                fn service_priority(&self) -> i32 {
                    0
                }
                fn service_tick_priority(&self) -> i32 {
                    0
                }
                fn is_service_running(&self) -> bool {
                    true
                }
                fn set_service_running(&self, _running: bool) {}
                fn init(&self) -> bool {
                    true
                }
                fn shutdown(&self) -> bool {
                    true
                }
                fn on_tick(&self, _total_idle_frames: u32) -> bool {
                    for path in shot_gate::due() {
                        let (w, h) = self.0.physical_size();
                        if let Err(e) = lua::write_png(&path, w, h, &self.0.screen_rgba()) {
                            eprintln!("av-test: shot {e}");
                        }
                    }
                    true
                }
                fn on_idle(&self, _total_idle_frames: u32) -> bool {
                    true
                }
            }
            fw.add_to_tick(Rc::new(ShotTick(gs.clone())));
        }
        if let UiMode::Html(theme) = &cfg.ui {
            #[cfg(feature = "blitz-ui")]
            {
                // Before the first frame: the HUD is opt-in, and a deterministic run only shows it when forced.
                avenue::ui_bridge::select(theme);
                avenue::ui_bridge::force(theme);
                avenue::ui_bridge::gate_classic_ui();
            }
            #[cfg(not(feature = "blitz-ui"))]
            return Err(format!("UiMode::Html({theme:?}) needs the `blitz-ui` feature"));
        }
        let mut k = Kernel {
            fw,
            app,
            wm,
            gs,
            queue,
            _sender: sender,
            clock,
            frame_ms: cfg.frame_ms,
            frame_start: Cell::new(None),
            deterministic: cfg.deterministic,
            frame_no: Cell::new(0),
            user_dir: cfg.user_dir,
            game_data,
            boot_time: Duration::ZERO,
            html_ui: cfg.ui != UiMode::Classic,
        };
        // Splash: its 3000 ms timer runs on the virtual clock.
        if !k.frames_until(400, |k| k.on_region_screen() && k.app.get_app_state() == 1) {
            return Err(format!("no region screen after 400 frames (app state {})", k.app.get_app_state()));
        }
        if k.deterministic {
            k.settle_region_radio();
        }
        // Turns modal popup dialogs off, as an automation switch.
        avenue::headless::disable_popups(&k.app);
        // SC4TEST_TRACE_READS=<file>: the per-step trace (av_e2e.c SC4E2E_TRACE), one `T` line
        // appended right before each sim step (`step_trace`).
        if let Some(path) = std::env::var_os("SC4TEST_TRACE_READS") {
            step_trace::install(path.into());
        }
        k.boot_time = t0.elapsed();
        Ok(k)
    }

    /// One turn of the framework's run loop: pump, then `OnIdle`; then the virtual clock moves one frame and no modal window may be left open.
    /// In deterministic mode with a taken-over city (`av_ui::simulator::e2e`) the frame is instead the e2e dylib's `S_DRIVE` frame: the clock does not move by `frame_ms`; the only step is the one the framework's `OnIdle` -> `OnTick` makes (the simulator's init puts its tick on the tick list, and its `OnTick` is the dylib's step, which moves the clock kStepMs). The kernel makes no step of its own: the dylib steps only inside the simulator's `OnTick`.
    /// In the frame a script loads a city (from the Lua script server's `OnTick`), the simulator joins the tick list during the framework's `OnTick`, which ticks a copy of the list taken before the first service runs, so it is first ticked in the next frame (a reference run is at sim=29 after `LoadCity ""` and 30 frames).
    pub fn frame(&self) {
        use av_ui::simulator::e2e;
        if self.fw.pump_events() {
            self.fw.on_idle();
        }
        if self.deterministic && e2e::driving() && ctx().try_city().is_none() {
            e2e::city_closed();
        }
        if let Some(clock) = &self.clock
            && !(self.deterministic && e2e::driving())
        {
            clock.advance(self.frame_ms);
        }
        self.pace_wall_frame();
        let n = self.frame_no.get() + 1;
        self.frame_no.set(n);
        ModalWatchdog::check(n);
        for path in shot_gate::due() {
            // sc4test.shot: the screen this frame drew (the GUI with the 3D frame composed under
            // it when the wgpu driver is in, SC4TEST_GPU=1; the null driver leaves the 3D black).
            let (w, h) = self.gs.physical_size();
            if let Err(e) = lua::write_png(&path, w, h, &self.gs.screen_rgba()) {
                eprintln!("av-test: shot {e}");
            }
        }
        #[cfg(feature = "blitz-ui")]
        if self.html_ui {
            avenue::ui_bridge::frame_without_compositor(1, self.frame_ms.to_f32_lossy() / 1000.0);
        }
        crate::pcm::after_frame(self.frame_ms);
    }

    /// Deterministic mode, at boot: frames on the region screen until the radio plays its first
    /// song, at most the radio's gap between songs plus two seconds.
    /// The reference harness keeps the real clock until its first city load, and it always spends
    /// longer than that gap (4 s) on the region screen first. So its region station, silent when
    /// armed, makes its first pick there: one `rand()` draw, before any city loads. On the virtual
    /// clock the kernel would reach its first load before the gap ran out, and every draw of the
    /// load (the weather's temperature iterator start among them) would come one place earlier.
    /// A radio that cannot play (off, volume 0, no station) settles at once.
    fn settle_region_radio(&self) {
        let radio_settled = |_: &Kernel| {
            avenue::app::sound::engine().and_then(|e| e.radio.clone()).is_none_or(|r| {
                !r.is_on() || r.get_volume() == 0 || r.get_current_station_call_sign().is_none() || r.is_playing()
            })
        };
        let max = (sound::radio::RADIO_GAP_MS + 2000) / self.frame_ms.max(1);
        self.frames_until(max, radio_settled);
    }

    /// Wall-clock mode (B0311): a frame lasts at least `frame_ms` of real time (the remainder is
    /// slept), so the kernel's frame budgets (the splash's 3000 ms timer within 400 frames) mean
    /// the same time as on the virtual clock, about 30 frames per second. This pacing exists only
    /// in Avenue; nothing in the deterministic mode.
    fn pace_wall_frame(&self) {
        if self.clock.is_some() {
            return;
        }
        if let Some(start) = self.frame_start.get() {
            let want = Duration::from_millis(u64::from(self.frame_ms));
            let spent = start.elapsed();
            if spent < want {
                std::thread::sleep(want.checked_sub(spent).unwrap());
            }
        }
        self.frame_start.set(Some(Instant::now()));
    }

    pub fn frames(&self, n: u32) {
        for _ in 0..n {
            self.frame();
        }
    }

    /// Frames until `done` (checked before each), at most `max`. True when `done` held.
    pub fn frames_until(&self, max: u32, mut done: impl FnMut(&Kernel) -> bool) -> bool {
        for _ in 0..max {
            if done(self) {
                return true;
            }
            self.frame();
        }
        done(self)
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_no.get()
    }

    /// Pauses the simulator if it runs. `SimSpeedPause` is a toggle: it pauses when not `IsPaused`, otherwise resumes. Sending it to a city already paused (`base_city` in scenarios/lua/family.lua pauses on entry) resumes it, so the kernel's own "paused" steps check `IsPaused` first.
    pub fn pause(&self) {
        if ctx().try_simulator().is_some_and(|s| !s.is_paused()) {
            self.exec("SimSpeedPause");
        }
    }

    /// Runs a command line with an output parameter set, the same entry point the cheat box uses. `status` is the call's return value (the output's status parameter, 2 without a command); `results` holds the other output parameters in ID order.
    pub fn exec(&self, line: &str) -> CmdResult {
        let Some(cs) = ctx().try_command_server() else {
            return CmdResult::fail(2);
        };
        let out = cs.create_command_parameter_set();
        let code = cs.execute_command(line, line.len().trunc::<u32>(), Some(&out));
        CmdResult { status: code, results: read_output(&*out) }
    }

    /// The city's total funds, read through the city's budget simulator; this is what `sc4test.funds()` answers (src/lua.rs `l_funds`). None without a city.
    pub fn funds(&self) -> Option<i64> {
        ctx().try_city().and_then(|c| c.get_budget_simulator()).map(|b| b.get_total_funds())
    }

    pub fn on_region_screen(&self) -> bool {
        self.app
            .get_win_app()
            .and_then(|w| w.current_screen.borrow().clone())
            .is_some_and(|s| s.get_id() == REGION_SCREEN_WINDOW_ID)
    }

    /// The active region's name, read through the app's nation; this is what `LoadRegion` matches. None without a nation or an active region.
    pub fn region_name(&self) -> Option<String> {
        let region = av_iface::ApplicationInterface::get_nation(&*self.app)?.get_active_region()?;
        Some(region.get_name().as_str().to_string())
    }

    /// A city is open and its 3D view is up.
    pub fn in_city(&self) -> bool {
        ctx().try_view3d().is_some() && !self.on_region_screen()
    }

    /// Runs the `LoadRegion <name>` command, matching by region name, then steps frames until the new region screen is up.
    pub fn load_region(&self, name: &str) -> Result<(), String> {
        let r = self.exec(&format!("LoadRegion \"{name}\""));
        if r.status != 0 {
            return Err(format!("LoadRegion {name}: status {}", r.status));
        }
        self.frames(3);
        // The screen of the NEW region, not the one still up: LoadRegion only calls SetActiveRegion and RequestGoToRegionView(false), and the app rebuilds the screen on a later frame (its Init copies the active region index into region_index). A second LoadRegion before that compares against the old screen's region_index and, for the region that was active before, does nothing.
        if !self.frames_until(200, Kernel::region_screen_shows_active_region) {
            return Err(format!("LoadRegion {name}: no region screen"));
        }
        self.frames(5);
        Ok(())
    }

    /// The region screen is up and its `region_index` is the nation's active region.
    fn region_screen_shows_active_region(&self) -> bool {
        let Some(screen) = self.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()) else {
            return false;
        };
        let Some(rs) = av_ui::win_region_screen::WinRegionScreen::concrete(&screen) else {
            return false;
        };
        av_iface::ApplicationInterface::get_nation(&*self.app)
            .is_some_and(|n| n.get_active_region_index() == rs.region_index())
    }

    /// What the `LoadCity <name> <size> [empty]` command runs: `LaunchCity` on the region screen. Called directly because the command's last step, writing the city name into the result set (`set_parameter_string`), is still a `todo!`; the scenario `regress/load_city_command.scn` covers the command itself. Returns the city name `LaunchCity` gave.
    pub fn launch_city(&self, name: &str, size: u32, empty: bool) -> Result<String, String> {
        let screen =
            self.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).ok_or("no current screen")?;
        let rs = av_ui::win_region_screen::WinRegionScreen::concrete(&screen).ok_or("not at the region screen")?;
        let mut out = EngineString::new();
        if !rs.launch_city(&EngineString::from_str(name), size, &mut out, empty) {
            return Err(format!(
                "LaunchCity {name:?} size {size}: false (no founded city of that name in the region?)"
            ));
        }
        Ok(out.as_str().to_string())
    }

    /// `LaunchCity` of the founded city whose `GetCityName` is `name` (see [`Kernel::launch_city`]),
    /// then frames until the city view is up. Returns the load time.
    pub fn load_city(&self, name: &str) -> Result<Duration, String> {
        let t = Instant::now();
        self.launch_city(name, 3, false)?;
        if !self.frames_until(300, Kernel::in_city) {
            return Err(format!("LoadCity {name}: no city view after 300 frames"));
        }
        Ok(t.elapsed())
    }

    /// `QuitCity 1` (`View3DWin` 0x6a935e39: RequestGoToRegionView(!1), no save dialog), then
    /// frames until the region screen is back.
    pub fn quit_city(&self) -> Result<(), String> {
        let r = self.exec("QuitCity 1");
        if r.status != 0 {
            return Err(format!("QuitCity: status {}", r.status));
        }
        if !self.frames_until(300, |k| k.on_region_screen() && ctx().try_view3d().is_none()) {
            return Err("QuitCity: no region screen after 300 frames".into());
        }
        self.frames(5);
        Ok(())
    }

    /// The current city's `GetCityName`.
    pub fn city_name(&self) -> Option<String> {
        let city = ctx().try_city()?;
        let mut s = EngineString::new();
        city.get_city_name(&mut s);
        Some(s.as_str().to_string())
    }

    /// The save file path of the current city.
    pub fn city_save_path(&self) -> Option<PathBuf> {
        let city = ctx().try_city()?;
        let mut s = EngineString::new();
        city.get_city_save_file_path(&mut s);
        (!s.as_str().is_empty()).then(|| PathBuf::from(s.as_str()))
    }

    /// Saves the current city to its own file, through the app's save-with-name routine.
    pub fn save_city(&self) -> Result<PathBuf, String> {
        let p = self.save_city_now()?;
        self.frames(2);
        Ok(p)
    }

    /// [`Kernel::save_city`] without the frames after it: two of these in a row see the same
    /// city (no frame runs the clocks, advisors and animations between them).
    pub fn save_city_now(&self) -> Result<PathBuf, String> {
        let path = self.city_save_path().ok_or("the city has no save file path")?;
        let p = EngineString::from_str(&path.to_string_lossy());
        if !self.app.save_city_with_name(&p, false) {
            return Err(format!("SaveCityWithName {} failed", path.display()));
        }
        // The save routine writes to the path built from the city's name and serial, not the path it was given (it removes a differing one): the file is "City - <name>.sc4" next to the old one when the city's save path did not follow.
        let mut written = self.city_save_path().unwrap_or(path.clone());
        if !written.exists()
            && let (Some(n), Some(dir)) = (self.city_name(), path.parent())
        {
            written = dir.join(format!("City - {n}.sc4"));
        }
        if !written.exists() {
            return Err(format!(
                "the save of {} left no file at the city's path {}",
                path.display(),
                written.display()
            ));
        }
        Ok(written)
    }
}

/// The state of libc++'s process-wide `random_shuffle` engine (`std::__rs_default`'s `static
/// mt19937`, `framework::libcxx`), which outlives every city as in the original.
pub fn shuffle_engine_state() -> framework::libcxx::Mt19937 {
    framework::libcxx::rs_default_state()
}

/// Puts back a state of [`shuffle_engine_state`].
pub fn restore_shuffle_engine(state: &framework::libcxx::Mt19937) {
    framework::libcxx::rs_default_restore(state);
}

/// The output set's values: status (ID 0x2b999d2b) apart, every other parameter in
/// GetFirstParameterID/GetNextParameterID order, typed by the variant's `GetType`.
fn read_output(out: &dyn CommandParameterSetInterface) -> Vec<Value> {
    let mut vals = Vec::new();
    let mut id = out.get_first_parameter_id();
    while id != u32::MAX {
        if id != STATUS_PARAMETER_ID
            && let Some(v) = out.get_parameter(id)
        {
            let mut s = EngineString::new();
            v.get_val_string(&mut s);
            let text = s.as_str().trim().to_string();
            vals.push(match v.get_type().trunc::<u16>() {
                1 => Value::Bool(v.get_val_bool_2()),
                2..=9 => text.parse().map(Value::Int).unwrap_or(Value::Str(text)),
                10 | 11 => Value::Float(v.get_val_float64_2()),
                _ => Value::Str(text),
            });
        }
        id = out.get_next_parameter_id(id);
    }
    vals
}

/// The kernel as the Lua runner's host: one boot, then each scenario through the script server.
pub struct KernelHost {
    pub k: Kernel,
    server: Rc<std::cell::RefCell<script::lua::LuaScriptServer>>,
    /// The script started by the last `start`.
    script: Option<i32>,
    /// Where the first reset left the worker (a fresh worker's start): the active region and the
    /// shuffle engine's state. Later resets go back to both (B0285).
    start: Option<(String, framework::libcxx::Mt19937)>,
}

impl KernelHost {
    /// Boots the kernel (boot time and RSS to stderr) and installs the `sc4test` table.
    pub fn boot() -> Result<KernelHost, String> {
        let k = Kernel::boot(KernelConfig::default())?;
        eprintln!(
            "av-test: boot {:.2}s, RSS {} MB, user dir {}",
            k.boot_time.as_secs_f64(),
            rss_mb(),
            k.user_dir.display()
        );
        let server = lua::script_server().ok_or("no cGZLuaScriptServer")?;
        Ok(KernelHost { k, server, script: None, start: None })
    }

    fn running(&self) -> bool {
        self.script.is_some_and(|id| self.server.borrow().script_ids().contains(&id))
    }
}

impl runner::Host for KernelHost {
    /// Kills a script left over, leaves the city (paused, `QuitCity 1`), and returns to the region screen; then restores the state a fresh worker starts with: the boot region (`LoadRegion`, when a case left another one active; the game keeps the active region from city to city, and a new city founded on London starts a day later than one on the boot region) and the shuffle engine's state after the first reset (libc++'s `__rs_default`, one per process, drawn by every city's simulation). The first reset records both.
    /// Harness divergence: the game never restores either; the worker does so that a case's result does not depend on the cases the same worker ran before it. See `tests/contract_city_reload.rs`.
    fn reset(&mut self) -> Result<(), String> {
        // The host is at its final place (the worker's game thread) by the first reset.
        lua::install(&self.k, &self.k.user_dir.join("dumps"))?;
        let _ = lua::take_exit();
        if let Some(id) = self.script.take() {
            self.server.borrow_mut().kill_script(id);
        }
        if self.k.in_city() {
            self.k.pause();
            self.k.quit_city()?;
        }
        if !self.k.on_region_screen() {
            return Err("not back at the region screen".into());
        }
        match &self.start {
            None => {
                let region = self.k.region_name().ok_or("no active region")?;
                self.start = Some((region, shuffle_engine_state()));
            }
            Some((region, engine)) => {
                if self.k.region_name().as_deref() != Some(region.as_str()) {
                    self.k.load_region(region)?;
                }
                restore_shuffle_engine(engine);
            }
        }
        Ok(())
    }

    /// What the `-LuaScript:` handling does with one switch: looks up the script by name with `FindTestScript`, then runs it through the script server's RunScriptFile(path, args). The script then runs as a coroutine resumed once per framework tick.
    fn start(&mut self, path: &Path, args: &str) -> Result<(), String> {
        let mut name = path.display().to_string();
        self.k.app.find_test_script(&mut name);
        if !Path::new(&name).is_file() {
            return Err(format!("FindTestScript: no file {name}"));
        }
        let before = self.server.borrow().script_ids();
        let id = self.server.borrow_mut().run_script_file(&name, args);
        trace::script_started(id);
        if id <= 0 || before.contains(&id) || !self.server.borrow().script_ids().contains(&id) {
            return Err(format!("RunScriptFile {name}: {id} (a syntax error?)"));
        }
        self.script = Some(id);
        Ok(())
    }

    /// The step trace of the next run (`trace`, the port side of tools/sc4diff.py): `avenue` and
    /// `sc4test` wrapped, the numbered dumps into `dir` from 1, `dir/steps.txt` open.
    ///
    /// K8's deterministic mode (the dylib's clock, RNG reseed and takeover schedule) is already
    /// on from boot (`Kernel::boot`); here it gives the trace its schedule position through
    /// `trace::set_timing` (`trace::e2e_timing`: the steps since the takeover), before the
    /// script starts. With `SC4TEST_WALLCLOCK=1` the default timing (`sim=-`) stays.
    fn begin_trace(&mut self, dir: &Path) -> Result<(), String> {
        lua::install_trace()?;
        lua::set_dump_dir(dir);
        census::reset();
        if self.k.deterministic {
            trace::set_timing(Some(Box::new(trace::e2e_timing)));
        }
        trace::begin(dir).map_err(|e| format!("{}: {e}", dir.display()))
    }

    fn end_trace(&mut self) {
        trace::set_timing(None);
        trace::end();
        lua::set_dump_dir(&self.k.user_dir.join("dumps"));
    }

    /// One frame; a script that called `os.exit` is killed (it would end the worker).
    fn step(&mut self) -> bool {
        self.k.frame();
        if lua::take_exit().is_some() {
            if let Some(id) = self.script.take() {
                self.server.borrow_mut().kill_script(id);
            }
            return false;
        }
        self.running()
    }
}

#[cfg(test)]
mod system_info_tests {
    use super::*;
    use avenue::config_rule_manager::ConfigSystemInfo;

    #[test]
    fn headless_system_info_selects_hardware_rules() {
        assert!(KernelSystemInfo.backing_store());
        assert!(KernelSystemInfo.graphic_memory(2) >= 512);
        assert!(KernelSystemInfo.graphic_memory(0) >= 512);
        assert_eq!(KernelSystemInfo.driver_info().hardware_driver, 1);
    }

    #[test]
    fn headless_memory_is_high_class_on_every_host() {
        let (total, free) = KernelSystemInfo.system_memory();
        assert!(total >= 8192 && free >= 4096, "{total}/{free}");
    }

    #[test]
    fn rss_is_measured() {
        assert!(rss_mb() > 0, "rss_mb() must be real on every OS (the soak leak check relies on it)");
    }
}

#[cfg(test)]
mod user_dir_tests {
    use super::*;

    #[cfg(any(unix, windows))]
    #[test]
    fn process_exists_tells_live_from_dead() {
        assert!(process_exists(std::process::id()));
        assert!(!process_exists(u32::MAX - 3));
    }

    #[test]
    fn recycled_pid_dir_is_not_inherited() {
        let dir = std::env::temp_dir().join(format!("av-test-pidreuse-{}", std::process::id()));
        let stale = dir.join("Regions/Timbuktu/City - FixBasic.sc4");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"stale").unwrap();
        discard_inherited_user_dir(&dir);
        assert!(!stale.exists(), "a dead process's file survived into the new worker dir");
        // A second boot in the same process keeps what this process wrote.
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"mine").unwrap();
        discard_inherited_user_dir(&dir);
        assert!(stale.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_plugins_dir_is_staged_and_survives_cleanup() {
        let root = std::env::temp_dir().join(format!("av-test-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("source");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        std::fs::write(source.join("a.dat"), b"a").unwrap();
        std::fs::write(source.join("sub/b.dat"), b"b").unwrap();
        let user = root.join("user");
        std::fs::create_dir_all(&user).unwrap();

        stage_plugins(&user, None).unwrap();
        stage_plugins(&user, Some(std::ffi::OsStr::new(""))).unwrap();
        assert!(!user.join("Plugins").exists());
        assert!(stage_plugins(&user, Some(root.join("missing").as_os_str())).is_err());

        stage_plugins(&user, Some(source.as_os_str())).unwrap();
        // A second boot in the same process finds the folder already there.
        stage_plugins(&user, Some(source.as_os_str())).unwrap();
        assert_eq!(std::fs::read(user.join("Plugins/a.dat")).unwrap(), b"a");
        assert_eq!(std::fs::read(user.join("Plugins/sub/b.dat")).unwrap(), b"b");

        discard_inherited_user_dir(&user);
        assert!(!user.exists());
        assert_eq!(std::fs::read(source.join("a.dat")).unwrap(), b"a");
        assert_eq!(std::fs::read(source.join("sub/b.dat")).unwrap(), b"b");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn default_user_dir_name_is_fixed_width_pid() {
        let name = KernelConfig::default().user_dir.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(name.len(), 10);
        assert_eq!(name.parse::<i32>().unwrap(), std::process::id().cast_signed());
    }
}
