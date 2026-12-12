//! The performance gate of the official WASM pack on the largest real city the game data holds (Big City Tutorial,
//! Timbuktu, 4.7 MB; Kensington when a data set lacks it). Never a player's own save: the file is copied from the
//! game's `GameData/Regions` into the test's temporary user dir.
//!
//! Method (docs/WASM-MODDING-PLAN.md, "Compatibility, performance and release gates"): five paired trials, each a
//! vanilla run and a run with the official pack, interleaved (vanilla 1, pack 1, vanilla 2, ...), every run in a fresh
//! child process with its own isolated mods and settings folders under the temp dir. Each run loads the city, restarts
//! the mod host in play timing (the game's own boot is deterministic here, where two packages skip themselves; the
//! vanilla run restarts an empty host the same way), runs `WARMUP_DAYS` unmeasured and then `MEASURED_DAYS` sim days
//! at the fastest speed with drawing off, and records:
//! - the sim step: wall time from the start of one simulator step to the start of the next, taken on the game thread
//!   (the test kernel runs one step per frame, so this is the step plus the rest of its headless frame);
//! - the frame: wall time of each `Game::frames(1)` call;
//! - the mods' share: time and calls of the hook sites per frame (`av_mods::site::set_timing`);
//! - guest calls, cuts, overruns, late ticks and jobs, bytes into and out of guests, steps over `STALL_MS`, peak
//!   resident memory, mod host startup and city load time.
//!
//! The gate: every sample valid (a failed correctness assertion invalidates the sample and blocks the gate), zero cuts,
//! no guest call in a vanilla run, guest calls in every pack run, and the pooled p95 sim step of the pack runs at most
//! 5% above the pooled vanilla p95. Every result is kept: each child writes its sample to
//! `target/av-e2e/artifacts/<test>/<variant>.txt`, and the parent writes them all with the per-trial summary to
//! `target/av-e2e/perf/mods_perf_big_city.json` and prints the summary before the verdict.
//!
//! The archives come from the folder `AVENUE_OFFICIAL_WASM_DIST` names (`official_wasm_public_e2e.rs`); unnamed, the
//! test skips (fails under `AVENUE_NO_SKIP`). Run it in release, one game at a time:
//! `AVENUE_OFFICIAL_WASM_DIST=<dist> SC4E2E_SLOTS=1 cargo test --release -p av-e2e --test it mods_perf_e2e -- --nocapture`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use av_e2e::{Game, child};
use av_mods::{ChoiceStore, Choices, LoadOptions, ModId, ModPaths, ModStatus, Mods, Package, RunState, Timing};
use serde_json::{Value, json};

use crate::official_wasm_public_e2e::{DIST_ENV, dist_holding};

/// The official pack: the four public packages and the network prototype that requires the community fixes.
const PACK: [&str; 5] = ["autosave", "community_fixes", "giant_city", "nam", "visual_clarity"];
/// Paired trials.
const TRIALS: usize = 5;
/// The runs in the order they start: each trial's vanilla run right before its pack run.
const VARIANTS: [&str; 2 * TRIALS] =
    ["vanilla-1", "pack-1", "vanilla-2", "pack-2", "vanilla-3", "pack-3", "vanilla-4", "pack-4", "vanilla-5", "pack-5"];
/// Sim days run before the measurement (caches, first month-end work of a freshly loaded city).
const WARMUP_DAYS: i64 = 10;
/// Sim days measured per run.
const MEASURED_DAYS: i64 = 90;
/// Frames one run may take per sim day before it counts as a stuck clock (`time.rs` uses the same bound).
const MAX_FRAMES_PER_DAY: i64 = 40;
/// The budget: the pack's pooled p95 sim step over the vanilla one.
const P95_BUDGET: f64 = 1.05;
/// A sim step longer than this counts as a stall in the report (not gated).
const STALL_MS: f64 = 50.0;
/// A folder of `<id>.toml` mod settings copied into a pack run's settings (a diagnostic run with settings other than
/// the defaults; the report names it). Unset, the pack runs as installed.
const SETTINGS_ENV: &str = "AVENUE_PERF_MOD_SETTINGS";
/// The cities tried, largest first: (region, file in `GameData/Regions/<region>`, city name).
const CITIES: [(&str, &str, &str); 2] = [
    ("Timbuktu", "City - Big City Tutorial.sc4", "Big City Tutorial"),
    ("London", "City - Kensington.sc4", "Kensington"),
];

/// Which side of a trial a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Vanilla,
    Pack,
}

impl Side {
    fn of(variant: &str) -> Side {
        if variant.starts_with("pack") { Side::Pack } else { Side::Vanilla }
    }

    fn name(self) -> &'static str {
        match self {
            Side::Vanilla => "vanilla",
            Side::Pack => "pack",
        }
    }
}

/// What one run measured. `invalid` holds the first failed correctness assertion: the timing is then not used.
#[derive(Clone, Debug, Default, PartialEq)]
struct Sample {
    variant: String,
    invalid: Option<String>,
    city: String,
    steps_ns: Vec<u64>,
    frames_ns: Vec<u64>,
    mods_ns: Vec<u64>,
    site_calls: u64,
    guest_calls: u64,
    cuts: u64,
    overruns: u64,
    late_ticks: u64,
    late_jobs: u64,
    bytes_in: u64,
    bytes_out: u64,
    peak_rss: u64,
    startup_ms: f64,
    load_ms: f64,
    days: i64,
    wall_ms: f64,
    population: i64,
    mods: Vec<String>,
}

impl Sample {
    fn side(&self) -> Side {
        Side::of(&self.variant)
    }

    fn to_json(&self) -> Value {
        json!({
            "variant": self.variant,
            "invalid": self.invalid,
            "city": self.city,
            "steps_ns": self.steps_ns,
            "frames_ns": self.frames_ns,
            "mods_ns": self.mods_ns,
            "site_calls": self.site_calls,
            "guest_calls": self.guest_calls,
            "cuts": self.cuts,
            "overruns": self.overruns,
            "late_ticks": self.late_ticks,
            "late_jobs": self.late_jobs,
            "bytes_in": self.bytes_in,
            "bytes_out": self.bytes_out,
            "peak_rss": self.peak_rss,
            "startup_ms": self.startup_ms,
            "load_ms": self.load_ms,
            "days": self.days,
            "wall_ms": self.wall_ms,
            "population": self.population,
            "mods": self.mods,
        })
    }

    fn from_json(v: &Value) -> Result<Sample, String> {
        let u = |k: &str| v[k].as_u64().ok_or_else(|| format!("sample field {k} is not a number: {}", v[k]));
        let i = |k: &str| v[k].as_i64().ok_or_else(|| format!("sample field {k} is not a number: {}", v[k]));
        let f = |k: &str| v[k].as_f64().ok_or_else(|| format!("sample field {k} is not a number: {}", v[k]));
        let list = |k: &str| -> Result<Vec<u64>, String> {
            v[k].as_array()
                .ok_or_else(|| format!("sample field {k} is not a list"))?
                .iter()
                .map(|x| x.as_u64().ok_or_else(|| format!("{k} holds {x}")))
                .collect()
        };
        let text = |k: &str| v[k].as_str().map(str::to_owned).ok_or_else(|| format!("sample field {k} is not text"));
        Ok(Sample {
            variant: text("variant")?,
            invalid: v["invalid"].as_str().map(str::to_owned),
            city: text("city")?,
            steps_ns: list("steps_ns")?,
            frames_ns: list("frames_ns")?,
            mods_ns: list("mods_ns")?,
            site_calls: u("site_calls")?,
            guest_calls: u("guest_calls")?,
            cuts: u("cuts")?,
            overruns: u("overruns")?,
            late_ticks: u("late_ticks")?,
            late_jobs: u("late_jobs")?,
            bytes_in: u("bytes_in")?,
            bytes_out: u("bytes_out")?,
            peak_rss: u("peak_rss")?,
            startup_ms: f("startup_ms")?,
            load_ms: f("load_ms")?,
            days: i("days")?,
            wall_ms: f("wall_ms")?,
            population: i("population")?,
            mods: v["mods"]
                .as_array()
                .ok_or("sample field mods is not a list")?
                .iter()
                .map(|x| x.as_str().map(str::to_owned).ok_or_else(|| format!("mods holds {x}")))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The nearest-rank `p`th percentile (`p` in percent) of `values` (0 for none), in the values' unit.
fn percentile(values: &[u64], p: usize) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (p * sorted.len()).div_ceil(100);
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn ms(ns: u64) -> f64 {
    std::time::Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// `a / b` of two counts (`b` at least 1).
fn ratio(a: u64, b: u64) -> f64 {
    ms(a) / ms(b.max(1))
}

/// A count as a float, saturated at `u32::MAX`.
fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// `p50/p95/p99` of nanosecond values, in milliseconds.
fn spread(values: &[u64]) -> String {
    format!("{:.3}/{:.3}/{:.3}", ms(percentile(values, 50)), ms(percentile(values, 95)), ms(percentile(values, 99)))
}

/// One report line per sample.
fn sample_line(s: &Sample) -> String {
    let mods_per_frame = ms(s.mods_ns.iter().sum::<u64>()) / count(s.frames_ns.len().max(1));
    let stalls = s.steps_ns.iter().filter(|&&ns| ms(ns) > STALL_MS).count();
    format!(
        "{:<10} step p50/p95/p99 {} ms | frame {} ms | mods {:.4} ms/frame, {} site calls, {} guest calls, {} B in, \
         {} B out | cuts {} overruns {} late ticks {} late jobs {} | stalls>{STALL_MS}ms {} | steps {} frames {} days {} \
         | peak RSS {} MB | startup {:.1} ms | load {:.0} ms | wall {:.0} ms | pop {} | {}",
        s.variant,
        spread(&s.steps_ns),
        spread(&s.frames_ns),
        mods_per_frame,
        s.site_calls,
        s.guest_calls,
        s.bytes_in,
        s.bytes_out,
        s.cuts,
        s.overruns,
        s.late_ticks,
        s.late_jobs,
        stalls,
        s.steps_ns.len(),
        s.frames_ns.len(),
        s.days,
        s.peak_rss / (1024 * 1024),
        s.startup_ms,
        s.load_ms,
        s.wall_ms,
        s.population,
        s.invalid.as_deref().map_or_else(|| "valid".to_owned(), |why| format!("INVALID: {why}")),
    )
}

/// The verdict on every sample: `Ok(report)` when the gate holds, `Err((report, failures))` otherwise. The report
/// always holds every sample's line, the per-trial p95 ratios and the pooled figures.
fn verdict(samples: &[Sample]) -> Result<Vec<String>, (Vec<String>, Vec<String>)> {
    let mut report: Vec<String> = samples.iter().map(sample_line).collect();
    let mut failures = Vec::new();
    for side in [Side::Vanilla, Side::Pack] {
        let n = samples.iter().filter(|s| s.side() == side).count();
        if n != TRIALS {
            failures.push(format!("{n} {} runs, not {TRIALS}", side.name()));
        }
    }
    for s in samples {
        if let Some(why) = &s.invalid {
            failures.push(format!("{}: invalid sample: {why}", s.variant));
        }
        if s.cuts > 0 {
            failures.push(format!("{}: {} cuts", s.variant, s.cuts));
        }
        match s.side() {
            Side::Vanilla if s.guest_calls > 0 || s.site_calls > 0 => failures.push(format!(
                "{}: a vanilla run called guests ({} guest calls, {} site calls)",
                s.variant, s.guest_calls, s.site_calls
            )),
            Side::Pack if s.guest_calls == 0 => failures.push(format!("{}: the pack never ran", s.variant)),
            _ => {}
        }
    }
    let valid = |side: Side| samples.iter().filter(move |s| s.side() == side && s.invalid.is_none());
    for (v, p) in valid(Side::Vanilla).zip(valid(Side::Pack)) {
        let (vp, pp) = (percentile(&v.steps_ns, 95), percentile(&p.steps_ns, 95));
        report.push(format!(
            "pair {} / {}: step p95 {:.3} / {:.3} ms, ratio {:.4}",
            v.variant,
            p.variant,
            ms(vp),
            ms(pp),
            ratio(pp, vp)
        ));
    }
    let pooled = |side: Side| valid(side).flat_map(|s| s.steps_ns.iter().copied()).collect::<Vec<u64>>();
    let (van, pack) = (pooled(Side::Vanilla), pooled(Side::Pack));
    if van.is_empty() || pack.is_empty() {
        failures.push("no valid step sample on one side".to_owned());
    } else {
        let (vp, pp) = (percentile(&van, 95), percentile(&pack, 95));
        let ratio = ratio(pp, vp);
        report.push(format!(
            "pooled step p50/p95/p99: vanilla {} ms ({} steps), pack {} ms ({} steps); p95 ratio {ratio:.4} \
             (budget {P95_BUDGET})",
            spread(&van),
            van.len(),
            spread(&pack),
            pack.len()
        ));
        if ratio > P95_BUDGET {
            failures.push(format!(
                "the pack's pooled p95 sim step is {:.3} ms against {:.3} ms vanilla: {:+.2}%, over the {:+.0}% budget",
                ms(pp),
                ms(vp),
                (ratio - 1.0) * 100.0,
                (P95_BUDGET - 1.0) * 100.0
            ));
        }
    }
    if failures.is_empty() { Ok(report) } else { Err((report, failures)) }
}

fn root() -> PathBuf {
    std::env::temp_dir().join(format!("av-e2e-mods-perf-{}", std::process::id()))
}

fn paths() -> ModPaths {
    ModPaths { mods_dir: root().join("Mods"), settings_dir: root().join("ModSettings") }
}

/// Before the boot of a run: fresh mods and settings folders of this process; a pack run copies the pack's archives
/// in, enabled and trusted. A pack run without the archives' folder leaves them empty: the body then skips.
fn install() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(root());
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    let side = std::env::var(child::VARIANT_ENV).map_or(Side::Vanilla, |v| Side::of(&v));
    let mut choices = Choices::default();
    if side == Side::Pack
        && let Some(dist) = std::env::var_os(DIST_ENV).map(PathBuf::from)
    {
        for id in PACK {
            let archive = dist.join(format!("{id}.citymod"));
            let Ok(package) = Package::open(&archive) else { continue };
            std::fs::copy(&archive, paths.mods_dir.join(format!("{id}.citymod"))).expect("copy the archive");
            choices.set_enabled(ModId::new(id).expect("id"), true);
            choices.set_trusted(package.manifest().trust_key(), true);
        }
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    if side == Side::Pack
        && let Some(dir) = std::env::var_os(SETTINGS_ENV).map(PathBuf::from)
    {
        for entry in std::fs::read_dir(&dir).expect("the settings folder").flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml") && path.file_name().is_some_and(|n| n != "choices.toml") {
                std::fs::copy(&path, paths.settings_dir.join(entry.file_name())).expect("copy a mod's settings");
            }
        }
    }
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe { std::env::set_var("AVENUE_MODS", &paths.mods_dir) };
    // SAFETY: as above.
    unsafe { std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir) };
}

/// Replaces the boot's mod host with one loaded again from the same folders in play timing, with jobs on worker
/// threads, bound to the game's systems, its rules and decision sites handed to the engine and told it is enabled, as
/// a live boot does. Returns the wall milliseconds it took (the mods' startup, compilation included).
fn restart() -> Result<f64, String> {
    let t0 = Instant::now();
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths()),
        linked: Vec::new(),
        build: env!("CARGO_PKG_VERSION").to_owned(),
        timing: Timing::Play,
        spawn: Box::new(|job| {
            std::thread::spawn(job);
        }),
    });
    mods.bind_base_catalogue();
    avenue::mod_world::rules::forget_session();
    avenue::mod_world::rules::sync_session(&mods);
    avenue::mod_world::rules::publish_current();
    avenue::mod_boot::sync_decisions_of(&mods);
    session.mods = mods;
    av_mods::site::install(session);
    av_mods::site::with_session(|mods, world, out| mods.notify_enabled(world, out)).ok_or("no mod session")?;
    Ok(t0.elapsed().as_secs_f64() * 1000.0)
}

/// The loaded mods and their status.
fn mod_rows() -> Vec<(String, ModStatus)> {
    av_mods::site::with_mods(|m| m.rows().into_iter().map(|row| (row.id.as_str().to_owned(), row.status)).collect())
        .unwrap_or_default()
}

/// The sums of every loaded mod's counters: (calls, cuts, overruns, late ticks, late jobs), and the bytes into and
/// out of the guests.
fn totals() -> ([u64; 5], u64, u64) {
    av_mods::site::with_mods(|m| {
        let mut sum = [0u64; 5];
        for id in m.load_order() {
            if let Some(s) = m.stats(id.as_str()) {
                for (slot, add) in sum.iter_mut().zip([
                    s.calls,
                    u64::from(s.cuts),
                    u64::from(s.overruns),
                    u64::from(s.late_ticks),
                    u64::from(s.late_jobs),
                ]) {
                    *slot += add;
                }
            }
        }
        let counters = m.dispatch_counters();
        (sum, counters.bytes_in, counters.bytes_out)
    })
    .unwrap_or_default()
}

/// The process's peak resident memory in bytes: the peak working set.
#[cfg(windows)]
fn peak_rss() -> u64 {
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
    c.cb = u32::try_from(std::mem::size_of::<ProcessMemoryCounters>()).unwrap_or(0);
    // SAFETY: the pseudo-handle is always valid and `c` is a correctly sized, writable struct.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut c, c.cb) };
    if ok != 0 { c.peak_working_set_size as u64 } else { 0 }
}

/// The process's peak resident memory in bytes.
#[cfg(unix)]
fn peak_rss() -> u64 {
    // SAFETY: all zeroes is a valid value of this plain C struct.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: getrusage writes into the struct it is given.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
    let max = u64::try_from(usage.ru_maxrss).unwrap_or(0);
    // macOS reports bytes, Linux kilobytes.
    if cfg!(target_os = "macos") { max } else { max * 1024 }
}

/// What a timed run gathered.
#[derive(Default)]
struct Timed {
    steps_ns: Vec<u64>,
    frames_ns: Vec<u64>,
    mods_ns: Vec<u64>,
    site_calls: u64,
    days: i64,
    wall_ms: f64,
}

/// Runs `days` sim days at the fastest speed with drawing off, one frame at a time, timing each frame, each sim step
/// (start to next start, on the game thread) and the mods' hook sites; then pauses.
fn run_timed(g: &Game, days: i64) -> Result<Timed, String> {
    let d0 = g.date()?.day_number;
    let starts: Rc<RefCell<Vec<Instant>>> = Rc::default();
    let hook = Rc::clone(&starts);
    av_ui::simulator::e2e::set_before_step(Some(Rc::new(move |_| hook.borrow_mut().push(Instant::now()))));
    let _off = av_e2e::time::DrawingOff::new();
    av_mods::site::set_timing(true);
    let _ = av_mods::site::take_time();
    let mut out = Timed::default();
    let speed = g.k.exec("SimSpeedFast");
    let t0 = Instant::now();
    let result = if speed.status == 0 {
        loop {
            let day = g.date()?.day_number;
            if day >= d0 + days {
                break Ok(());
            }
            if i64::try_from(out.frames_ns.len()).unwrap_or(i64::MAX) > days * MAX_FRAMES_PER_DAY {
                break Err(format!(
                    "the clock is stuck: day {} of {days} after {} frames",
                    day - d0,
                    out.frames_ns.len()
                ));
            }
            let f0 = Instant::now();
            g.frames(1);
            out.frames_ns.push(u64::try_from(f0.elapsed().as_nanos()).unwrap_or(u64::MAX));
            let (ns, calls) = av_mods::site::take_time();
            out.mods_ns.push(ns);
            out.site_calls += u64::from(calls);
        }
    } else {
        Err(format!("SimSpeedFast: status {}", speed.status))
    };
    out.wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
    g.pause();
    av_mods::site::set_timing(false);
    av_ui::simulator::e2e::set_before_step(None);
    result?;
    out.days = g.date()?.day_number - d0;
    out.steps_ns = starts
        .borrow()
        .windows(2)
        .map(|w| u64::try_from(w[1].duration_since(w[0]).as_nanos()).unwrap_or(u64::MAX))
        .collect();
    Ok(out)
}

/// One run: the city, the mod host in play timing, the warm-up and the measured days, with the correctness
/// assertions that make the sample valid.
fn measure(g: &mut Game, variant: &str, sample: &mut Sample) -> Result<(), String> {
    let side = Side::of(variant);
    if side == Side::Pack && !PACK.iter().all(|id| paths().mods_dir.join(format!("{id}.citymod")).exists()) {
        return Err(child::skip(format!("{DIST_ENV} names no folder holding the official pack {PACK:?}")));
    }
    let data = &g.k.game_data;
    let (region, file, city) = CITIES
        .iter()
        .copied()
        .find(|(region, file, _)| data.join("Regions").join(region).join(file).is_file())
        .ok_or_else(|| child::skip("the game data holds none of the reference cities"))?;
    sample.city = city.to_owned();
    sample.startup_ms = restart()?;
    let rows = mod_rows();
    sample.mods = rows.iter().map(|(id, _)| id.clone()).collect();
    match side {
        Side::Vanilla => g.ensure(rows.is_empty(), format!("a vanilla run loaded mods: {rows:?}"))?,
        Side::Pack => {
            for id in PACK {
                let running =
                    rows.iter().any(|(got, status)| got == id && *status == ModStatus::Loaded(RunState::Running));
                g.ensure(running, format!("{id} does not run after the restart: {rows:?}"))?;
            }
        }
    }
    let t0 = Instant::now();
    g.load_city_from_data(region, file, city)?;
    sample.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let name = g.k.city_name().unwrap_or_default();
    g.ensure(g.in_city() && name == city, format!("the loaded city is {name:?}, not {city:?}"))?;
    run_timed(g, WARMUP_DAYS)?;
    let (before, in0, out0) = totals();
    let timed = run_timed(g, MEASURED_DAYS)?;
    let (after, in1, out1) = totals();
    sample.peak_rss = peak_rss();
    sample.site_calls = timed.site_calls;
    [sample.guest_calls, sample.cuts, sample.overruns, sample.late_ticks, sample.late_jobs] =
        std::array::from_fn(|i| after[i] - before[i]);
    (sample.bytes_in, sample.bytes_out) = (in1 - in0, out1 - out0);
    sample.days = timed.days;
    sample.wall_ms = timed.wall_ms;
    (sample.steps_ns, sample.frames_ns, sample.mods_ns) = (timed.steps_ns, timed.frames_ns, timed.mods_ns);
    sample.population = g.population()?;
    g.ensure(sample.days >= MEASURED_DAYS, format!("{} sim days ran, not {MEASURED_DAYS}", sample.days))?;
    g.ensure(
        i64::try_from(sample.steps_ns.len()).unwrap_or(0) >= MEASURED_DAYS,
        format!("only {} sim steps", sample.steps_ns.len()),
    )?;
    g.ensure(sample.population > 0, "the city lost its population")?;
    if side == Side::Pack {
        let rows = mod_rows();
        for id in PACK {
            let running = rows.iter().any(|(got, status)| got == id && *status == ModStatus::Loaded(RunState::Running));
            g.ensure(running, format!("{id} is not running normally at the end: {rows:?}"))?;
        }
    }
    Ok(())
}

/// Behaviour: on the largest real city of the game data, the official pack adds at most 5% to the pooled p95 sim
/// step of the same days without mods, over five paired trials, with zero cuts; every run is valid; the report keeps
/// every sample.
/// Why: plan "Done when" item 5 and its performance gates ("at most 5% extra p95 simulation time for the official
/// pack and zero unexpected cuts"; publish the measured envelope per machine).
#[test]
fn the_official_pack_stays_within_five_percent_p95_on_the_big_city() {
    child::before_boot(install);
    // The parent checks the archives before any run starts (no vanilla run is spent on a pack that is not there).
    if std::env::var_os(child::CHILD_ENV).is_none() && dist_holding(&PACK).is_none() {
        return;
    }
    let path = concat!(module_path!(), "::the_official_pack_stays_within_five_percent_p95_on_the_big_city");
    let Some(texts) = child::variant_texts(path, &VARIANTS, |g: &mut Game, variant: &str| {
        let mut sample = Sample { variant: variant.to_owned(), ..Sample::default() };
        // A panic of the game during a run invalidates that sample; the other runs and their numbers are kept.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(g, variant, &mut sample)))
            .unwrap_or_else(|panic| {
                let why = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                Err(format!("the game panicked: {why}"))
            });
        let _ = std::fs::remove_dir_all(root());
        match outcome {
            Err(e) if e.starts_with(&child::skip("")) => Err(e),
            Err(e) => {
                sample.invalid = Some(e.lines().next().unwrap_or_default().to_owned());
                Ok(sample.to_json().to_string())
            }
            Ok(()) => Ok(sample.to_json().to_string()),
        }
    }) else {
        return;
    };
    let samples: Vec<Sample> = texts
        .iter()
        .map(|t| serde_json::from_str::<Value>(t).map_err(|e| e.to_string()).and_then(|v| Sample::from_json(&v)))
        .collect::<Result<_, _>>()
        .expect("every run wrote a sample");
    let outcome = verdict(&samples);
    let (report, failures) = match &outcome {
        Ok(report) => (report.clone(), Vec::new()),
        Err((report, failures)) => (report.clone(), failures.clone()),
    };
    let file = child::out_dir("perf").join("mods_perf_big_city.json");
    let all = json!({
        "trials": TRIALS,
        "warmup_days": WARMUP_DAYS,
        "measured_days": MEASURED_DAYS,
        "p95_budget": P95_BUDGET,
        "pack": PACK,
        "settings": std::env::var(SETTINGS_ENV).ok(),
        "report": report,
        "failures": failures,
        "samples": samples.iter().map(Sample::to_json).collect::<Vec<_>>(),
    });
    std::fs::write(&file, all.to_string()).expect("the perf report");
    let settings = std::env::var(SETTINGS_ENV).map_or_else(|_| "defaults".to_owned(), |dir| format!("from {dir}"));
    eprintln!("mods perf report ({}), pack settings {settings}:\n{}", file.display(), report.join("\n"));
    assert!(failures.is_empty(), "the official pack misses its budget:\n{}", failures.join("\n"));
}

/// A sample of `variant` whose sim steps are `steps_ms` (milliseconds), valid, with guest calls only on the pack side.
fn sample(variant: &str, steps_ms: &[f64]) -> Sample {
    let steps_ns: Vec<u64> = steps_ms
        .iter()
        .map(|m| u64::try_from(std::time::Duration::from_secs_f64(m / 1000.0).as_nanos()).expect("small"))
        .collect();
    Sample {
        variant: variant.to_owned(),
        frames_ns: steps_ns.clone(),
        mods_ns: vec![0; steps_ns.len()],
        steps_ns,
        guest_calls: if Side::of(variant) == Side::Pack { 100 } else { 0 },
        days: MEASURED_DAYS,
        population: 1,
        ..Sample::default()
    }
}

/// Five vanilla runs at `vanilla_ms` per step and five pack runs at `pack_ms`, 100 steps each.
fn trials(vanilla_ms: f64, pack_ms: f64) -> Vec<Sample> {
    VARIANTS.iter().map(|v| sample(v, &[if Side::of(v) == Side::Pack { pack_ms } else { vanilla_ms }; 100])).collect()
}

/// Behaviour: the nearest-rank percentile of 1..=100 is the rank itself; of a single value, that value; of none, 0.
#[test]
fn nearest_rank_percentiles_of_a_known_series() {
    let series: Vec<u64> = (1..=100).rev().collect();
    assert_eq!([50, 95, 99, 100].map(|p| percentile(&series, p)), [50, 95, 99, 100]);
    assert_eq!(percentile(&[7], 95), 7);
    assert_eq!(percentile(&[], 95), 0);
    assert_eq!(percentile(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20], 95), 19);
}

/// Behaviour: a pack 6% slower at p95 fails the gate with both figures named; 4% slower passes.
#[test]
fn the_gate_holds_the_pack_to_five_percent_of_the_vanilla_p95() {
    let err = verdict(&trials(10.0, 10.6)).expect_err("6% over vanilla passed");
    assert_eq!(err.1.len(), 1, "{:?}", err.1);
    assert!(err.1[0].contains("10.600") && err.1[0].contains("10.000") && err.1[0].contains("+6.00%"), "{:?}", err.1);
    let report = verdict(&trials(10.0, 10.4)).expect("4% over vanilla failed");
    assert!(report.iter().any(|l| l.contains("p95 ratio 1.0400")), "{report:?}");
    assert_eq!(report.iter().filter(|l| l.starts_with("pair ")).count(), TRIALS, "{report:?}");
}

/// Behaviour: the p95 decides, not the median: a pack equal at the median but 20% slower in its slowest tenth fails.
#[test]
fn the_gate_reads_the_tail_not_the_median() {
    let mut samples = trials(10.0, 10.0);
    for s in samples.iter_mut().filter(|s| s.side() == Side::Pack) {
        for ns in s.steps_ns.iter_mut().take(10) {
            *ns = 12_000_000;
        }
    }
    let err = verdict(&samples).expect_err("a 20% slower tail passed");
    assert!(err.1.iter().any(|f| f.contains("+20.00%")), "{:?}", err.1);
}

/// Behaviour: an invalid sample, a cut, a vanilla run that called a guest, a pack run that never called one and a
/// missing trial each block the gate, even with equal timings, and the report still lists every sample.
#[test]
fn a_failed_assertion_a_cut_or_a_missing_trial_blocks_the_gate() {
    let blocked = |edit: fn(&mut Vec<Sample>), why: &str| {
        let mut samples = trials(10.0, 10.0);
        edit(&mut samples);
        let (report, failures) = verdict(&samples).expect_err(why);
        assert!(failures.iter().any(|f| f.contains(why)), "{why}: {failures:?}");
        assert!(samples.iter().all(|s| report.iter().any(|l| l.starts_with(&s.variant))), "{report:?}");
    };
    blocked(|s| s[1].invalid = Some("the city lost its population".to_owned()), "invalid sample");
    blocked(|s| s[3].cuts = 1, "1 cuts");
    blocked(|s| s[0].guest_calls = 3, "a vanilla run called guests");
    blocked(|s| s[5].guest_calls = 0, "the pack never ran");
    blocked(
        |s| {
            s.pop();
        },
        "4 pack runs",
    );
    assert!(verdict(&trials(10.0, 10.0)).is_ok());
}

/// Behaviour: a sample survives its trip through the text a child writes.
#[test]
fn a_sample_round_trips_through_its_json() {
    let mut s = sample("pack-2", &[1.5, 2.5]);
    s.invalid = Some("why".to_owned());
    s.mods = vec!["autosave".to_owned()];
    s.startup_ms = 12.5;
    s.peak_rss = 1 << 30;
    let text = s.to_json().to_string();
    let back = Sample::from_json(&serde_json::from_str(&text).expect("json")).expect("sample");
    assert_eq!(back, s);
}
