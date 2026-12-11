//! The Lua scenario suite on the real game (harness = false): `cargo test --release -p av-test
//! --test scenarios [-- FILTER] [--limit N] [--jobs K] [--arg key:value] [--scenarios DIR]...`.
//! Defaults to the repository's `scenarios/`. Without the game data (or in a debug build) the whole
//! suite is reported as one ignored test, a failure under `AVENUE_NO_SKIP` (the merge gate); a case
//! skipped by `port_skips.txt` or by its scenario is an ignored case, likewise a failure under it.

/// The name the whole suite is reported under when it cannot run here.
const SUITE: &str = "scenarios (the whole Lua suite)";

fn main() {
    let worker = std::env::args().any(|a| a == av_test::runner::WORKER_FLAG);
    // The suite is meant for release builds. A plain `cargo test -p av-test` would otherwise run all of
    // it at opt-level 0, which takes many times longer and loads the machine. SC4TEST_DEBUG_SCENARIOS=1
    // overrides this.
    if cfg!(debug_assertions) && !worker && std::env::var_os("SC4TEST_DEBUG_SCENARIOS").is_none() {
        av_test::skip_binary(&[SUITE], "debug build (run with --release)");
    }
    // At most AVENUE_HEAVY_SLOTS (default 2) suites at once on this machine, across every worktree.
    let _slot = (!worker).then(heavy_slot);
    let Some(gd) = av_test::game_data() else {
        if worker {
            return;
        }
        av_test::skip_binary(&[SUITE], "no GameData");
    };
    // SAFETY: before any other thread exists.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // Pin the timezone to UTC so test runs are deterministic, matching the e2e harness's deterministic mode.
    // SAFETY: before any other thread exists.
    unsafe { std::env::set_var("TZ", "UTC") };
    let cfg = av_test::runner::RunnerConfig { scenario_dirs: vec!["../../scenarios".into()], ..Default::default() };
    av_test::runner::main(cfg, av_test::KernelHost::boot)
}

/// Takes one of the machine-wide heavy-run slots ($TMPDIR/sc4-heavy-<i>.lock, flock), waiting until one
/// frees. Several agents each starting a suite with its own workers used to overload the machine. The
/// lock is released when the returned file is dropped (or the process dies).
fn heavy_slot() -> std::fs::File {
    let n: usize = std::env::var("AVENUE_HEAVY_SLOTS").ok().and_then(|v| v.parse().ok()).unwrap_or(2).max(1);
    let dir = std::env::temp_dir();
    let mut waited = false;
    loop {
        for i in 0..n {
            let path = dir.join(format!("sc4-heavy-{i}.lock"));
            if let Ok(f) = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&path) {
                // std's try_lock: flock(LOCK_EX | LOCK_NB) on Unix, LockFileEx on Windows; never blocks.
                if f.try_lock().is_ok() {
                    return f;
                }
            }
        }
        if !waited {
            eprintln!("scenarios: waiting for a free heavy-run slot ({n} in use)");
            waited = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
}
