//! The Lua runner on a fake host (harness = false, no game): the parent lists a family, runs each
//! case in a worker, turns result lines into verdicts, applies `port_skips.txt`, and goes on after a
//! worker that panics, aborts (what a Rust panic inside a Lua C function does) or hangs; and every
//! item runs in its own process by default, so state an item leaves behind (that `Host::reset`
//! does not clear) never reaches the next one.
//!
//! The fake "scripts" in tests/fake/ are not Lua: `run_family(<name>)` makes a family and each
//! `case <name> <ok|fail|skip|panic|abort|hang|dirty|check>` line is one case. `dirty` sets
//! process-global state that `reset` leaves alone (as the game's leaked state: after
//! `kensington.load`, `regress.new_city_schedule` fails in the same worker), `check` fails if it
//! is set.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use av_test::runner::{self, Host, RunnerConfig, Verdict};

/// Process-global state `reset` does not clear (the `dirty` / `check` cases).
static DIRTY: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct FakeHost {
    out: Option<std::fs::File>,
    ops: std::collections::VecDeque<(String, String)>,
}

impl FakeHost {
    fn emit(&mut self, l: &str) {
        let f = self.out.as_mut().unwrap();
        writeln!(f, "{l}").unwrap();
        f.flush().unwrap();
    }
}

impl Host for FakeHost {
    fn reset(&mut self) -> Result<(), String> {
        self.ops.clear();
        Ok(())
    }

    fn start(&mut self, path: &Path, args: &str) -> Result<(), String> {
        let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let arg = |k: &str| args.split(' ').find_map(|t| t.strip_prefix(k).map(str::to_string));
        self.out = Some(std::fs::File::create(arg("result:").unwrap()).map_err(|e| e.to_string())?);
        let family =
            src.lines().find_map(|l| l.strip_prefix("run_family(").map(|r| r.trim_end_matches(')').to_string()));
        let cases: Vec<(String, String)> = src
            .lines()
            .filter_map(|l| l.strip_prefix("case "))
            .map(|l| {
                let (n, a) = l.split_once(' ').unwrap();
                (family.as_ref().map(|f| format!("{f}.{n}")).unwrap_or(n.to_string()), a.to_string())
            })
            .collect();
        if let Some(f) = &family {
            self.emit(&format!("family {f} {}", cases.len()));
        }
        if args.split(' ').any(|t| t == "list") {
            for (n, _) in &cases {
                self.emit(&format!("case {n}"));
            }
            self.emit("done 0 0 0");
            return Ok(());
        }
        let from: usize = arg("from:").and_then(|v| v.parse().ok()).unwrap_or(1);
        let limit: usize = arg("limit:").and_then(|v| v.parse().ok()).unwrap_or(cases.len());
        self.ops = cases.into_iter().skip(from - 1).take(limit).collect();
        self.ops.push_back(("-".into(), "done".into()));
        Ok(())
    }

    fn step(&mut self) -> bool {
        let Some((name, act)) = self.ops.pop_front() else { return false };
        if act != "done" {
            self.emit(&format!("start {name}"));
        }
        match act.as_str() {
            "check" if DIRTY.load(Ordering::SeqCst) => {
                self.emit(&format!("fail {name} 3 state left by an earlier item"));
            }
            "ok" | "check" => self.emit(&format!("ok {name}")),
            "fail" => self.emit(&format!("fail {name} 5 it failed")),
            "skip" => self.emit(&format!("skip {name} no date")),
            "dirty" => {
                DIRTY.store(true, Ordering::SeqCst);
                self.emit(&format!("ok {name}"));
            }
            "panic" => panic!("fake panic in {name}"),
            "abort" => {
                eprintln!("thread 'game' panicked at fake.rs:1:1:\nfake abort in {name}");
                std::process::abort();
            }
            "hang" => loop {
                std::thread::sleep(Duration::from_millis(50));
            },
            _ => {
                self.emit("done 0 0 0");
                return false;
            }
        }
        true
    }
}

fn main() {
    let cfg = RunnerConfig {
        scenario_dirs: vec!["tests/fake".into()],
        jobs: 2,
        case_timeout: Duration::from_secs(3),
        boot_timeout: Duration::from_secs(20),
        ..Default::default()
    };
    if std::env::args().any(|a| a == runner::WORKER_FLAG) {
        runner::main(cfg, || Ok(FakeHost::default()));
    }
    // The parent's verdicts below assume a plain run; the AVENUE_NO_SKIP check at the end sets it itself.
    // SAFETY: before any other thread of this process exists.
    unsafe { std::env::remove_var(av_test::NO_SKIP_ENV) };
    let exe = std::env::current_exe().unwrap();
    let (code, results) = runner::parent_main(&cfg, &exe);
    let get = |n: &str| {
        results.iter().find(|r| r.name == n).map_or_else(|| panic!("no result for {n}"), |r| r.verdict.clone())
    };
    let failed_with = |n: &str, part: &str| matches!(get(n), Verdict::Failed(m) if m.contains(part));
    assert_eq!(code, 101);
    assert_eq!(get("fam.a"), Verdict::Ok);
    assert!(failed_with("fam.b", "fam.lua:5: it failed"), "{:?}", get("fam.b"));
    assert!(failed_with("fam.c", "fake abort in fam.c"), "{:?}", get("fam.c"));
    assert_eq!(get("fam.d"), Verdict::Ok, "the runner goes on after an abort");
    assert!(failed_with("fam.e", "timed out"), "{:?}", get("fam.e"));
    assert!(failed_with("fam.f", "fake panic in fam.f"), "{:?}", get("fam.f"));
    assert_eq!(get("fam.g"), Verdict::Skip("skipped by the list".into()));
    assert_eq!(get("one.x"), Verdict::Ok);
    assert_eq!(get("one.y"), Verdict::Skip("no date".into()));
    assert_eq!(get("leak.dirty"), Verdict::Ok);
    assert_eq!(get("leak.check"), Verdict::Ok);
    // B0598: a case of a whole script (no run_family) that port_skips.txt names still runs with the script, since
    // the cases after it start from the state it leaves; its verdict is the skip, and one that passed says so.
    assert_eq!(get("whole.first"), Verdict::Skip("B1: differs from the recording".into()));
    assert_eq!(get("whole.first_more"), Verdict::Ok, "a line names a case of a whole script by its full name");
    assert_eq!(get("whole.second"), Verdict::Ok, "the cases after a named case run");
    assert_eq!(get("whole.third"), Verdict::Skip("B2: fixed since (it passed: its line can go)".into()));
    assert_eq!(results.len(), 15);

    // Isolation, on one job so `leak.dirty` runs right before `leak.check`: with the default
    // (one process per item) the check passes; a worker reused for both items fails it.
    let one_job = RunnerConfig { jobs: 1, filters: vec!["leak.lua".into()], ..cfg.clone() };
    assert_eq!(one_job.worker_items, 1, "per-item isolation is the default");
    let (code, results) = runner::parent_main(&one_job, &exe);
    let check = results.iter().find(|r| r.name == "leak.check").map(|r| r.verdict.clone());
    assert_eq!((code, check), (0, Some(Verdict::Ok)), "a fresh worker per item sees no earlier state");
    let reused = RunnerConfig { worker_items: 2, ..one_job };
    let (code, results) = runner::parent_main(&reused, &exe);
    let check = results.iter().find(|r| r.name == "leak.check").map(|r| r.verdict.clone());
    assert!(
        code == 101 && matches!(&check, Some(Verdict::Failed(m)) if m.contains("state left by an earlier item")),
        "a reused worker must leak (or this test proves nothing): {check:?}"
    );
    // A skipped case (one.y): ignored in a plain run, a failure of the run under AVENUE_NO_SKIP (the merge
    // gate), so a gate step never passes with a case that did not run.
    let one = RunnerConfig { jobs: 1, filters: vec!["one.lua".into()], ..cfg.clone() };
    let (code, results) = runner::parent_main(&one, &exe);
    assert_eq!((code, results.len()), (0, 2), "a skip alone passes a plain run");
    // SAFETY: parent_main has joined its pool threads; the pipe readers it may leave behind only read lines,
    // never the environment.
    unsafe { std::env::set_var(av_test::NO_SKIP_ENV, "1") };
    let (code, results) = runner::parent_main(&one, &exe);
    // SAFETY: as above.
    unsafe { std::env::remove_var(av_test::NO_SKIP_ENV) };
    assert_eq!(code, 101, "a skip fails the run under AVENUE_NO_SKIP");
    assert_eq!(
        results.iter().find(|r| r.name == "one.y").map(|r| r.verdict.clone()),
        Some(Verdict::Skip("no date".into()))
    );
    println!(
        "fake_runner: every verdict as expected\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
    );
}
