//! B0018 contract: the Demolish game command returns the demolition cost but does not charge it.
//! The kernel loads London/Kensington, pauses, and runs the same command the original ran in
//! play/cities.lua (`Demolish 91 11 117 34 "None"`; the original's trace in
//! .tasks/play-diff/cities/original/cities.Kensington/steps.txt steps 58-61: cost 116, funds
//! 31882 before and after). Skips without the game data. The game runs in a child process of
//! this test binary (`SC4TEST_CONTRACT_CHILD=1`) on a 64 MB-stack thread that ends with `_exit`,
//! as `tests/save_city.rs` does (the game thread's TLS destructors crash after `cSCLua::Close`).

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

/// `Demolish x1 z1 x2 z2 "None"` on a paused city answers status 0 and the cost of what it removed, and the city's funds stay the same: the command never charges that cost.
/// The command reads the four cells, builds the region, runs the demolition and returns its cost as output 0. No budget simulator is touched on this path, nor in the region, occupant or network demolition steps, whose only system accesses are the view, lot, zone, prop, neighbour, occupant and network managers.
/// Only the bulldozer tool charges: its mouse-up handler subtracts the cost from the total funds itself.
/// On the Kensington reference city, the cost is 116 and funds stay at 31882 before and after.
/// Why: a port that charged here would make every scripted demolish (the Lua suite, the staged cities clearing their boxes) cost money the game does not take, and shift every later funds-dependent value (the monthly budget, bonds, the bankruptcy ending).
#[test]
fn demolish_command_returns_the_cost_without_charging_it() {
    let charges_nothing = original!(
        "cGZToolCommandSystemSupport::DoMessage",
        "the Demolish command returns DemolishRegion's cost and never touches the budget"
    );
    let returns_cost =
        original!("cGZToolCommandSystemSupport::DoMessage", "output 0 of Demolish is the cost (cRZVariant(long long))");
    let name = "demolish_command_returns_the_cost_without_charging_it";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{charges_nothing}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default())
                .and_then(|k| run(&k, &charges_nothing, &returns_cost));
            let code = match r {
                Ok(()) => 0,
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

/// The scenario itself, in the child: Kensington, paused, Demolish of the box, funds around it.
fn run(k: &av_test::Kernel, charges_nothing: &Original, returns_cost: &Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.pause();
    k.frames(2);
    let f0 = k.funds().ok_or("no funds before Demolish")?;
    let r = k.exec("Demolish 91 11 117 34 \"None\"");
    if r.status != 0 {
        return Err(format!("Demolish status {} (want 0)", r.status));
    }
    let cost = r
        .results
        .first()
        .and_then(av_test::Value::as_f64)
        .ok_or(format!("{returns_cost}: no output 0 in {:?}", r.results))?;
    if cost <= 0.0 {
        return Err(format!(
            "{returns_cost}: cost {cost}, want > 0 (the box holds lots and roads; the original's is 116)"
        ));
    }
    k.frames(2);
    let f1 = k.funds().ok_or("no funds after Demolish")?;
    if f1 != f0 {
        return Err(format!("{charges_nothing}: funds {f0} -> {f1} (delta {}, cost {cost})", f0 - f1));
    }
    eprintln!("contract_demolish: cost {cost}, funds {f0} -> {f1}");
    Ok(())
}
