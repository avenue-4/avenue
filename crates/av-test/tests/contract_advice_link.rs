//! Advisor link contract: a link in an advisor's text runs the Lua it carries. The City Planner's opening advice links "industry" to `#link_id#game.tool_plop_zone(zone_tool_types.INDUSTRIAL_HEAVY)`.
//! The detokenizer turns `link_id` into `sc4://advice/<advisor %08x><session %08x>`. The advice window sends that URL to the HTML link handler, which strips the `sc4://advice/` prefix and passes the rest to the advisor system.
//! Advisor 29 runs the Lua after the 16 id digits in the scripting context. `game.tool_plop_zone` sends the 3D view a catalog command that makes the zone tool current.
//! Reported in play: the links are drawn but clicking does nothing.
//! The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`), as `tests/contract_demolish.rs` does.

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

/// Behaviour: the link URL of an advice's text, handed to the HTML link handler as the advice window does, makes the zone tool the 3D view's current input control.
/// Why: every advisor link (tools, windows, queries) goes through this path; if it breaks, the advisors' "click here" shortcuts do nothing.
/// The HTML link handler passes the link to the advisor system, which runs its Lua.
#[test]
fn advice_link_runs_its_lua_and_opens_the_tool() {
    let link = original!(
        "cSC4HTMLLinkHandler::DoURL",
        "an sc4://advice/ link goes to cSC4AdvisorSystem::DoLink, which runs the Lua after the ids"
    );
    let name = "advice_link_runs_its_lua_and_opens_the_tool";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{link}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above, the environment is not read concurrently.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| run(&k, &link));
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

/// In the child: Kensington, paused, the link of the City Planner's "industry" anchor with advisor
/// 29 (the global-script advisor: no advice lookup), then the current tool.
fn run(k: &av_test::Kernel, link: &Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.pause();
    k.frames(2);
    let before = av_test::lua::current_tool();
    let url = framework::string::EngineString::from_str(
        "sc4://advice/0000001d00000000game.tool_plop_zone(zone_tool_types.INDUSTRIAL_HEAVY)",
    );
    let handled = av_automata::html_link_handler::HTMLLinkHandler.do_url(&url, std::ptr::null_mut());
    k.frames(2);
    let after = av_test::lua::current_tool();
    eprintln!("contract_advice_link: DoURL -> {handled}, tool {before:?} -> {after:?}");
    if after.as_deref() != Some("cSC4ViewInputControlZone") {
        return Err(format!("{link}: DoURL -> {handled}, the current tool is {after:?} (want the zone tool)"));
    }
    Ok(())
}
