//! One game per test, in a child process of the test binary.
//!
//! The parent (the `#[test]` thread under `cargo test`) waits for a slot, starts its own
//! executable again with the test's name and `SC4E2E_CHILD=1`, and fails with the tail of the
//! child's log when the child fails, panics, hangs past the timeout or is killed. The child boots
//! the game on a 64 MB-stack thread, runs the body, and ends with `_exit` (the game thread's TLS
//! destructors crash after cSCLua::Close; tests/contract_demolish.rs does the same). A panic in
//! the body is caught, the window tree is printed, and the exit code says it.
//!
//! This function is the one place that knows the process shape: a fork server would replace
//! `parent` and `child` and nothing else.
//!
//! A child that needs a template nobody has grown yet starts one more process, a grower
//! ([`grow_template`]): the same test again, which plays the template's recipe instead of the body.
//!
//! Environment: `SC4E2E_TIMEOUT_S` (child wall time, default 900), `SC4E2E_SLOTS` (games at once,
//! default 2; each holds ~1 GB), `SC4E2E_KEEP_LOG=1` (print the child's log on success too).

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::game::Game;
use crate::templates::Template;

pub const CHILD_ENV: &str = "SC4E2E_CHILD";

static BEFORE_BOOT: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Registers `f` to run in the child just before the game boots (port-only tooling: a test that
/// needs the process environment prepared first, e.g. the mod folders `AVENUE_MODS` /
/// `AVENUE_MODS_SETTINGS`, which the boot reads once). Call it first in the test function; in the
/// parent it only stores the function.
pub fn before_boot(f: fn()) {
    let _ = BEFORE_BOOT.set(f);
}

/// The line a child prints when its body passed (the child ends with `_exit`, before libtest's
/// summary).
const CHILD_OK: &str = "av-e2e child passed:";

/// The start of an error that skips the test instead of failing it ([`skip`]).
const SKIP_MARK: &str = "av-e2e skip: ";

/// An error for a test body that cannot run here (a fixture missing from the checkout): the child
/// reports `skip <test>: <reason>` and exits successfully. The parent prints that line and passes
/// the test (libtest has no runtime skip), or fails it under `AVENUE_NO_SKIP` (`av_test::skips_fail`,
/// set by the merge gate), so a gate never passes a test that did not run.
pub fn skip(reason: impl Into<String>) -> String {
    format!("{SKIP_MARK}{}", reason.into())
}

/// The reason of an error made by [`skip`], `None` for any other error.
fn skip_reason(e: &str) -> Option<&str> {
    e.strip_prefix(SKIP_MARK)
}

/// Where the logs, reports and shots of the tests go: `<target>/av-e2e/<sub>`.
pub fn out_dir(sub: &str) -> PathBuf {
    // The test binary is `<target>/<profile>/deps/<name>`: no compile-time path (av_test build_hygiene).
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| {
        let exe = std::env::current_exe().expect("test binary");
        exe.ancestors().nth(3).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("../../target"))
    });
    let dir = target.join("av-e2e").join(sub);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Splits a test's full path (`module_path!()` and the function name, `crate::module::test`)
/// into the name libtest selects it by (the path without the crate: all test files share one
/// binary, so the module is part of it) and the test's own name (the last segment), which names
/// its log and artifacts.
fn split_test_path(path: &'static str) -> (&'static str, &'static str) {
    let filter = path.split_once("::").map_or(path, |(_, rest)| rest);
    let name = path.rsplit_once("::").map_or(path, |(_, name)| name);
    (filter, name)
}

/// Runs `body` on a booted game in a child process (see the module doc). `path` is the test's
/// full path, `concat!(module_path!(), "::", "<test>")`. Called by `e2e_test!`.
pub fn run<F>(path: &'static str, body: F)
where
    F: FnOnce(&mut Game) -> Result<(), String> + Send + 'static,
{
    let (filter, name) = split_test_path(path);
    if std::env::var_os(CHILD_ENV).is_none() {
        parent_with(filter, name, name, &[]);
    } else {
        child(name, body);
    }
}

/// [`run`] for a game that boots with the HTML HUD of `theme` over it (`av_test::UiMode::Html`): the child is
/// started with `SC4TEST_HTML_UI=<theme>`, which the kernel's default options read.
pub fn run_ui<F>(path: &'static str, theme: &'static str, body: F)
where
    F: FnOnce(&mut Game) -> Result<(), String> + Send + 'static,
{
    let (filter, name) = split_test_path(path);
    if std::env::var_os(CHILD_ENV).is_none() {
        parent_with(filter, name, name, &[("SC4TEST_HTML_UI", theme)]);
    } else {
        child(name, body);
    }
}

fn env_num(key: &str, default: u64) -> u64 {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Waits for a free game slot: an exclusive lock on `slots/<n>` (released when the file closes,
/// so a killed test never leaks one). None (no limit) when a slot file cannot be opened.
fn take_slot() -> Option<std::fs::File> {
    let n = env_num("SC4E2E_SLOTS", 2).max(1);
    let dir = out_dir("slots");
    loop {
        for i in 0..n {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(format!("{i}")))
                .ok()?;
            if f.try_lock().is_ok() {
                return Some(f);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Waits for `child` at most `SC4E2E_TIMEOUT_S`; None when it ran past it (then it is killed).
fn wait_with_timeout(child: &mut std::process::Child) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(env_num("SC4E2E_TIMEOUT_S", 900));
    loop {
        match child.try_wait().expect("child state") {
            Some(st) => return Some(st),
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Starts the child for the test libtest selects by `filter`, waits for it and fails the test when
/// the child failed. `log` names the log file; `envs` is extra environment. True when the test was
/// skipped (no game data, or the child skipped it).
fn parent_with(filter: &'static str, name: &'static str, log: &str, envs: &[(&str, &str)]) -> bool {
    if av_test::game_data().is_none() {
        eprintln!("skip {name}: no GameData (AVENUE_GAMEDATA or the Steam install)");
        return true;
    }
    let _slot = take_slot();
    let log_path = out_dir("logs").join(format!("{log}.log"));
    let log = std::fs::File::create(&log_path).expect("the child's log file");
    let log2 = log.try_clone().expect("the log handle");
    let mut child = std::process::Command::new(std::env::current_exe().expect("test binary"))
        // --include-ignored: the parent runs only when the test was selected (an ignored test run
        // with --ignored too); without it the child of an ignored test ran nothing and passed.
        .args([filter, "--exact", "--include-ignored", "--nocapture", "--test-threads", "1"])
        .env(CHILD_ENV, "1")
        .envs(envs.iter().copied())
        .stdout(log)
        .stderr(log2)
        .spawn()
        .expect("child test process");
    let Some(status) = wait_with_timeout(&mut child) else {
        let text = std::fs::read_to_string(&log_path).unwrap_or_default();
        panic!(
            "{name}: the game child ran past SC4E2E_TIMEOUT_S and was killed; log {}:\n{}",
            log_path.display(),
            tail(&text, 60)
        );
    };
    let text = std::fs::read_to_string(&log_path).unwrap_or_default();
    if !status.success() {
        panic!("{name}: the game child failed ({status}); log {}:\n{}", log_path.display(), tail(&text, 80));
    }
    // A child that ran no test (filtered out) must not count as a pass.
    let passed = text.contains(&format!("{CHILD_OK} {name}"));
    let skipped = !passed && text.contains(&format!("skip {name}"));
    if !passed && !skipped {
        panic!("{name}: the game child ran no test; log {}:\n{}", log_path.display(), tail(&text, 40));
    }
    if skipped {
        let line = text.lines().find(|l| l.starts_with(&format!("skip {name}"))).unwrap_or_default();
        assert!(
            !av_test::skips_fail(),
            "{name}: the test skipped itself ({line}) and {} is set: a skip does not pass this run; log {}",
            av_test::NO_SKIP_ENV,
            log_path.display()
        );
        eprintln!("{line}");
    }
    if std::env::var_os("SC4E2E_KEEP_LOG").is_some() {
        eprintln!("{}", tail(&text, 200));
    }
    skipped
}

static TEST_NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The name of the test this child process runs ("unknown" outside a child).
pub fn current_test_name() -> &'static str {
    TEST_NAME.get().copied().unwrap_or("unknown")
}

/// The template a grower plays instead of the test body (its city name, [`grow_template`]).
pub const GROW_TEMPLATE_ENV: &str = "SC4E2E_GROW_TEMPLATE";

/// Grows template `t` in a process of its own and waits for it: the test binary again, with this
/// child's arguments (so the same test is selected) and `SC4E2E_GROW_TEMPLATE`, with which the
/// child boots a game, plays the template's recipe and stores the city (`Game::generate_template`)
/// instead of running the test body. The caller then loads the stored file like every later test
/// (`Game::load_template`). Its log is `logs/template-<city>.log`.
pub(crate) fn grow_template(t: Template) -> Result<(), String> {
    let log_path = out_dir("logs").join(format!("template-{}.log", t.city_name()));
    let log = std::fs::File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("the test binary: {e}"))?;
    let mut grower = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(GROW_TEMPLATE_ENV, t.city_name())
        .stdout(log)
        .stderr(log2)
        .spawn()
        .map_err(|e| format!("the template grower: {e}"))?;
    let status = wait_with_timeout(&mut grower);
    let text = std::fs::read_to_string(&log_path).unwrap_or_default();
    match status {
        Some(st) if st.success() => Ok(()),
        Some(st) => {
            Err(format!("growing template {t:?} failed ({st}); log {}:\n{}", log_path.display(), tail(&text, 40)))
        }
        None => Err(format!(
            "growing template {t:?} ran past SC4E2E_TIMEOUT_S and was killed; log {}:\n{}",
            log_path.display(),
            tail(&text, 40)
        )),
    }
}

fn child<F>(name: &'static str, body: F) -> !
where
    F: FnOnce(&mut Game) -> Result<(), String> + Send + 'static,
{
    let _ = TEST_NAME.set(name);
    // A grower plays the template's recipe on a game of the plain environment: no test's
    // `before_boot`, no test body.
    let grow = std::env::var(GROW_TEMPLATE_ENV).ok().and_then(|n| Template::from_city_name(&n));
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip {name}: no GameData");
        // SAFETY: ends the child at once.
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe {
        std::env::set_var("AVENUE_GAMEDATA", &gd);
        std::env::set_var("TZ", "UTC");
    }
    let mods_root = std::env::temp_dir().join(format!("av-e2e-mods-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&mods_root);
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                // Empty mod folders of this process: what another test's game wrote into the run's shared
                // settings folder (choices.toml, <id>.toml) never reaches this one. A `before_boot` may name others.
                std::fs::create_dir_all(mods_root.join("ModSettings")).map_err(|e| format!("mod folders: {e}"))?;
                // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
                unsafe {
                    std::env::set_var("AVENUE_MODS", mods_root.join("Mods"));
                    std::env::set_var("AVENUE_MODS_SETTINGS", mods_root.join("ModSettings"));
                }
                if let Some(t) = grow {
                    return Game::boot_named(name)?.generate_template(t);
                }
                // Wipe a dir inherited from a recycled pid now, so the boot keeps what `before_boot` stages.
                av_test::discard_inherited_user_dir(&av_test::KernelConfig::default().user_dir);
                if let Some(f) = BEFORE_BOOT.get() {
                    f();
                }
                let mut g = Game::boot_named(name)?;
                let r = body(&mut g);
                match r {
                    Ok(()) => g.finish(),
                    Err(e) if skip_reason(&e).is_some() => Err(e),
                    Err(e) => Err(g.explain(&e)),
                }
            }));
            let code = match run {
                Ok(Ok(())) => {
                    eprintln!("{CHILD_OK} {name}");
                    0
                }
                Ok(Err(e)) => match skip_reason(&e) {
                    Some(why) => {
                        eprintln!("skip {name}: {why}");
                        0
                    }
                    None => {
                        eprintln!("{name}: {e}");
                        1
                    }
                },
                Err(_) => {
                    // The panic message and backtrace are already on stderr (the hook). The tree
                    // may itself fail mid-panic; then there is none.
                    let tree =
                        std::panic::catch_unwind(av_test::ui::tree_text).unwrap_or_else(|_| "(no window tree)".into());
                    eprintln!("{name}: PANIC in the game; window tree at the panic:\n{tree}");
                    101
                }
            };
            let _ = std::fs::remove_dir_all(&mods_root);
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors.
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}

/// The variant a child of [`run_variants`] runs (`SC4E2E_VARIANT`).
pub const VARIANT_ENV: &str = "SC4E2E_VARIANT";

/// Runs `body` once per variant, each in its own fresh child process (so the two runs start from
/// the same process state: the allocation arena, the shuffle engine, the user dir), passing the
/// variant name; each run returns a text (e.g. a snapshot's Debug), written to
/// `artifacts/<test>/<variant>.txt`. The parent fails when the texts differ, with the first
/// differing lines. Called by `e2e_compare!`.
pub fn run_variants<F>(path: &'static str, variants: &'static [&'static str], body: F)
where
    F: FnOnce(&mut Game, &str) -> Result<String, String> + Send + 'static,
{
    run_variants_within(path, variants, &[], body);
}

/// One line of a variant's text split into its field name and number: `    crime_sum: 14704,`
/// gives `("crime_sum", 14704.0)`. None for a line that is not a single numeric field.
fn numeric_field(line: &str) -> Option<(&str, f64)> {
    let (key, value) = line.trim().split_once(": ")?;
    Some((key, value.trim_end_matches(',').parse().ok()?))
}

/// The line pairs of `a` and `b` that count as a difference: every pair of unequal lines, except
/// a pair holding the same numeric field named in `within` whose two values are at most that
/// fraction of the larger one apart. A text with more lines than the other differs in each line
/// the other lacks.
fn differing_lines<'a>(a: &'a str, b: &'a str, within: &[(&str, f64)]) -> Vec<(&'a str, &'a str)> {
    let close = |x: &str, y: &str| {
        let (Some((kx, vx)), Some((ky, vy))) = (numeric_field(x), numeric_field(y)) else { return false };
        kx == ky && within.iter().any(|(k, bound)| *k == kx && (vx - vy).abs() <= bound * vx.abs().max(vy.abs()))
    };
    let (mut la, mut lb) = (a.lines(), b.lines());
    let mut out = Vec::new();
    loop {
        match (la.next(), lb.next()) {
            (None, None) => return out,
            (x, y) => {
                let (x, y) = (x.unwrap_or("<no line>"), y.unwrap_or("<no line>"));
                if x != y && !close(x, y) {
                    out.push((x, y));
                }
            }
        }
    }
}

/// [`run_variants`] with a relative tolerance for named numeric fields: `within` pairs a field
/// name of the text (the name before the colon of a `name: number,` line, wherever it appears)
/// with the largest fraction its values may be apart. Every other line must be equal.
pub fn run_variants_within<F>(
    path: &'static str,
    variants: &'static [&'static str],
    within: &'static [(&'static str, f64)],
    body: F,
) where
    F: FnOnce(&mut Game, &str) -> Result<String, String> + Send + 'static,
{
    let Some(texts) = variant_texts(path, variants, body) else { return };
    let (_, name) = split_test_path(path);
    for (i, t) in texts.iter().enumerate().skip(1) {
        let diff = differing_lines(&texts[0], t, within);
        if !diff.is_empty() {
            let shown: Vec<String> =
                diff.iter().take(20).map(|(a, b)| format!("  {}: {a}\n  {}: {b}", variants[0], variants[i])).collect();
            panic!(
                "{name}: variants {} and {} differ ({} vs {} lines):\n{}",
                variants[0],
                variants[i],
                texts[0].lines().count(),
                t.lines().count(),
                shown.join("\n")
            );
        }
    }
}

/// Runs `body` once per variant like [`run_variants`] and returns the variants' texts in order,
/// without comparing them: for a test that asserts how its variants differ. None when there is
/// no game data or a variant skipped (the test then passes as skipped); a child process runs its
/// variant and exits.
pub fn variant_texts<F>(path: &'static str, variants: &'static [&'static str], body: F) -> Option<Vec<String>>
where
    F: FnOnce(&mut Game, &str) -> Result<String, String> + Send + 'static,
{
    let (filter, name) = split_test_path(path);
    let dir = out_dir("artifacts").join(name);
    if let Some(v) = std::env::var_os(VARIANT_ENV) {
        let v = v.to_string_lossy().to_string();
        let path = dir.join(format!("{v}.txt"));
        child(name, move |g| {
            let text = body(g, &v)?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
        });
    }
    if std::env::var_os(CHILD_ENV).is_some() {
        return None;
    }
    if av_test::game_data().is_none() {
        eprintln!("skip {name}: no GameData (AVENUE_GAMEDATA or the Steam install)");
        return None;
    }
    let mut texts = Vec::new();
    for v in variants {
        let _ = std::fs::remove_file(dir.join(format!("{v}.txt")));
        if parent_with(filter, name, &format!("{name}.{v}"), &[(VARIANT_ENV, v)]) {
            return None;
        }
        let p = dir.join(format!("{v}.txt"));
        texts.push(
            std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{name}: variant {v} wrote no {}: {e}", p.display())),
        );
    }
    Some(texts)
}

#[cfg(test)]
mod tests {
    use super::{differing_lines, skip, skip_reason, split_test_path};

    /// In the one test binary a test's libtest name carries its file's module; the crate name
    /// does not count, and a test at a binary's root is selected by its own name.
    #[test]
    fn a_test_path_gives_the_libtest_filter_and_the_short_name() {
        assert_eq!(split_test_path("it::zone_costs::charges"), ("zone_costs::charges", "charges"));
        assert_eq!(split_test_path("zone_costs::charges"), ("charges", "charges"));
    }

    /// A body's skip error carries its reason through; any other error is no skip.
    #[test]
    fn a_skip_error_keeps_its_reason() {
        assert_eq!(skip_reason(&skip("no fixture")), Some("no fixture"));
        assert_eq!(skip_reason("load failed"), None);
    }

    #[test]
    fn equal_texts_have_no_differing_lines() {
        assert!(differing_lines("a: 1,\nb: 2,", "a: 1,\nb: 2,", &[]).is_empty());
    }

    #[test]
    fn a_named_field_may_differ_by_its_fraction_and_no_more() {
        let within = [("crime_sum", 0.02)];
        assert!(differing_lines("    crime_sum: 14704,", "    crime_sum: 14544,", &within).is_empty());
        assert_eq!(differing_lines("    crime_sum: 14704,", "    crime_sum: 14000,", &within).len(), 1);
    }

    #[test]
    fn other_fields_and_extra_lines_always_differ() {
        let within = [("crime_sum", 0.02)];
        assert_eq!(differing_lines("    funds: 7079,", "    funds: 7059,", &within).len(), 1);
        assert_eq!(differing_lines("    crime_sum: 1,\n    x: 2,", "    crime_sum: 1,", &within).len(), 1);
        assert_eq!(differing_lines("    crime_sum: 100,", "    crime: 100,", &within).len(), 1);
    }
}
