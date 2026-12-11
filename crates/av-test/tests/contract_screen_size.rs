//! The game runs at the size graphic system initialisation chooses, not a fixed 1024x768.
//! With the default 1024x768 windowed preference and a largest window of 1280x800, the Mac build swaps the classic size for the largest window, and canvas initialisation sets the driver's mode to that size.
//! The window's screen, the driver's back buffer and the region screen all get 1280x800.
//! The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`), as `tests/contract_rci.rs` does.

use std::io::Write;

use av_testkit::{Original, original};

/// Behaviour: the screen buffer, the canvas rect, the driver's video mode and the region screen have the chosen size (the largest window, 1280x800).
/// Why: an earlier version fixed the canvas, the window and the back buffer at 1024x768, so a saved resolution or the Mac swap to the largest window never applied.
/// Canvas initialisation sets the driver's video mode to the canvas size, taken from the canvas rect.
#[test]
fn the_screen_and_back_buffer_take_the_chosen_size() {
    let init = original!(
        "cGZCanvasW32::Init",
        "Init(GS()->CanvasRect()) sets the driver's mode of the canvas size (init_windows32_window)"
    );
    let name = "the_screen_and_back_buffer_take_the_chosen_size";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{init}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above, nothing else reads the environment.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let cfg = av_test::KernelConfig { window_max: Some((1280, 800)), ..av_test::KernelConfig::default() };
            let r = av_test::Kernel::boot(cfg).and_then(|k| run(&k, &init));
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

fn run(k: &av_test::Kernel, init: &Original) -> Result<(), String> {
    use graphic::simgl::graphic_system::GraphicSystemImpl;
    let want = (1280u32, 800u32);
    let gs = graphic::services::get::<std::rc::Rc<GraphicSystemImpl>>(graphic::ids::SERVICE_GZGRAPHICSYSTEM)
        .ok_or("no graphic system")?;
    let m = gs.get_game_metrics();
    let r = gs.canvas_rect();
    let mode = gs.gdriver().and_then(|d| d.get_current_video_mode_info()).ok_or("no driver mode")?;
    let screen = k.gs.physical_size();
    let q = k.queue.canvas_rect();
    let region = k.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).map(|s| (s.get_w(), s.get_h()));
    eprintln!(
        "contract_screen_size: metrics {}x{}, canvas {:?}, driver mode {}x{} full {}, screen {screen:?}, queue {:?}, region screen {region:?}",
        m.width,
        m.height,
        (r.right, r.bottom),
        mode.width,
        mode.height,
        mode.full_screen,
        (q.right, q.bottom)
    );
    let checks = [
        ("game metrics", (m.width, m.height)),
        ("canvas rect", (r.right.cast_unsigned(), r.bottom.cast_unsigned())),
        ("driver mode", (mode.width, mode.height)),
        ("GZWin screen", screen),
        ("event queue canvas", (q.right.cast_unsigned(), q.bottom.cast_unsigned())),
    ];
    for (what, got) in checks {
        if got != want {
            return Err(format!("{init}: {what} is {got:?}, the chosen size is {want:?}"));
        }
    }
    if mode.full_screen {
        return Err(format!("{init}: a windowed boot set a full screen mode"));
    }
    if region != Some((want.0.cast_signed(), want.1.cast_signed())) {
        return Err(format!("{init}: the region screen is {region:?}, not the screen's {want:?}"));
    }
    Ok(())
}
