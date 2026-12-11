//! Contract: the UI layouts build 17 scripted window classes as their real classes. The av_win registry (`register_scripted_windows_with_gzwin`) had only seven of them, so a layout made a plain window for the aura bar, the alert border, the lot and network lot choosers and editors, the IME candidate list and the knob. The code that looks these windows up by interface then found nothing. Each test reaches its class through the real game, in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=<test name>`), as `tests/contract_rci.rs` does.

use framework::cast::*;
use std::io::Write;

use av_testkit::{Original, original};

/// The 3D view's alert border child.
const ID_ALERT_BORDER: u32 = 0x6a5e_44b6;
/// WinAlertBorderInterface.
const IID_WIN_ALERT_BORDER: u32 = 0xca5d_3290;
/// The selected tile's signpost window id.
const SIGNPOST_ID: u32 = 173_349_968;
/// The signpost instance of an established city (same call).
const SIGNPOST_ESTABLISHED: u32 = 0xca53_9340;
/// The signpost's mayor rating bar.
const ID_SIGNPOST_AURA_BAR: u32 = 0x4a55_3000;
/// The IME candidate list's CLSID, which the base av_win IME candidate list class also uses.
const CLSID_IME_CANDIDATE_LIST: u32 = 0x2ac4_5173;

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the
/// region (as tests/determinism.rs).
fn enter_london(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)
}

/// Runs `body` in a child process with a booted kernel (the module doc).
fn in_game_child(name: &str, why: Original, body: fn(&av_test::Kernel, &Original) -> Result<(), String>) {
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{why}: the game child failed ({st})");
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
    let name = name.to_string();
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| body(&k, &why));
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

/// Behaviour: in a city, the 3D view's alert border shows the pause border while the simulation is paused and no border once it runs again (no disaster, no situation in Kensington).
/// Why: the coloured frame around the city view is how the player sees the game is paused (or in a disaster). The layout creates child `0x6a5e44b6` with the alert border's CLSID `0xca5d3294`.
#[test]
fn alert_border_shows_the_pause_border() {
    let why = original!(
        "cSC4View3DWin::UpdateAlertBorder",
        "child 0x6a5e44b6 as cISC4WinAlertBorder gets image 0x14315e61 while paused, none otherwise"
    );
    in_game_child("alert_border_shows_the_pause_border", why, |k, why| {
        use av_iface::prelude::ctx;
        enter_london(k)?;
        k.load_city("Kensington")?;
        k.frames(30);
        k.pause();
        k.frames(5);
        let view = ctx().try_view3d().ok_or("no 3D view")?;
        let win = view.as_igz_win().ok_or("the view has no window")?;
        let Some(w) = win.get_child_as_recursive(ID_ALERT_BORDER, IID_WIN_ALERT_BORDER) else {
            let plain = win.get_child_window_from_id_recursive(ID_ALERT_BORDER);
            return Err(format!(
                "{why}: no cISC4WinAlertBorder 0x{ID_ALERT_BORDER:08x} (a window with that id: {})",
                plain.is_some()
            ));
        };
        let border = av_ui::win_alert_border::WinAlertBorder::concrete(&w).ok_or("not an SC4WinAlertBorder")?;
        if border.image.borrow().is_none() {
            return Err(format!("{why}: paused, but the alert border has no image"));
        }
        k.exec("SimSpeedPause");
        k.frames(5);
        if ctx().try_simulator().is_some_and(|s| s.is_paused()) {
            return Err("SimSpeedPause did not resume".into());
        }
        if border.image.borrow().is_some() {
            return Err(format!("{why}: running, but the alert border still has an image"));
        }
        Ok(())
    });
}

/// Behaviour: in the region, the signpost of a selected established city shows the mayor rating bar at `(signed char)GetMayorRating() / 200 + 0.5`.
/// Why: the signpost's bar is the player's view of each city's approval from the region. The layout creates child `0x4a553000` with the aura bar's CLSID `0xaa5d16a9`.
#[test]
fn signpost_aura_bar_shows_the_mayor_rating() {
    let why = original!(
        "cSC4WinRegionView::InitSignpost",
        "child 0x4a553000 as cISC4WinAuraBar gets SetValue(rating / 200.0 + 0.5) and its image"
    );
    in_game_child("signpost_aura_bar_shows_the_mayor_rating", why, |k, why| {
        enter_london(k)?;
        k.frames(10);
        let screen = k.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).ok_or("no current screen")?;
        let screen = av_ui::win_region_screen::WinRegionScreen::concrete(&screen).ok_or("not the region screen")?;
        let view = screen.region_view.borrow().clone().ok_or("no region view")?;
        let region = av_iface::ApplicationInterface::get_nation(&*k.app)
            .and_then(|n| n.get_active_region())
            .ok_or("no active region")?;
        let cities = view.cities.borrow().clone();
        let mut found = None;
        for c in &cities {
            let (x, y) = ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed());
            if let Some(rc) = region.get_city(x, y).filter(|rc| rc.get_established()) {
                let mut name = av_iface::EngineString::from_str("");
                rc.get_city_name(&mut name);
                if name.as_str() == "Kensington" {
                    found = Some((c.clone(), rc));
                }
            }
        }
        let (city, rc) = found.ok_or("no established Kensington tile in London")?;
        // Clicking the tile selects the city, then sets the established instance's signpost type to 173349968, which refreshes the signpost.
        *view.selected_city.borrow_mut() = Some(city.clone());
        view.set_signpost_type(SIGNPOST_ESTABLISHED, SIGNPOST_ID);
        let sp = city.signpost.borrow().clone().ok_or("no signpost for the selected city")?;
        let Some(bar) = sp.get_child_as_recursive(ID_SIGNPOST_AURA_BAR, av_iface::IID_WIN_AURA_BAR) else {
            let plain = sp.get_child_window_from_id_recursive(ID_SIGNPOST_AURA_BAR);
            return Err(format!(
                "{why}: no cISC4WinAuraBar 0x{ID_SIGNPOST_AURA_BAR:08x} (a window with that id: {})",
                plain.is_some()
            ));
        };
        let bar = av_ui::win_aura_bar::WinAuraBar::concrete(&bar).ok_or("not an SC4WinAuraBar")?;
        let want = f64::from(rc.get_mayor_rating().trunc::<i8>()) / 200.0 + 0.5;
        eprintln!("contract_scripted_windows: Kensington rating {} bar {}", rc.get_mayor_rating(), bar.value());
        if bar.value() != want {
            return Err(format!("{why}: the bar shows {}, the rating gives {want}", bar.value()));
        }
        Ok(())
    });
}

/// Behaviour: after the game's COM directors are up, the IME candidate list class is the game's own IME candidate list, not the base av_win one.
/// Why: both the scripted window director and the av_win director register CLSID `0x2ac45173`. The class lookup asks the child directors in the order they were added, and the scripted window director is first, so its class answers.
#[test]
fn ime_candidate_list_is_the_class() {
    let why = original!(
        "cRZCOMDllDirector::GetClassObject",
        "child directors in AddDirector order; the scripted window director is added first"
    );
    in_game_child("ime_candidate_list_is_the_sc4_class", why, |_k, why| {
        let w = av_win::com::create_window(CLSID_IME_CANDIDATE_LIST).ok_or("no class for 0x2ac45173")?;
        if !(&*w as &dyn std::any::Any).is::<av_ui::win_ime::StyledIMECandidateList>() {
            return Err(format!("{why}: CLSID 0x2ac45173 makes GZWin's base class, not cSC4WinIMECandidateList"));
        }
        Ok(())
    });
}
