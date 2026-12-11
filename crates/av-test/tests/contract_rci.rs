//! Contract B0353: the city view's three RCI bars show the city's demand after a load. In the Kensington city they show green, blue and yellow fill; an empty gauge was the failure mode.
//! When the city view finishes initialising, each RCI bar is given its demand types (36-byte records) and its colour. The bar's value is the sum of the active demand of those types. It is recomputed when the bar refreshes, and also when one of those types receives a message.
//! The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`), as `tests/contract_demolish.rs` does.

use framework::cast::*;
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

/// Behaviour: after `LoadCity` and a few frames, a bar whose demand types have a nonzero active demand shows that sum (`demand_value`), so `Paint` fills a bar.
/// Why: the RCI gauge is the player's main guide for zoning; an empty one hides every demand.
/// Each bar sums the active value of `GetDemand(type, 0x20000)` over its demand types.
#[test]
fn rci_bars_show_the_city_demand_after_load() {
    let rethink = original!(
        "cSC4WinRCI::RethinkBar",
        "each bar sums GetDemand(type, 0x20000)'s active value over its demand types"
    );
    let name = "rci_bars_show_the_city_demand_after_load";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{rethink}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: same as above: the child is single-threaded at this point.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| run(&k, &rethink));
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

/// In the child: Kensington, a few frames running, then each bar against its own demands.
fn run(k: &av_test::Kernel, rethink: &Original) -> Result<(), String> {
    use av_iface::prelude::ctx;
    enter_kensington(k)?;
    k.frames(30);
    k.pause();
    k.frames(2);
    let view = ctx().try_view3d().ok_or("no 3D view")?;
    let win = view.as_igz_win().ok_or("the view has no window")?;
    let sim = ctx().try_demand_sim().ok_or("no demand simulator")?;
    let mut any = false;
    for (id, types) in [
        (0x09d2_7eb0u32, &[0x1010u32, 0x1020, 0x1030][..]),
        (0x29d2_7ec0, &[0x3110, 0x3120, 0x3320, 0x3130, 0x3330][..]),
        (0x49d2_7ed0, &[0x4200, 0x4300, 0x4400][..]),
    ] {
        let Some(w) = win.get_child_as_recursive(id, av_iface::IID_WIN_RCI) else {
            let plain = win.get_child_window_from_id_recursive(id);
            return Err(format!(
                "{rethink}: no cISC4WinRCI 0x{id:08x} under the 3D view (a window with that id: {}, it answers the IID: {})",
                plain.is_some(),
                plain.as_ref().is_some_and(|p| p.query_interface(av_iface::IID_WIN_RCI))
            ));
        };
        let rci = av_ui::win_rci::WinRCI::concrete(&w).ok_or("not an SC4WinRCI")?;
        let mut want = 0i32;
        for &t in types {
            if let Some(d) = sim.get_demand(t, av_ui::win_rci::DEMAND_SIM_REGION) {
                want = (want.to_f32_lossy() + d.query_active_demand_value()).trunc_sat::<i32>();
            }
        }
        let got = rci.demand_value.get();
        eprintln!(
            "contract_rci: bar 0x{id:08x} types {:?} value {got} (demands sum {want})",
            rci.demand_types.borrow()
        );
        if got != want {
            return Err(format!("{rethink}: bar 0x{id:08x} shows {got}, its demands sum to {want}"));
        }
        any |= want != 0;
    }
    if !any {
        return Err("Kensington has no demand at all: the check proves nothing".into());
    }
    Ok(())
}
