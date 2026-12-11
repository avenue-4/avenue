//! B0386 contract: holding the right mouse button in the city view and moving away from the
//! press point scrolls the camera. The kernel loads London/Kensington, pauses, and sends the
//! right button through the same winit translation a real window uses (`crate::ui`, the
//! `WinitInput` steps). Skips without the game data. The game runs in a child process of this test
//! binary (`SC4TEST_CONTRACT_CHILD=1`) on a 64 MB-stack thread that ends with `_exit`, as
//! `tests/contract_demolish.rs` does.

use std::io::Write;

use av_test::ui::{Btn, Op};
use av_testkit::{Original, original};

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

/// A right button press in the city view that nothing else claims starts the joystick scroll. It records the press point and enters mouse-scroll mode on the city-scroll input handler. While the button stays held, cursor movement past the dead zone sets scrolling with an angle and speed taken from the cursor's offset from that point, so the camera keeps moving toward the cursor. Releasing the button ends the scroll.
/// Why: this is the mouse pan players expect (right-click moves the camera, per the owner's B0386 report). Without it, edge and arrow-key scrolling would be the only ways to pan.
#[test]
fn right_drag_scrolls_the_city_view() {
    let down =
        original!("cSC4View3DWin::GZOnMouseDownR", "an untaken right press pushes cSC4ViewInputControlCityScroll");
    let mv =
        original!("cSC4ViewInputControlCityScroll::OnMouseMove", "the offset from the press point scrolls the view");
    in_game_child("right_drag_scrolls_the_city_view", &down.to_string(), move |k| run(k, &down, &mv));
}

/// Runs `scenario` on a booted kernel in a child process of this test binary (see the module
/// doc); `why` names the original's behaviour in the parent's failure message.
fn in_game_child(
    name: &'static str,
    why: &str,
    scenario: impl FnOnce(&av_test::Kernel) -> Result<(), String> + Send + 'static,
) {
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
    // SAFETY: same as above: the child is single-threaded at this point.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| scenario(&k));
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

/// Platform divergence (owner, 2026-11-19): on macOS, a trackpad two-finger swipe over the city view pans the camera with the fingers. Swiping left (dx < 0) moves the ground left, so a cell moves left on screen by about the swipe's length. The pan goes through the camera's view-target setter and is clamped to the scroll bounds.
/// Previously a trackpad could only zoom, and panning needed the right button held, which a trackpad cannot do while moving.
/// Why: the owner's request after B0386: "on the trackpad you can't hold the right button".
#[test]
fn trackpad_swipe_pans_the_city_view() {
    let set = original!("cSC4CameraControl::SetViewTargetPosition", "the pan moves the camera target");
    in_game_child("trackpad_swipe_pans_the_city_view", &set.to_string(), move |k| run_swipe(k, &set));
}

fn run_swipe(k: &av_test::Kernel, set: &Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.pause();
    k.frames(4);
    let (cx, cz) = av_test::ui::map_center(64, 64)?;
    let (cx, cz) = (f64::from(cx), f64::from(cz));
    let p0 = av_test::ui::project_cell(cx, cz)?;
    let (x, y) = (av_test::W.cast_signed() / 2, av_test::H.cast_signed() / 2);
    // Ten events of 10 points to the left: 100 points of swipe.
    let mut ops = vec![(0, Op::Move(x, y))];
    for _ in 0..10 {
        ops.push((1, Op::TrackpadScroll(-10.0, 0.0)));
    }
    av_test::ui::schedule(ops)?;
    k.frames(16);
    let p1 = av_test::ui::project_cell(cx, cz)?;
    let (mx, my) = (p1.0 - p0.0, p1.1 - p0.1);
    eprintln!("contract_trackpad_pan: cell {cx},{cz} at {p0:?} -> {p1:?} (moved {mx:.1}, {my:.1})");
    if !(-130.0..=-70.0).contains(&mx) || my.abs() > 30.0 {
        return Err(format!(
            "{set}: a 100-point left swipe moved cell {cx},{cz} by ({mx:.1}, {my:.1}), want about (-100, 0)"
        ));
    }
    if av_test::lua::current_tool().as_deref() == Some("cSC4ViewInputControlCityScroll") {
        return Err("the swipe started the right-button scroll control".into());
    }
    Ok(())
}

fn run(k: &av_test::Kernel, down: &Original, mv: &Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.pause();
    k.frames(4);
    let (cx, cz) = av_test::ui::map_center(64, 64)?;
    let (cx, cz) = (f64::from(cx), f64::from(cz));
    let p0 = av_test::ui::project_cell(cx, cz)?;
    // The press at the centre of the view, then the cursor 200 pixels to the right (past the
    // dead zone), held there for 40 pump turns, then the release.
    let (x, y) = (av_test::W.cast_signed() / 2, av_test::H.cast_signed() / 2);
    let mut ops = vec![(0, Op::Move(x, y)), (0, Op::Button(Btn::Right, true)), (1, Op::Move(x + 200, y))];
    for _ in 0..40 {
        ops.push((1, Op::Move(x + 200, y)));
    }
    av_test::ui::schedule(ops)?;
    k.frames(3);
    let tool = av_test::lua::current_tool();
    if tool.as_deref() != Some("cSC4ViewInputControlCityScroll") {
        return Err(format!("{down}: the input control after the right press is {tool:?}"));
    }
    k.frames(40);
    av_test::ui::schedule([(0, Op::Button(Btn::Right, false))])?;
    k.frames(4);
    let p1 = av_test::ui::project_cell(cx, cz)?;
    let moved = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
    eprintln!(
        "contract_right_drag: cell {cx},{cz} at {p0:?} -> {p1:?} ({moved:.1} px), tool after release {:?}",
        av_test::lua::current_tool()
    );
    // The camera moved towards the cursor (right), so the cell moved left on screen.
    if moved < 20.0 || p1.0 >= p0.0 {
        return Err(format!("{mv}: cell {cx},{cz} at {p0:?} before, {p1:?} after the right drag"));
    }
    let tool = av_test::lua::current_tool();
    if tool.as_deref() == Some("cSC4ViewInputControlCityScroll") {
        return Err(format!("the scroll control is still current after the release ({tool:?})"));
    }
    Ok(())
}
