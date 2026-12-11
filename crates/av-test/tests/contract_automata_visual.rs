//! Contract: road automata are presentation only, so how cars despawn cannot change the city. Two child processes of this test binary load London/Kensington and run the same 45 game days at cheetah speed. One runs with the automata held off by pausing the sim speed, as the test kernel always does (crate avenue `determinism::takeover`), and one runs with them on. The city dumps (`avenue::city_dump`, covering every simulator's state) must be identical.
//! The run with automata must actually have cars, or the check proves nothing.
//! The game runs on a 64 MB-stack thread that ends with `_exit`, as in `tests/contract_demolish.rs`.

use std::io::Write;

use av_testkit::{Original, original};

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the
/// region and `LoadCity` "Kensington" (as tests/determinism.rs).
fn enter_kensington(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)?;
    k.load_city("Kensington")?;
    Ok(())
}

/// The dump of Kensington after `days` game days at cheetah speed, with or without automata,
/// and the vehicle count at the end.
fn run(k: &av_test::Kernel, automata: bool, days: u32) -> Result<(String, i64), String> {
    use av_iface::prelude::ctx;
    enter_kensington(k)?;
    k.pause();
    k.frames(2);
    // The kernel's takeover holds the automata off for determinism; the test turns them on.
    av_automata::automata::set_sim_speed_paused(!automata);
    let sim = ctx().try_simulator().ok_or("no simulator")?;
    let day0 = sim.get_sim_date_number();
    let r = k.exec("SimSpeedFast");
    if r.status != 0 {
        return Err(format!("SimSpeedFast status {}", r.status));
    }
    let mut frames = 0u32;
    while sim.get_sim_date_number() - day0 < days.cast_signed() {
        if frames >= 40_000 {
            return Err(format!("{days} days did not pass"));
        }
        k.frame();
        frames += 1;
    }
    k.pause();
    k.frames(2);
    let cars = ctx().try_vehicle_manager().map_or(-1, |m| i64::from(m.get_automata_count()));
    let dump = avenue::city_dump::dump_current_city(0, avenue::city_dump::DumpOptions::default()).ok_or("no dump")?;
    Ok((dump, cars))
}

/// Behaviour: with the automata driving, the city's state after 45 days is the same as without them.
/// Why: automata are visual only. A car that fed back into the simulation would make cities drift from reference behaviour.
/// The despawn rule for cars is kept as-is in `ChooseLookaheadTileByDensity`; automata never feed the city simulation.
#[test]
fn road_automata_do_not_change_the_city() {
    let rule: Original = original!(
        "cSC4TrafficAutomaton::ChooseLookaheadTileByDensity",
        "the despawn rule the port drops on purpose (B0377); automata never feed the simulation"
    );
    let name = "road_automata_do_not_change_the_city";
    if let Some(mode) = std::env::var_os("SC4TEST_CONTRACT_CHILD") {
        child(name, mode.to_string_lossy() == "on");
    }
    let dir = std::env::temp_dir().join(format!("contract_automata_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    for mode in ["off", "on"] {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", mode)
            .env("SC4TEST_CONTRACT_OUT", dir.join(mode))
            .status()
            .expect("child test process");
        assert!(st.success(), "{rule}: the game child ({mode}) failed ({st})");
    }
    let read = |m: &str| std::fs::read_to_string(dir.join(m)).unwrap_or_default();
    let (off, on) = (read("off"), read("on"));
    if off.is_empty() && on.is_empty() {
        eprintln!("skip: no GameData");
        return;
    }
    let cars: i64 = on.lines().next().and_then(|l| l.strip_prefix("cars ")).and_then(|v| v.parse().ok()).unwrap_or(-1);
    assert!(cars > 0, "the run with automata had no vehicles ({cars}): nothing was checked");
    let body = |s: &str| s.lines().skip(1).collect::<Vec<_>>().join("\n");
    let (a, b) = (body(&off), body(&on));
    if a != b {
        let d = a.lines().zip(b.lines()).find(|(x, y)| x != y);
        panic!("{rule}: the city differs with automata on ({cars} vehicles): first difference {d:?}");
    }
    eprintln!("contract_automata: {} dump lines equal, {cars} vehicles", a.lines().count());
}

fn child(name: &str, automata: bool) -> ! {
    let out = std::env::var_os("SC4TEST_CONTRACT_OUT").expect("SC4TEST_CONTRACT_OUT");
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above, the environment is not read concurrently.
    unsafe { std::env::set_var("TZ", "UTC") };
    let name = name.to_string();
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| run(&k, automata, 45));
            let code = match r {
                Ok((dump, cars)) => {
                    let _ = std::fs::write(&out, format!("cars {cars}\n{dump}"));
                    0
                }
                Err(e) => {
                    eprintln!("{name}: {e}");
                    1
                }
            };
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
