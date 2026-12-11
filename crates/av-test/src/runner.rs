//! The Lua scenario runner (design: `.tasks/drafts/test-kernel-design.md` section 3, `.tasks/drafts/L1-lua-scenarios.md` item 4).
//! One binary is both sides: started normally it is the parent; with [`WORKER_FLAG`] it is a worker that boots its [`Host`] once (the real one is [`crate::KernelHost`]) and runs the scripts it is handed, one at a time, the way `-LuaScript:` runs them.
//! A worker writes the prelude's result file (`scenarios/README.md`, "Result file") and forwards every line of it as it appears; the parent turns the lines into libtest lines.
//! A case is one `case(...)` of a scenario. A generated family (a file that calls `run_family`) is listed first (`list`) and each of its cases runs on its own (`from:<i> limit:1`); any other file runs whole. A worker that dies (a Rust panic inside a Lua C function aborts the process), hangs past the per-case timeout or passes the RSS limit fails the case it was in; the parent starts a new worker for the next item.
//! Every item runs in its own worker by default (`--worker-items 1`). `Host::reset` goes back to the boot region and to the post-boot state of libc++'s shuffle engine, the two things a closed city leaves behind (see `av-test/tests/contract_city_reload.rs`: after `kensington.load`, `regress.new_city_schedule` founded its city on London and read the date one day late). The rest of the process (allocation addresses in the arena, caches built once) is only as fresh as that test shows, so a reused worker is for fast runs, not recordings.
//! A worker boots in ~1.0 s (release) and its first region load costs ~0.5 s more than a warm worker's: ~1.5 s per case, against 2-50 s per case. `--worker-items N` reuses a worker for N items (faster, order-dependent: not for recordings). The family listing (`LIST`) reuses one worker: it only reads the case names.
//! Parent CLI (unknown flags are ignored, so cargo's libtest flags pass):
//!   [FILTER...] [--exact] [--list] [--jobs K] [--scenarios DIR]... [--limit N] [--arg key:value]...
//!   [--timeout SECS] [--boot-timeout SECS] [--rss-limit-mb MB] [--trace DIR] [--worker-items N]
//!   [--list-recordings [--request-all]]   (status of the original's recordings, `crate::recording`)
//!   [--win32-parity]   (every worker runs in Win32 parity mode, `framework::platform_mode`)
//! `--win32-parity` starts every worker with `AVENUE_WIN32_PARITY=1`; a worker also inherits that variable from the parent's environment, and reads its mode at startup. A deterministic run never reads the mode (see `framework::platform_mode`), so a `diff` run gives the same results with it; scripts can ask `sc4test.platform_mode()`.
//! A FILTER keeps the items whose file path (relative to its scenario directory) or case name contains it. `--limit N` keeps the first N cases of each family. `--arg` goes to every script.
//! `<scenario dir>/port_skips.txt` lists the cases the runner skips before running them: one `<pattern> <reason>` per line (`#` comments); the pattern is the whole case name or the whole file path (a trailing `*` or `/` makes it a prefix). A case of a whole script (no `run_family`), named by its full name, is not left out: it runs with the script, since the cases after it start from the state it leaves, and is reported skipped ([`skip_named_cases`]).
//! A scenario can carry its own timeout: a line `-- sc4test: timeout <seconds>` raises the timeout of every item of that file above the global `--timeout` (it never lowers it). A family file gives the same timeout to all its cases.
//! `--trace DIR` (the runner's side of a trace diff): every item runs in trace mode. Into `DIR/<item>/` it writes `steps.txt` (the step trace, `crate::trace`), `result.txt` (the result file, kept) and `dump-NNN.txt`, and the script gets no `noexit` (its `os.exit` ends the script, an `exit` line). The parent writes `DIR/plan.txt` (one line per item: `run\t<item>\t<path>\t<args>\t<name>`, `skip\t<name>\t<reason>`, `fail\t<name>\t<message>`) and `DIR/<item>/port.txt` (`ended ok` or `ended <how the worker finished the item>`).
//! Protocol (worker stdout lines starting with [`PROTO`]; anything else is captured output):
//!   parent -> worker stdin: `RUN <path>\t<args>[\t<trace dir>]` or `LIST <path>\t<args>`; EOF = exit.
//!   worker -> parent: `READY`, `BOOTFAIL <msg>`, `R <result line>`, `DONE ok`, `DONE FAILED <msg>` (the worker goes on), `DONE BAD <msg>` / `DONE PANIC <msg>` (it exits).

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::platform_mode::PlatformMode;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WORKER_FLAG: &str = "--sc4lua-worker";
pub const PROTO: &str = "\u{1e}SC4LUA ";

/// What runs the scripts inside a worker.
pub trait Host {
    /// Back to a clean state between items (the region screen). Err: the worker is not trusted.
    fn reset(&mut self) -> Result<(), String>;
    /// Starts the script `path` with the argument line `args`.
    fn start(&mut self, path: &Path, args: &str) -> Result<(), String>;
    /// One frame. False once the script ended.
    fn step(&mut self) -> bool;
    /// Before `start`: the next run is traced into `dir` (steps.txt, dump-NNN.txt).
    fn begin_trace(&mut self, _dir: &Path) -> Result<(), String> {
        Ok(())
    }
    /// After the traced run.
    fn end_trace(&mut self) {}
}

#[derive(Clone, Debug)]
pub struct RunnerConfig {
    pub scenario_dirs: Vec<PathBuf>,
    pub jobs: usize,
    pub case_timeout: Duration,
    pub boot_timeout: Duration,
    pub rss_limit_mb: u64,
    pub worker_stack: usize,
    pub filters: Vec<String>,
    pub exact: bool,
    pub list: bool,
    /// The first N cases of each family.
    pub limit: Option<usize>,
    /// `key:value` tokens for every script.
    pub script_args: Vec<String>,
    /// Where the workers write result files.
    pub result_dir: PathBuf,
    /// `--trace DIR`: one traced directory per item (module doc).
    pub trace_dir: Option<PathBuf>,
    /// `--worker-items N` (default 1, module doc): a worker runs at most N items, then a new one
    /// takes over. Besides the state that leaks across items, the deterministic mode's bump arena
    /// (arena.rs) never frees, so a worker that loads a city per item runs out of it after a few
    /// dozen (the UI crawler's cases).
    pub worker_items: usize,
    /// `--list-recordings`: print the recording status of every planned item and queue the stale and
    /// missing ones (`crate::recording`); nothing runs.
    pub list_recordings: bool,
    /// `--request-all`: with `--list-recordings`, queue fresh and imported cases too.
    pub request_all: bool,
    /// `--win32-parity`: the workers start in Win32 parity mode ([`worker_command`]). Mac otherwise, unless they
    /// inherit `AVENUE_WIN32_PARITY` from this process's environment.
    pub platform_mode: PlatformMode,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        RunnerConfig {
            scenario_dirs: vec![],
            jobs: 2,
            case_timeout: Duration::from_secs(300),
            boot_timeout: Duration::from_secs(600),
            rss_limit_mb: 4096,
            worker_stack: 64 << 20,
            filters: vec![],
            exact: false,
            list: false,
            limit: None,
            script_args: vec![],
            result_dir: std::env::temp_dir().join("sc4lua"),
            trace_dir: None,
            worker_items: 1,
            list_recordings: false,
            request_all: false,
            platform_mode: PlatformMode::Mac,
        }
    }
}

impl RunnerConfig {
    pub fn apply_args(&mut self, args: &[String]) -> Result<(), String> {
        let mut it = args.iter();
        let mut dirs_given = false;
        while let Some(a) = it.next() {
            let mut val = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
            let num = |s: String, name: &str| s.parse::<u64>().map_err(|_| format!("{name}: `{s}` is not a number"));
            match a.as_str() {
                "--exact" => self.exact = true,
                "--list" => self.list = true,
                "--list-recordings" => self.list_recordings = true,
                "--request-all" => self.request_all = true,
                s if let Some(on) = framework::platform_mode::cli_flag_value(s) => {
                    self.platform_mode = if on { PlatformMode::Win32 } else { PlatformMode::Mac };
                }
                "--jobs" | "-j" | "--test-threads" => self.jobs = num(val(a)?, a)?.max(1).wrap::<usize>(),
                "--timeout" => self.case_timeout = Duration::from_secs(num(val(a)?, a)?),
                "--boot-timeout" => self.boot_timeout = Duration::from_secs(num(val(a)?, a)?),
                "--rss-limit-mb" => self.rss_limit_mb = num(val(a)?, a)?,
                "--limit" => self.limit = Some(num(val(a)?, a)?.wrap::<usize>()),
                "--arg" => self.script_args.push(val(a)?),
                "--trace" => self.trace_dir = Some(PathBuf::from(val(a)?)),
                "--worker-items" => self.worker_items = num(val(a)?, a)?.max(1).wrap::<usize>(),
                "--scenarios" => {
                    if !dirs_given {
                        self.scenario_dirs.clear();
                        dirs_given = true;
                    }
                    self.scenario_dirs.push(PathBuf::from(val(a)?));
                }
                "--color" | "--format" | "--logfile" | "--skip" | "-Z" => {
                    val(a)?;
                }
                s if s.starts_with('-') => {}
                s => self.filters.push(s.to_string()),
            }
        }
        Ok(())
    }
}

/// Entry point of a `harness = false` binary: parent or worker, by the command line.
pub fn main<H: Host + 'static>(mut cfg: RunnerConfig, boot: impl FnOnce() -> Result<H, String> + Send + 'static) -> ! {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == WORKER_FLAG) {
        worker_main(&cfg, boot)
    }
    if let Err(e) = cfg.apply_args(&args) {
        eprintln!("error: {e}");
        std::process::exit(2);
    }
    let exe = std::env::current_exe().expect("current_exe");
    let (code, _) = parent_main(&cfg, &exe);
    std::process::exit(code)
}

// ------------------------------------------------------------------------------------- worker

fn proto(msg: &str) {
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "\n{PROTO}{}\n", msg.replace('\\', "\\\\").replace('\n', "\\n"));
    let _ = out.flush();
}

fn panic_text() -> String {
    THREAD_STATE.with(|tls| tls.last_panic.borrow_mut().take()).unwrap_or_else(|| "panic".into())
}

fn worker_main<H: Host + 'static>(cfg: &RunnerConfig, boot: impl FnOnce() -> Result<H, String> + Send + 'static) -> ! {
    // The parent's `--win32-parity` reaches the worker as AVENUE_WIN32_PARITY ([`worker_command`]).
    framework::platform_mode::init_from_process();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info.payload_as_str().unwrap_or("panic").to_string();
        let loc = info.location().map_or_default(|l| format!(" at {}:{}", l.file(), l.line()));
        THREAD_STATE.with(|tls| *tls.last_panic.borrow_mut() = Some(format!("{msg}{loc}")));
        default_hook(info);
    }));
    let (tx, rx) = channel::<i32>();
    let dir = cfg.result_dir.join(std::process::id().to_string());
    // The game thread boots once, runs items, then parks; the main thread exits the process so the
    // game thread's TLS destructors never run (they crash, avenue main.rs).
    std::thread::Builder::new()
        .name("game".into())
        .stack_size(cfg.worker_stack)
        .spawn(move || {
            let code = game_thread(boot, &dir);
            let _ = tx.send(code);
            loop {
                std::thread::park();
            }
        })
        .expect("spawn game thread");
    let code = rx.recv().unwrap_or(4);
    std::process::exit(code)
}

fn game_thread<H: Host>(boot: impl FnOnce() -> Result<H, String>, dir: &Path) -> i32 {
    let mut h = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(boot)) {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            proto(&format!("BOOTFAIL {e}"));
            return 3;
        }
        Err(_) => {
            proto(&format!("BOOTFAIL panic: {}", panic_text()));
            return 3;
        }
    };
    let _ = std::fs::create_dir_all(dir);
    proto("READY");
    let mut n = 0u32;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (list, rest) = match (line.strip_prefix("RUN "), line.strip_prefix("LIST ")) {
            (Some(r), _) => (false, r),
            (_, Some(r)) => (true, r),
            _ => continue,
        };
        let mut f = rest.splitn(3, '\t');
        let (path, args) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        let trace = f.next().filter(|t| !t.is_empty()).map(PathBuf::from);
        n += 1;
        let result = match &trace {
            Some(t) => t.join("result.txt"),
            None => dir.join(format!("{n}.result")),
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_item(&mut h, Path::new(path), args, list, &result, trace.as_deref())
        }));
        if trace.is_none() {
            let _ = std::fs::remove_file(&result);
        }
        match r {
            Ok(Ok(())) => proto("DONE ok"),
            Ok(Err((msg, true))) => proto(&format!("DONE FAILED {msg}")),
            Ok(Err((msg, false))) => {
                proto(&format!("DONE BAD {msg}"));
                return 0;
            }
            Err(_) => {
                proto(&format!("DONE PANIC {}", panic_text()));
                return 0;
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    0
}

/// The lines of a growing file, as they are completed.
struct Tail {
    path: PathBuf,
    pos: u64,
    partial: String,
}

impl Tail {
    fn poll(&mut self, mut f: impl FnMut(&str)) {
        let Ok(mut file) = std::fs::File::open(&self.path) else { return };
        if file.seek(SeekFrom::Start(self.pos)).is_err() {
            return;
        }
        let mut buf = String::new();
        if let Ok(n) = file.read_to_string(&mut buf) {
            self.pos += n as u64;
            self.partial.push_str(&buf);
            while let Some(i) = self.partial.find('\n') {
                let l: String = self.partial.drain(..=i).collect();
                f(l.trim_end_matches(['\n', '\r']));
            }
        }
    }
}

/// The argument line of a run: the result file, `noexit` (the prelude's `finish()` must not end the
/// worker; left out for a traced run, which must behave as the original's, whose `finish()` calls
/// os.exit: the kernel's os.exit ends the script only), `list` when listing, then the item's own
/// tokens.
pub fn script_args(result: &Path, list: bool, args: &str, noexit: bool) -> String {
    let mut s = format!("result:{}", slash_path(result));
    if noexit {
        s.push_str(" noexit");
    }
    if list {
        s.push_str(" list");
    }
    if !args.is_empty() {
        s.push(' ');
        s.push_str(args);
    }
    s
}

/// A path as the Lua scripts see it: forward slashes only (the scripts split `arg[0]` with
/// `[^/]*/[^/]*$`, and `port_skips.txt` names scenarios as `diff/x.lua`), without the `\\?\` verbatim
/// prefix a canonicalized Windows path carries.
pub fn slash_path(p: &Path) -> String {
    let s = p.display().to_string();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.replace('\\', "/")
}

/// Err((message, worker still trusted)).
fn run_item<H: Host>(
    h: &mut H,
    path: &Path,
    args: &str,
    list: bool,
    result: &Path,
    trace: Option<&Path>,
) -> Result<(), (String, bool)> {
    h.reset().map_err(|e| (format!("reset failed: {e}"), false))?;
    let _ = std::fs::remove_file(result);
    if let Some(t) = trace {
        h.begin_trace(t).map_err(|e| (format!("trace: {e}"), true))?;
    }
    let started = h.start(Path::new(&slash_path(path)), &script_args(result, list, args, trace.is_none()));
    if let Err(e) = started {
        if trace.is_some() {
            h.end_trace();
        }
        return Err((e, true));
    }
    let mut tail = Tail { path: result.to_path_buf(), pos: 0, partial: String::new() };
    loop {
        let running = h.step();
        tail.poll(|l| proto(&format!("R {l}")));
        if !running {
            break;
        }
    }
    if trace.is_some() {
        h.end_trace();
    }
    let _ = std::io::stdout().flush();
    Ok(())
}

// ------------------------------------------------------------------------------------- parent

/// One script run the parent hands a worker.
#[derive(Clone, Debug)]
pub struct Item {
    /// The scenario file (absolute) and its path relative to its scenario directory.
    pub path: PathBuf,
    pub rel: String,
    /// The item's own argument tokens (`from:<i> limit:1` for a family case).
    pub args: String,
    /// The family case this item runs, when known.
    pub case: Option<String>,
    /// `--trace`: the directory this item is traced into.
    pub trace: Option<PathBuf>,
    /// The scenario asks for the wall-clock mode ([`wants_wallclock`]): its worker boots with
    /// `SC4TEST_WALLCLOCK=1`.
    pub wallclock: bool,
    /// The seconds the scenario declares for itself ([`scenario_timeout_secs`]).
    pub timeout_secs: Option<u64>,
    /// A whole script's `port_skips.txt` lines: the cases they name are reported skipped after the
    /// run ([`skip_named_cases`]). Empty for a family case, which a matching line keeps from running.
    pub case_skips: Vec<(String, String)>,
}

/// The marker line a scenario carries to run in the wall-clock mode instead of the deterministic one (`KernelConfig::deterministic`): the real platform clock and the game's own simulation pacing, as in the owner's game.
pub const WALLCLOCK_MARKER: &str = "-- sc4test: wallclock";

/// True when the scenario source has a line that is exactly [`WALLCLOCK_MARKER`]: a soak about
/// what the owner's game does in real time (B0304's draw path, B0311) asks for it; scenarios
/// compared with the original's recordings stay deterministic.
pub fn wants_wallclock(src: &str) -> bool {
    src.lines().any(|l| l.trim_end() == WALLCLOCK_MARKER)
}

/// The marker prefix of a scenario's own timeout: a line `-- sc4test: timeout <seconds>`.
pub const TIMEOUT_MARKER: &str = "-- sc4test: timeout ";

/// The timeout (seconds) a scenario declares for itself with a [`TIMEOUT_MARKER`] line, if any.
/// A line whose seconds are not a whole number is ignored; with several lines the first counts.
pub fn scenario_timeout_secs(src: &str) -> Option<u64> {
    src.lines().find_map(|l| l.trim_end().strip_prefix(TIMEOUT_MARKER)?.trim().parse().ok())
}

/// The timeout of an item: its own declared one when that is above the global `--timeout`, else
/// the global one. A scenario can raise its timeout, never lower it.
pub fn effective_timeout(global: Duration, own_secs: Option<u64>) -> Duration {
    own_secs.map_or(global, |s| global.max(Duration::from_secs(s)))
}

/// The trace subdirectory name of an item: its case name, else its relative path, with every
/// character outside `[A-Za-z0-9._-]` as `_`.
pub fn trace_name(case: Option<&str>, rel: &str) -> String {
    case.unwrap_or(rel).chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Ok,
    Skip(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct CaseResult {
    pub name: String,
    pub verdict: Verdict,
    /// Captured output (game output, notes and values) for a failure report.
    pub output: Vec<String>,
}

/// A case that passed without one check (prelude `case` wrote `note unchecked`): it ran no expect and
/// compared nothing with the original's recording, so it only recorded values. A case its script
/// declares dump-only (`dump_only(reason)`, which writes `note dump-only` instead) is not one.
fn ran_no_check(r: &CaseResult) -> bool {
    r.verdict == Verdict::Ok && r.output.iter().any(|l| l.starts_with("note unchecked "))
}

/// The exit code of a finished run: 101 when a case failed, when a case was skipped while the skip gate
/// (`skip_gate`, from [`crate::skips_fail`]) is on, or when a case ran no check and was not declared
/// dump-only. An unchecked case fails whatever the environment says.
fn exit_code(results: &[CaseResult], skip_gate: bool) -> i32 {
    let failed = results.iter().any(|r| matches!(r.verdict, Verdict::Failed(_)));
    let skipped = results.iter().any(|r| matches!(r.verdict, Verdict::Skip(_)));
    let unchecked_fail = results.iter().any(ran_no_check);
    if failed || (skipped && skip_gate) || unchecked_fail { 101 } else { 0 }
}

/// Collects the scenario scripts under a scenario root. Skips `lua/` (the prelude and its libraries)
/// and the `evidence/` directory directly under the root (probe scripts the original-game runner
/// wrote next to its recordings; they are run by hand, never as suite scenarios). A directory named
/// `evidence` deeper down is still walked.
fn walk(root: &Path, out: &mut Vec<PathBuf>) {
    walk_dir(root, true, out);
}

fn walk_dir(dir: &Path, is_root: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut es: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    es.sort();
    for p in es {
        if p.is_dir() {
            let name = p.file_name();
            if name.is_some_and(|n| n != "lua") && !(is_root && name.is_some_and(|n| n == "evidence")) {
                walk_dir(&p, false, out);
            }
        } else if p.extension().is_some_and(|e| e == "lua") {
            out.push(p);
        }
    }
}

/// A generated family: the file calls `run_family` (scenarios/lua/family.lua).
pub fn is_family(src: &str) -> bool {
    src.lines().any(|l| !l.trim_start().starts_with("--") && l.contains("run_family("))
}

/// `port_skips.txt`: `(pattern, reason)` pairs.
pub fn parse_skips(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once(char::is_whitespace) {
            Some((p, r)) => (p.to_string(), r.trim().to_string()),
            None => (l.to_string(), "skipped by port_skips.txt".to_string()),
        })
        .collect()
}

fn skip_reason<'a>(skips: &'a [(String, String)], keys: &[&str]) -> Option<&'a str> {
    skips.iter().find(|(p, _)| keys.iter().any(|k| skip_matches(p, k))).map(|(_, r)| r.as_str())
}

/// Whether a `port_skips.txt` pattern names `key` (a case name or a scenario path): the whole name, so
/// `city.canon` leaves `city.canon_extra` alone. A pattern ending in `*` or `/` is a prefix (`fixtures/`).
fn skip_matches(pattern: &str, key: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => key.starts_with(prefix),
        None => key == pattern || (pattern.ends_with('/') && key.starts_with(pattern)),
    }
}

#[cfg(test)]
mod skip_match_tests {
    use super::*;

    #[test]
    fn skip_pattern_is_an_exact_case_name() {
        let sk = parse_skips("city.canon why\nfixtures/ dir\nglob.* all\n");
        assert_eq!(skip_reason(&sk, &["city/x.lua", "city.canon"]), Some("why"));
        assert_eq!(skip_reason(&sk, &["city/x.lua", "city.canon_extra"]), None);
        assert_eq!(skip_reason(&sk, &["city/x.lua", "xcity.canon"]), None);
        assert_eq!(skip_reason(&sk, &["fixtures/a.lua"]), Some("dir"));
        assert_eq!(skip_reason(&sk, &["glob.one"]), Some("all"));
    }
}

/// Appended to the reason of a case that passed while `port_skips.txt` names it: its line can go.
pub const PASSED_WHILE_SKIPPED: &str = "(it passed: its line can go)";

/// Turns the verdict of every case of a whole script that `skips` names (the pattern is the case's full
/// name, so `x.north` leaves `x.north_south` alone) into the skip. Such a case ran with the script (the
/// cases after it start from the state it leaves), but its result does not count; under `AVENUE_NO_SKIP`
/// the skip fails the run as any other. A case that passed says so in its reason.
pub fn skip_named_cases(results: &mut [CaseResult], skips: &[(String, String)]) {
    for r in results {
        if let Some((_, why)) = skips.iter().find(|(p, _)| *p == r.name) {
            let why = if r.verdict == Verdict::Ok { format!("{why} {PASSED_WHILE_SKIPPED}") } else { why.to_string() };
            r.verdict = Verdict::Skip(why);
        }
    }
}

fn keep(cfg: &RunnerConfig, keys: &[&str]) -> bool {
    cfg.filters.is_empty()
        || cfg.filters.iter().any(|f| keys.iter().any(|k| if cfg.exact { k == f } else { k.contains(f.as_str()) }))
}

/// Folds the result lines of one item into case results. `ended` is how the worker finished the
/// item (None: `DONE ok`). `expect` is the family case the item was for.
pub fn fold_results(
    rel: &str,
    expect: Option<&str>,
    lines: &[String],
    output: &[String],
    ended: Option<&str>,
) -> Vec<CaseResult> {
    let mut out: Vec<CaseResult> = Vec::new();
    let mut cur: Option<(String, Vec<String>)> = None;
    let mut extra: Vec<String> = Vec::new();
    let mut outside: Vec<String> = Vec::new();
    let mut done = false;
    let close =
        |cur: &mut Option<(String, Vec<String>)>, out: &mut Vec<CaseResult>, extra: &[String], why: Option<&str>| {
            if let Some((name, fails)) = cur.take() {
                let verdict = if fails.is_empty() {
                    Verdict::Failed(why.unwrap_or("the case gave no verdict").to_string())
                } else {
                    Verdict::Failed(fails.join("\n"))
                };
                out.push(CaseResult { name, verdict, output: extra.to_vec() });
            }
        };
    for l in lines {
        let (kind, rest) = l.split_once(' ').unwrap_or((l.as_str(), ""));
        match kind {
            "start" => {
                close(&mut cur, &mut out, &extra, None);
                extra.clear();
                cur = Some((rest.to_string(), Vec::new()));
            }
            "fail" => {
                let mut f = rest.splitn(3, ' ');
                let (c, line, msg) = (f.next().unwrap_or("-"), f.next().unwrap_or("0"), f.next().unwrap_or(""));
                let text = format!("{rel}:{line}: {msg}");
                match &mut cur {
                    Some((name, fails)) if name == c => fails.push(text),
                    _ => outside.push(text),
                }
            }
            "ok" | "skip" => {
                if let Some((name, fails)) = cur.take() {
                    let verdict = if !fails.is_empty() {
                        Verdict::Failed(fails.join("\n"))
                    } else if kind == "ok" {
                        Verdict::Ok
                    } else {
                        Verdict::Skip(rest.split_once(' ').map_or("", |x| x.1).to_string())
                    };
                    out.push(CaseResult { name, verdict, output: std::mem::take(&mut extra) });
                }
            }
            "done" => {
                close(&mut cur, &mut out, &extra, None);
                done = true;
            }
            "note" | "value" => extra.push(l.clone()),
            _ => {}
        }
    }
    let mut all_out = extra.clone();
    all_out.extend(output.iter().cloned());
    if let Some(why) = ended {
        let why = format!("{why}{}", panic_line(output).map_or_default(|p| format!(": {p}")));
        if let Some((name, fails)) = cur.take() {
            let mut msg = fails;
            msg.push(why.clone());
            out.push(CaseResult { name, verdict: Verdict::Failed(msg.join("\n")), output: all_out.clone() });
        } else if out.is_empty() || !done {
            outside.push(why);
        }
    } else {
        close(&mut cur, &mut out, &all_out, Some("the script ended inside the case without a verdict"));
        if !done {
            outside.push("the script ended without `done` (a Lua error outside main()?)".into());
        }
    }
    if expect.is_none() && out.is_empty() && outside.is_empty() && done {
        // A script that reached `done` without one case checked nothing: its cases were never registered.
        outside.push(format!("{rel} ran no case"));
    }
    if let Some(e) = expect
        && !out.iter().any(|r| r.name == e)
        && outside.is_empty()
    {
        outside.push(format!("the case {e} did not start"));
    }
    if !outside.is_empty() {
        // After the case's own verdict (the script failed while leaving the city, say), the failure
        // belongs to the file, not to the case again.
        let name = match expect {
            Some(e) if !out.iter().any(|r| r.name == e) => e,
            _ => rel,
        };
        if let Some(last) = out.last().filter(|_| name == rel) {
            outside.insert(0, format!("after the verdict of {}:", last.name));
        }
        out.push(CaseResult { name: name.to_string(), verdict: Verdict::Failed(outside.join("\n")), output: all_out });
    }
    out
}

/// The panic message of a dead worker: `thread '..' panicked at <file:line:col>:` and the line
/// after it.
pub fn panic_line(output: &[String]) -> Option<String> {
    let i = output.iter().rposition(|l| l.contains("panicked at "))?;
    let at = output[i].split("panicked at ").nth(1).unwrap_or("").trim_end_matches(':');
    let msg = output.get(i + 1).map_or("", String::as_str);
    Some(format!("panicked at {at} {msg}").trim().to_string())
}

enum Ev {
    Proto(String),
    Out(String),
    Closed,
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Ev>,
    /// Booted with `SC4TEST_WALLCLOCK=1` set by the runner ([`Item::wallclock`]).
    wallclock: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn reader(r: impl std::io::Read + Send + 'static, tx: Sender<Ev>, closes: bool) {
    std::thread::spawn(move || {
        for line in BufReader::new(r).lines() {
            let Ok(line) = line else { break };
            let ev = match line.find(PROTO) {
                Some(p) => {
                    if p > 0 {
                        let _ = tx.send(Ev::Out(line[..p].to_string()));
                    }
                    Ev::Proto(line[p + PROTO.len()..].replace("\\n", "\n").replace("\\\\", "\\"))
                }
                None if line.is_empty() => continue,
                None => Ev::Out(line),
            };
            if tx.send(ev).is_err() {
                return;
            }
        }
        if closes {
            let _ = tx.send(Ev::Closed);
        }
    });
}

/// RSS of a process in MB (`ps`).
pub fn rss_mb(pid: u32) -> Option<u64> {
    let out = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok().map(|kb| kb / 1024)
}

enum Wait {
    Msg(String),
    Died(String),
    Timeout,
    Rss(u64),
}

/// The command that starts a worker: `exe` with [`WORKER_FLAG`], `SC4TEST_WALLCLOCK=1` for a wall-clock item, and
/// `AVENUE_WIN32_PARITY=1` in Win32 parity mode. In Mac mode the variable is left as this process has it.
fn worker_command(exe: &Path, wallclock: bool, mode: PlatformMode) -> Command {
    let mut cmd = Command::new(exe);
    if wallclock {
        cmd.env("SC4TEST_WALLCLOCK", "1");
    }
    if mode == PlatformMode::Win32 {
        cmd.env(framework::platform_mode::ENV_VAR, "1");
    }
    cmd.arg(WORKER_FLAG);
    cmd
}

impl Worker {
    fn spawn(exe: &Path, wallclock: bool, mode: PlatformMode) -> Result<Worker, String> {
        let mut child = worker_command(exe, wallclock, mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        let (tx, rx) = channel();
        reader(child.stdout.take().unwrap(), tx.clone(), true);
        reader(child.stderr.take().unwrap(), tx, false);
        let stdin = child.stdin.take();
        Ok(Worker { child, stdin, rx, wallclock })
    }

    /// The next protocol message. `on_result` sees `R` lines and returns true when the timeout
    /// restarts (a case started).
    fn wait(
        &mut self,
        timeout: Duration,
        rss_limit: u64,
        out: &mut Vec<String>,
        mut on_result: impl FnMut(&str) -> bool,
    ) -> Wait {
        let mut deadline = Instant::now() + timeout;
        let mut last_rss = Instant::now();
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Wait::Timeout;
            }
            match self.rx.recv_timeout((deadline - now).min(Duration::from_millis(250))) {
                Ok(Ev::Proto(m)) => match m.strip_prefix("R ") {
                    Some(l) => {
                        if on_result(l) {
                            deadline = Instant::now() + timeout;
                        }
                    }
                    None => return Wait::Msg(m),
                },
                Ok(Ev::Out(l)) => out.push(l),
                Ok(Ev::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    // The panic/abort message on stderr comes after stdout closed.
                    let until = Instant::now() + Duration::from_millis(500);
                    while let Ok(ev) = self.rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                        if let Ev::Out(l) = ev {
                            out.push(l);
                        }
                    }
                    let st = self.child.wait().map_or_else(|e| e.to_string(), |s| s.to_string());
                    return Wait::Died(st);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if last_rss.elapsed() >= Duration::from_millis(500) {
                last_rss = Instant::now();
                if let Some(mb) = rss_mb(self.child.id())
                    && mb > rss_limit
                {
                    return Wait::Rss(mb);
                }
            }
        }
    }
}

/// A worker slot: spawns and boots a worker when empty. Err: the boot failed.
fn ensure_worker(slot: &mut Option<Worker>, cfg: &RunnerConfig, exe: &Path, wallclock: bool) -> Result<(), String> {
    if slot.as_ref().is_some_and(|w| w.wallclock != wallclock) {
        *slot = None; // another clock mode: Worker's Drop ends it
    }
    if slot.is_some() {
        return Ok(());
    }
    let mut w = Worker::spawn(exe, wallclock, cfg.platform_mode)?;
    let mut out = Vec::new();
    let r = match w.wait(cfg.boot_timeout, cfg.rss_limit_mb, &mut out, |_| false) {
        Wait::Msg(m) if m == "READY" => Ok(()),
        Wait::Msg(m) => Err(format!("worker boot: {m}")),
        Wait::Died(s) => {
            Err(format!("worker died while booting ({s}){}", panic_line(&out).map_or_default(|p| format!(": {p}"))))
        }
        Wait::Timeout => Err(format!("worker boot timed out after {:?}", cfg.boot_timeout)),
        Wait::Rss(mb) => Err(format!("worker over {} MB while booting ({mb} MB)", cfg.rss_limit_mb)),
    };
    if r.is_ok() {
        *slot = Some(w);
    } else {
        let _ = w.child.kill();
    }
    r
}

/// Sends one item; returns its result lines, the captured output and how it ended (None: ok).
/// The worker is dropped when it is no longer trusted.
fn run_on(
    slot: &mut Option<Worker>,
    cmd: &str,
    item: &Item,
    cfg: &RunnerConfig,
    exe: &Path,
) -> (Vec<String>, Vec<String>, Option<String>) {
    let mut lines = Vec::new();
    let mut output = Vec::new();
    if let Err(e) = ensure_worker(slot, cfg, exe, item.wallclock) {
        return (lines, output, Some(e));
    }
    let w = slot.as_mut().unwrap();
    let trace = match (&item.trace, cmd) {
        (Some(t), "RUN") => format!("\t{}", slash_path(t)),
        _ => String::new(),
    };
    let sent = w
        .stdin
        .as_mut()
        .map(|s| writeln!(s, "{cmd} {}\t{}{trace}", item.path.display(), item.args).and_then(|()| s.flush()));
    if !matches!(sent, Some(Ok(()))) {
        *slot = None;
        return (lines, output, Some("worker stdin closed".into()));
    }
    let timeout = effective_timeout(cfg.case_timeout, item.timeout_secs);
    let wait = w.wait(timeout, cfg.rss_limit_mb, &mut output, |l| {
        lines.push(l.to_string());
        l.starts_with("start ")
    });
    let (ended, keep) = match wait {
        Wait::Msg(m) if m == "DONE ok" => (None, true),
        Wait::Msg(m) => match m.strip_prefix("DONE FAILED ") {
            Some(f) => (Some(f.to_string()), true),
            None => (Some(m.strip_prefix("DONE ").unwrap_or(&m).to_string()), false),
        },
        Wait::Died(s) => (Some(format!("worker crashed ({s})")), false),
        Wait::Timeout => {
            let _ = w.child.kill();
            (Some(format!("timed out after {}s", timeout.as_secs())), false)
        }
        Wait::Rss(mb) => {
            let _ = w.child.kill();
            (Some(format!("worker over the RSS limit: {mb} MB > {} MB", cfg.rss_limit_mb)), false)
        }
    };
    let keep = keep && rss_mb(w.child.id()).is_none_or(|mb| mb <= cfg.rss_limit_mb);
    if !keep {
        *slot = None;
    }
    (lines, output, ended)
}

/// Lists a family: its `case <name>` lines.
fn list_family(slot: &mut Option<Worker>, item: &Item, cfg: &RunnerConfig, exe: &Path) -> Result<Vec<String>, String> {
    let (lines, output, ended) = run_on(slot, "LIST", item, cfg, exe);
    let names: Vec<String> = lines.iter().filter_map(|l| l.strip_prefix("case ")).map(str::to_string).collect();
    // A family that declares 0 cases (`family <name> 0`) is empty on purpose: scenarios/crawl/ui.lua
    // without `paths:` in the default suite.
    let declared_empty = lines.iter().any(|l| l.starts_with("family ") && l.ends_with(" 0"));
    match ended {
        Some(e) => Err(format!("{e}{}", panic_line(&output).map_or_default(|p| format!(": {p}")))),
        None if names.is_empty() && !declared_empty => Err("no `case` lines (list mode)".into()),
        None => Ok(names),
    }
}

/// The items to run, the skipped cases and the results of items that failed before running
/// (a family that could not be listed).
pub fn plan(cfg: &RunnerConfig, exe: &Path) -> (Vec<Item>, Vec<CaseResult>, Vec<CaseResult>, usize) {
    let (mut items, mut skipped, mut failed, mut filtered) = (Vec::new(), Vec::new(), Vec::new(), 0);
    let mut lister: Option<Worker> = None;
    let extra = cfg.script_args.join(" ");
    for root in &cfg.scenario_dirs {
        let root = &root.canonicalize().unwrap_or_else(|_| root.clone());
        let skips = std::fs::read_to_string(root.join("port_skips.txt")).map_or_default(|t| parse_skips(&t));
        let mut files = Vec::new();
        walk(root, &mut files);
        for path in files {
            let rel = slash_path(path.strip_prefix(root).unwrap_or(&path));
            let src = std::fs::read_to_string(&path).unwrap_or_default();
            let wallclock = wants_wallclock(&src);
            let timeout_secs = scenario_timeout_secs(&src);
            if !is_family(&src) {
                if !keep(cfg, &[&rel]) {
                    filtered += 1;
                } else if let Some(r) = skip_reason(&skips, &[&rel]) {
                    skipped.push(CaseResult {
                        name: rel.clone(),
                        verdict: Verdict::Skip(r.to_string()),
                        output: vec![],
                    });
                } else {
                    items.push(Item {
                        path: path.clone(),
                        rel: rel.clone(),
                        args: extra.clone(),
                        case: None,
                        trace: None,
                        wallclock,
                        timeout_secs,
                        case_skips: skips.clone(),
                    });
                }
                continue;
            }
            let fam = Item {
                path: path.clone(),
                rel: rel.clone(),
                args: extra.clone(),
                case: None,
                trace: None,
                wallclock: false,
                timeout_secs: None,
                case_skips: Vec::new(),
            };
            let names = match list_family(&mut lister, &fam, cfg, exe) {
                Ok(n) => n,
                Err(e) => {
                    failed.push(CaseResult {
                        name: rel.clone(),
                        verdict: Verdict::Failed(format!("listing the family: {e}")),
                        output: vec![],
                    });
                    continue;
                }
            };
            let n = cfg.limit.unwrap_or(names.len()).min(names.len());
            filtered += names.len() - n;
            for (i, name) in names.into_iter().take(n).enumerate() {
                if !keep(cfg, &[&rel, &name]) {
                    filtered += 1;
                } else if let Some(r) = skip_reason(&skips, &[&rel, &name]) {
                    skipped.push(CaseResult { name, verdict: Verdict::Skip(r.to_string()), output: vec![] });
                } else {
                    let args = format!("from:{} limit:1{}{}", i + 1, if extra.is_empty() { "" } else { " " }, extra);
                    items.push(Item {
                        path: path.clone(),
                        rel: rel.clone(),
                        args,
                        case: Some(name),
                        trace: None,
                        wallclock,
                        timeout_secs,
                        case_skips: Vec::new(),
                    });
                }
            }
        }
    }
    if let Some(dir) = &cfg.trace_dir {
        for it in &mut items {
            it.trace = Some(dir.join(trace_name(it.case.as_deref(), &it.rel)));
        }
    }
    (items, skipped, failed, filtered)
}

/// `--trace`: `DIR/plan.txt` (module doc).
fn write_plan(dir: &Path, items: &[Item], skipped: &[CaseResult], failed: &[CaseResult]) {
    let one = |s: &str| s.replace(['\t', '\n'], " ");
    let mut t = String::new();
    for i in items {
        let sub = i.trace.as_ref().and_then(|p| p.file_name()).map_or_default(|n| n.to_string_lossy().into_owned());
        let _ = writeln!(t, "run\t{sub}\t{}\t{}\t{}", i.path.display(), i.args, i.case.as_deref().unwrap_or(&i.rel));
    }
    for r in skipped.iter().chain(failed) {
        let (kind, why) = match &r.verdict {
            Verdict::Skip(w) => ("skip", w.as_str()),
            Verdict::Failed(m) => ("fail", m.as_str()),
            Verdict::Ok => continue,
        };
        let _ = writeln!(t, "{kind}\t{}\t{}", r.name, one(why));
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join("plan.txt"), t);
}

/// Runs `items` over `cfg.jobs` workers.
pub fn run_pool(
    items: Vec<Item>,
    cfg: &RunnerConfig,
    exe: &Path,
    mut on_result: impl FnMut(&CaseResult),
) -> Vec<CaseResult> {
    let queue = Arc::new(Mutex::new(items.into_iter().collect::<VecDeque<_>>()));
    let (tx, rx) = channel::<Vec<CaseResult>>();
    let mut handles = Vec::new();
    for _ in 0..cfg.jobs.max(1) {
        let (queue, tx, cfg, exe) = (queue.clone(), tx.clone(), cfg.clone(), exe.to_path_buf());
        handles.push(std::thread::spawn(move || {
            let mut slot: Option<Worker> = None;
            let mut ran = 0usize;
            loop {
                let Some(item) = queue.lock().unwrap().pop_front() else { break };
                if slot.is_none() {
                    ran = 0;
                }
                if ran >= cfg.worker_items {
                    slot = None; // Worker's Drop: stdin closed, the worker exits
                    ran = 0;
                }
                ran += 1;
                let (mut lines, mut output, mut ended) = run_on(&mut slot, "RUN", &item, &cfg, &exe);
                if never_ran_after_a_bad_reset(&lines, ended.as_deref()) {
                    // The item before left the game where reset cannot bring it back (the UI
                    // crawler's cases can): that is not this item's failure. Once more, on a new worker.
                    (lines, output, ended) = run_on(&mut slot, "RUN", &item, &cfg, &exe);
                }
                if let Some(t) = &item.trace {
                    let tail = panic_line(&output).map_or_default(|p| format!(": {p}"));
                    let how = ended.as_deref().map_or_else(|| "ok".into(), |e| format!("{e}{tail}"));
                    let _ = std::fs::create_dir_all(t);
                    let _ = std::fs::write(t.join("port.txt"), format!("ended {}\n", how.replace('\n', " ")));
                }
                let mut rs = fold_results(&item.rel, item.case.as_deref(), &lines, &output, ended.as_deref());
                skip_named_cases(&mut rs, &item.case_skips);
                if tx.send(rs).is_err() {
                    break;
                }
            }
        }));
    }
    drop(tx);
    let mut out = Vec::new();
    for rs in rx {
        for r in rs {
            on_result(&r);
            out.push(r);
        }
    }
    for h in handles {
        let _ = h.join();
    }
    out
}

/// The worker could not reset before the item (the previous item's state): no result line came.
pub fn never_ran_after_a_bad_reset(lines: &[String], ended: Option<&str>) -> bool {
    lines.is_empty() && ended.is_some_and(|e| e.starts_with("BAD reset failed"))
}

fn print_result(r: &CaseResult) {
    match &r.verdict {
        Verdict::Ok => println!("test {} ... ok", r.name),
        Verdict::Skip(why) => println!("test {} ... ignored, {why}", r.name),
        Verdict::Failed(_) => println!("test {} ... FAILED", r.name),
    }
}

/// Removes the result directories of workers that are gone (a killed or aborted worker cannot).
fn remove_stale_result_dirs(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let alive = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// The parent: plans, runs, prints libtest lines. Returns the exit code and every result.
pub fn parent_main(cfg: &RunnerConfig, exe: &Path) -> (i32, Vec<CaseResult>) {
    let started = Instant::now();
    if cfg.platform_mode == PlatformMode::Win32 {
        println!("platform mode: win32 (every worker starts with {}=1)", framework::platform_mode::ENV_VAR);
    }
    remove_stale_result_dirs(&cfg.result_dir);
    let (items, skipped, failed, filtered) = plan(cfg, exe);
    if let Some(dir) = &cfg.trace_dir {
        write_plan(dir, &items, &skipped, &failed);
    }
    if cfg.list_recordings {
        // The repository is the parent of the scenario directory the items were found in.
        let repo = cfg
            .scenario_dirs
            .first()
            .and_then(|d| d.canonicalize().ok())
            .and_then(|d| d.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        crate::recording::report(&items, &repo, cfg.request_all);
        return (0, vec![]);
    }
    if cfg.list {
        for i in &items {
            println!("{}: test", i.case.as_deref().unwrap_or(&i.rel));
        }
        return (0, vec![]);
    }
    println!("\nrunning {} tests", items.len() + skipped.len() + failed.len());
    let mut results: Vec<CaseResult> = Vec::new();
    for r in skipped.iter().chain(failed.iter()) {
        print_result(r);
        results.push(r.clone());
    }
    results.extend(run_pool(items, cfg, exe, print_result));
    let failures: Vec<&CaseResult> = results.iter().filter(|r| matches!(r.verdict, Verdict::Failed(_))).collect();
    let passed = results.iter().filter(|r| r.verdict == Verdict::Ok).count();
    let ignored = results.iter().filter(|r| matches!(r.verdict, Verdict::Skip(_))).count();
    if !failures.is_empty() {
        println!("\nfailures:\n");
        for r in &failures {
            println!("---- {} stdout ----", r.name);
            // The last lines only: the game is verbose.
            let from = r.output.len().saturating_sub(30);
            for l in &r.output[from..] {
                println!("{l}");
            }
            if let Verdict::Failed(m) = &r.verdict {
                println!("{m}");
            }
            println!();
        }
        println!("failures:");
        for r in &failures {
            println!("    {}", r.name);
        }
    }
    remove_stale_result_dirs(&cfg.result_dir);
    // Under AVENUE_NO_SKIP (the merge gate) a skipped case is not a pass: it fails the run, by name.
    let skips_fail = ignored > 0 && crate::skips_fail();
    if skips_fail {
        println!("\n{ignored} case(s) skipped while {} is set (a skip fails this run):", crate::NO_SKIP_ENV);
        for r in results.iter().filter(|r| matches!(r.verdict, Verdict::Skip(_))) {
            println!("    {}", r.name);
        }
    }
    // A case that ran no expect on the port only records values for the comparison with the original (sc4diff):
    // it is counted in `passed` but listed apart so a green run does not overstate what was checked. It is not a
    // pass either (B0522): it fails the run, whatever the environment, unless its script declares it dump-only.
    let unchecked: Vec<&CaseResult> = results.iter().filter(|r| ran_no_check(r)).collect();
    let unchecked_fail = !unchecked.is_empty();
    let code = exit_code(&results, crate::skips_fail());
    if unchecked_fail {
        println!(
            "\n{} case(s) ran no expect and compared nothing with the original (an unchecked case fails this \
             run; a case that only records values says so with dump_only(reason)):",
            unchecked.len()
        );
        for r in &unchecked {
            println!("    {}", r.name);
        }
    }
    let ok = code == 0;
    let unchecked = unchecked.len();
    if unchecked > 0 || ignored > 0 {
        println!(
            "\nof {passed} passed, {unchecked} ran no expect (checked only by a comparison with the original); {ignored} ignored (skip)"
        );
    }
    println!(
        "\ntest result: {}. {passed} passed; {} failed; {ignored} ignored; 0 measured; {filtered} filtered out; finished in {:.2}s\n",
        if ok { "ok" } else { "FAILED" },
        failures.len(),
        started.elapsed().as_secs_f64()
    );
    (code, results)
}

#[cfg(test)]
mod tests;
