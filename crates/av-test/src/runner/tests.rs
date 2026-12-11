use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(std::string::ToString::to_string).collect()
}

#[test]
fn scenario_timeout_marker() {
    assert_eq!(scenario_timeout_secs("-- h\n-- sc4test: timeout 900\nmain()\n"), Some(900));
    assert_eq!(scenario_timeout_secs("-- sc4test: timeout 900   \n"), Some(900));
    assert_eq!(scenario_timeout_secs("-- sc4test: timeout soon\n-- sc4test: timeout 60\n"), Some(60));
    assert_eq!(scenario_timeout_secs("-- see `-- sc4test: timeout 900` in the README\n"), None);
    assert_eq!(scenario_timeout_secs("main()\n"), None);
}

#[test]
fn scenario_timeout_only_raises() {
    let g = Duration::from_secs(300);
    assert_eq!(effective_timeout(g, None), g);
    assert_eq!(effective_timeout(g, Some(900)), Duration::from_secs(900));
    assert_eq!(effective_timeout(g, Some(10)), g, "a scenario never lowers the global timeout");
}

#[test]
fn worker_items_flag() {
    let mut c = RunnerConfig::default();
    assert_eq!(c.worker_items, 1, "one process per item by default");
    c.apply_args(&s(&["--worker-items", "15", "crawl/ui.lua"])).unwrap();
    assert_eq!(c.worker_items, 15);
    assert_eq!(c.filters, vec!["crawl/ui.lua".to_string()]);
}

/// Behaviour: `--win32-parity` puts the runner in Win32 parity mode and is not taken for a filter; without it the
/// mode is Mac. Why: the runner has its own argument parser, which ignores unknown flags, so the switch must be one
/// of its flags to reach the workers.
#[test]
fn win32_parity_flag() {
    let mut c = RunnerConfig::default();
    assert_eq!(c.platform_mode, framework::platform_mode::PlatformMode::Mac);
    c.apply_args(&s(&["--win32-parity", "diff/a.lua", "--jobs", "3"])).unwrap();
    assert_eq!(c.platform_mode, framework::platform_mode::PlatformMode::Win32);
    assert_eq!(c.filters, vec!["diff/a.lua".to_string()]);
    assert_eq!(c.jobs, 3);
}

/// Behaviour: the runner reads `--win32-parity=<boolean>` like the game does: `=1`/`=true`/`=yes` turn Win32 parity
/// on, `=0`/`=false`/`=no` turn it back off, the last switch wins, and none of them is taken for a filter. Why: the
/// boolean form used to fall into the "unknown flag" arm and was silently ignored, so `--win32-parity=1` ran the
/// suite as the Mac release.
#[test]
fn win32_parity_flag_with_a_boolean_value() {
    use framework::platform_mode::PlatformMode;
    let mode = |args: &[&str]| {
        let mut c = RunnerConfig::default();
        c.apply_args(&s(args)).unwrap();
        assert!(c.filters.is_empty(), "{args:?}: {:?}", c.filters);
        c.platform_mode
    };
    assert_eq!(mode(&["--win32-parity=1"]), PlatformMode::Win32);
    assert_eq!(mode(&["--win32-parity=true"]), PlatformMode::Win32);
    assert_eq!(mode(&["--win32-parity=0"]), PlatformMode::Mac);
    assert_eq!(mode(&["--win32-parity", "--win32-parity=no"]), PlatformMode::Mac);
    assert_eq!(mode(&["--win32-parity=0", "--win32-parity=yes"]), PlatformMode::Win32);
}

/// Behaviour: a Win32 parity run starts each worker with `AVENUE_WIN32_PARITY=1` (and the worker flag); a Mac run's
/// worker command sets no such variable, only the wall-clock one when asked. Why: a worker is a new process that
/// reads its mode from its own launch (`framework::platform_mode::init_from_process`); in Mac mode it keeps whatever
/// the parent's environment says, so a parent started with the variable passes it on unchanged.
#[test]
fn worker_command_forwards_win32_parity_as_the_variable() {
    use framework::platform_mode::PlatformMode;
    let envs = |c: &Command| {
        let mut v: Vec<(String, Option<String>)> = c
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
            .collect();
        v.sort();
        v
    };
    let exe = Path::new("worker-exe");
    let win32 = worker_command(exe, false, PlatformMode::Win32);
    assert_eq!(envs(&win32), [("AVENUE_WIN32_PARITY".to_string(), Some("1".to_string()))]);
    assert_eq!(win32.get_args().collect::<Vec<_>>(), [WORKER_FLAG]);
    assert_eq!(win32.get_program(), "worker-exe");
    let both = worker_command(exe, true, PlatformMode::Win32);
    assert_eq!(
        envs(&both),
        [
            ("AVENUE_WIN32_PARITY".to_string(), Some("1".to_string())),
            ("SC4TEST_WALLCLOCK".to_string(), Some("1".to_string()))
        ]
    );
    assert_eq!(envs(&worker_command(exe, false, PlatformMode::Mac)), Vec::<(String, Option<String>)>::new());
    assert_eq!(
        envs(&worker_command(exe, true, PlatformMode::Mac)),
        [("SC4TEST_WALLCLOCK".to_string(), Some("1".to_string()))]
    );
}

#[test]
fn walk_skips_the_root_lua_and_evidence_directories_only() {
    let root = std::env::temp_dir().join(format!("sc4test_walk_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for f in ["diff/a.lua", "lua/prelude.lua", "evidence/x/probe.lua", "diff/evidence/b.lua"] {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
    }
    let mut out = Vec::new();
    walk(&root, &mut out);
    let rel: Vec<String> =
        out.iter().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(rel, vec!["diff/a.lua".to_string(), "diff/evidence/b.lua".to_string()]);
}

#[test]
fn a_bad_reset_before_any_line_is_retried() {
    assert!(never_ran_after_a_bad_reset(&[], Some("BAD reset failed: not back at the region screen")));
    assert!(!never_ran_after_a_bad_reset(&s(&["start x"]), Some("BAD reset failed: x")));
    assert!(!never_ran_after_a_bad_reset(&[], Some("worker crashed (signal: 6)")));
    assert!(!never_ran_after_a_bad_reset(&[], None));
}

#[test]
fn verdicts_from_result_lines() {
    let lines = s(&[
        "family zones 3",
        "start zones.a",
        "value zones.a.cost 10",
        "ok zones.a",
        "start zones.b",
        "fail zones.b 42 cell at the centre (got empty, want zone)",
        "fail zones.b 43 second",
        "start zones.c",
        "skip zones.c no date",
        "done 1 1 1",
    ]);
    let r = fold_results("gen/zones.lua", None, &lines, &[], None);
    assert_eq!(r.len(), 3);
    assert_eq!((r[0].name.as_str(), &r[0].verdict), ("zones.a", &Verdict::Ok));
    assert_eq!(r[0].output, s(&["value zones.a.cost 10"]));
    assert_eq!(
        r[1].verdict,
        Verdict::Failed("gen/zones.lua:42: cell at the centre (got empty, want zone)\ngen/zones.lua:43: second".into())
    );
    assert_eq!(r[2].verdict, Verdict::Skip("no date".into()));
}

#[test]
fn a_dead_worker_fails_the_open_case_with_the_panic() {
    let lines = s(&["start play.x", "fail play.x 3 first"]);
    let out = s(&[
        "thread 'game' panicked at crates/avenue/src/ste_surface_water.rs:296:9:",
        "cSTESurfaceWater: no terrain",
        "fatal runtime error: abort",
    ]);
    let r = fold_results("play/x.lua", None, &lines, &out, Some("worker crashed (signal: 6)"));
    assert_eq!(r.len(), 1);
    let Verdict::Failed(m) = &r[0].verdict else { panic!() };
    assert!(m.starts_with("play/x.lua:3: first\nworker crashed (signal: 6): panicked at crates/avenue/src/ste_surface_water.rs:296:9 cSTESurfaceWater"), "{m}");
}

#[test]
fn script_level_failures() {
    // A Lua error outside every case, then done.
    let r = fold_results("a.lua", None, &s(&["fail - 7 lua error: x", "done 0 1 0"]), &[], None);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].name.as_str(), &r[0].verdict), ("a.lua", &Verdict::Failed("a.lua:7: lua error: x".into())));
    // No done at all.
    let r = fold_results("a.lua", None, &s(&["start c", "ok c"]), &[], None);
    assert_eq!(r[1].name, "a.lua");
    // A family case that never started.
    let r = fold_results("gen/z.lua", Some("z.q"), &s(&["family z 3", "done 0 0 0"]), &[], None);
    assert_eq!((r[0].name.as_str(), &r[0].verdict), ("z.q", &Verdict::Failed("the case z.q did not start".into())));
}

/// Behaviour: a script that reaches `done` without starting one case fails with "ran no case".
/// Why: a file whose cases were silently never registered would otherwise count as a green run of nothing.
#[test]
fn a_file_that_ran_no_case_fails() {
    let r = fold_results("a.lua", None, &s(&["done 0 0 0"]), &[], None);
    assert_eq!(r.len(), 1, "{r:?}");
    let Verdict::Failed(m) = &r[0].verdict else { panic!("{r:?}") };
    assert!(m.contains("ran no case"), "{m}");
    assert_eq!(r[0].name, "a.lua");
    // A file with one case is unchanged.
    let r = fold_results("a.lua", None, &s(&["start c", "ok c", "done 1 0 0"]), &[], None);
    assert_eq!((r.len(), &r[0].verdict), (1, &Verdict::Ok));
}

/// Behaviour: the run's exit code is 101 for a result list holding an unchecked case, whatever the
/// environment says; a dump-only case alone passes.
/// Why: a case that records no check proves nothing, so it must not be green on a machine without the gate variable.
#[test]
fn an_unchecked_case_fails_the_run_without_any_env_var() {
    assert!(!skips_fail_env_is_set(), "the test needs {} unset", crate::NO_SKIP_ENV);
    let case = |lines: &[&str]| CaseResult { name: "c.a".into(), verdict: Verdict::Ok, output: s(lines) };
    let unchecked = case(&["start c.a", "value c.a.x 1", "note unchecked c.a", "ok c.a"]);
    assert_eq!(exit_code(&[unchecked], false), 101);
    let dump = case(&["start c.a", "note dump-only c.a offline comparison", "ok c.a"]);
    assert_eq!(exit_code(&[dump], false), 0);
    let checked = case(&["start c.a", "value c.a.x 1", "ok c.a"]);
    assert_eq!(exit_code(&[checked], false), 0);
}

fn skips_fail_env_is_set() -> bool {
    std::env::var(crate::NO_SKIP_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

#[test]
fn skips_and_families() {
    let sk = parse_skips("# c\n\ngen/networks.lua  T2: ste_surface_water.rs:296\nzones.zone1.1x1 T5\nlonely\n");
    assert_eq!(sk.len(), 3);
    assert_eq!(skip_reason(&sk, &["gen/networks.lua", "networks.Road.1"]), Some("T2: ste_surface_water.rs:296"));
    assert_eq!(skip_reason(&sk, &["gen/zones.lua", "zones.zone1.1x1"]), Some("T5"));
    assert_eq!(skip_reason(&sk, &["gen/zones.lua", "zones.zone2.1x1"]), None);
    assert!(is_family("main(function()\n  run_family(\"zones\", cases)\nend)"));
    assert!(!is_family("-- unlike run_family(...)\nmain(function() end)"));
    assert_eq!(
        script_args(Path::new("/r/1.result"), true, "from:2 limit:1", true),
        "result:/r/1.result noexit list from:2 limit:1"
    );
    assert_eq!(
        script_args(Path::new("/t/a/result.txt"), false, "from:2 limit:1", false),
        "result:/t/a/result.txt from:2 limit:1"
    );
    assert_eq!(trace_name(Some("kensington.load"), "play/kensington.lua"), "kensington.load");
    assert_eq!(trace_name(None, "diff/kensington paused.lua"), "diff_kensington_paused.lua");
}

/// B0308: a scenario opts into the wall-clock mode with the exact marker line (the
/// deterministic mode holds the automata off); a mention elsewhere in a line does not count.
#[test]
fn wallclock_marker() {
    assert!(wants_wallclock("-- header\n-- sc4test: wallclock\nmain(function() end)\n"));
    assert!(wants_wallclock("-- sc4test: wallclock   \n"));
    assert!(!wants_wallclock("-- see `-- sc4test: wallclock` in the README\n"));
    assert!(!wants_wallclock("main(function() end)\n"));
}

/// B0522: a case that passed without one check (`note unchecked`) only recorded values; under
/// `AVENUE_NO_SKIP` the run counts it as not run. A case declared dump-only (`note dump-only`), a checked
/// case, and a failed or skipped one are not unchecked passes.
#[test]
fn a_pass_without_a_check_is_unchecked_unless_dump_only() {
    let case = |verdict: Verdict, lines: &[&str]| CaseResult { name: "c.a".into(), verdict, output: s(lines) };
    assert!(ran_no_check(&case(Verdict::Ok, &["start c.a", "value c.a.x 1", "note unchecked c.a", "ok c.a"])));
    assert!(!ran_no_check(&case(Verdict::Ok, &["start c.a", "note dump-only c.a offline comparison", "ok c.a"])));
    assert!(!ran_no_check(&case(Verdict::Ok, &["start c.a", "value c.a.x 1", "ok c.a"])));
    assert!(!ran_no_check(&case(Verdict::Skip("why".into()), &["start c.a", "note unchecked c.a"])));
    assert!(!ran_no_check(&case(Verdict::Failed("x".into()), &["start c.a", "note unchecked c.a"])));
}

/// Windows paths reach Lua with forward slashes only: `arg[0]` must match `[^/]*/[^/]*$`, the
/// `result:` argument must not carry escapes, and relative names match `port_skips.txt`.
#[test]
fn windows_paths_are_slashed_for_lua() {
    assert_eq!(
        slash_path(Path::new(r"C:\avenue\scenarios\diff\sim_d1_plants.lua")).replace("C:/avenue/scenarios/", ""),
        "diff/sim_d1_plants.lua"
    );
    assert_eq!(
        slash_path(Path::new(r"\\?\C:\avenue\scenarios\lua\prelude.lua")),
        "C:/avenue/scenarios/lua/prelude.lua"
    );
    assert_eq!(slash_path(Path::new("/r/1.result")), "/r/1.result");
    let a = script_args(Path::new(r"C:\t\a\result.txt"), false, "", true);
    assert!(!a.contains('\\'), "{a}");
}
