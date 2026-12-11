//! Headless boot end to end: the framework is initialised with the app as the application, a test window manager as the main window, and the real `GameData`.
//! Startup runs pre-framework init, COM, services, app init, then post-framework init. The splash, a child of the main window, moves to the region screen after its 3000 ms timer, and the region posts a message with appState 1.
//! Skips without the game.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID;
use avenue::app::Application;
use avenue::ui::splash;
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

/// Records data 1 of every message MS2 delivers to it.
struct Data1Log(Rc<RefCell<Vec<u64>>>);
impl MessageTarget2Interface for Data1Log {
    fn do_message(&self, m: &MessageRef) -> bool {
        self.0.borrow_mut().push(m.get_data(1));
        true
    }
}

mod common;

fn game_data() -> Option<String> {
    common::game_data_dir().map(|p| p.to_string_lossy().into_owned())
}

/// On macOS, the driver chosen at load time is the wgpu driver rendering to an offscreen 1024x768 target.
/// It is added under the class ID it stands for, after the graphic system is created and before the framework initialises the services.
#[test]
fn headless_boot_reaches_region_screen() {
    let Some(gd) = game_data() else {
        eprintln!("skip: no GameData");
        return;
    };
    // SAFETY: single test in this binary sets it before anything reads it.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || n.get())));

    let fw = av_base::Framework::new();
    let app = Application::new("SimCity 4");
    fw.set_application(app.clone());
    // Without a driver, app init takes the software-driver failure path.
    avenue::platform::set_display(Some(Rc::new(avenue::platform::FixedDisplay {
        current: (1024, 768, 32),
        window_max: (1024, 768),
        natives: vec![(1024, 768)],
    })));
    let d = graphic::wgpu_driver::WgpuDriver::new_headless_ready(1024, 768).expect("headless wgpu driver");
    avenue::platform::add_gdriver(d);
    // The macOS display is a 1024x768 offscreen screen. The Mac build swaps a 1024x768 desired size for the largest window in windowed mode.
    // The wgpu driver runs on it, under the class ID it stands for.
    let (wm, gs) = av_win::graphic_bind::setup(1024, 768).expect("Graphic draw system");
    // "-w": windowed (the preferences block starts full screen).
    let cmdline = vec!["SimCity 4".to_string(), "-w".to_string()];
    let ok = fw.s_init(&cmdline, false);
    eprintln!("not ported: {:?}", avenue::not_ported::reported());
    assert!(ok, "SInit");

    let app_wm = av_win::services::wm().expect("RZ::WM()");
    assert!(Rc::ptr_eq(&app_wm, &wm), "the window manager the director started");
    let main = wm.get_main_window().expect("main window");
    let win = app.get_win_app().expect("cWinSC4App (WindowSetup)");
    let win_ref: av_win::WinRef = win.clone();
    let mut is_child = false;
    main.enum_children(0x22ba0121, &mut |_, _, c| {
        is_child |= Rc::ptr_eq(c, &win_ref);
        true
    });
    assert!(is_child, "cWinSC4App is a child of the main window");
    // The splash (WinSplashScreen) holds the layout window 0xaaa9c9d9.
    let screen = win.current_screen.borrow().clone().expect("splash");
    assert!(screen.child_exists_id(splash::SPLASH_WINDOW_ID), "splash layout window 0xaaa9c9d9");
    assert_eq!(app.get_app_state(), 0);

    // Frames until the first Paint starts the 3000 ms timer, then 3 s later.
    for _ in 0..5 {
        fw.on_idle();
    }
    // The graphic system's OnTick (Draw) had the window manager plot: the
    // splash's image (768x600, centred) is on the screen and nothing else is
    // (cWinApp and the splash paint nothing themselves).
    let lit = |gs: &av_win::graphic_bind::GGraphicSystem, inside: &dyn Fn(i32, i32) -> bool| {
        let px = gs.screen_rgba();
        let (mut i, mut o) = (0, 0);
        for (n, p) in px.chunks(4).enumerate() {
            if p[0] | p[1] | p[2] != 0 {
                if inside((n % 1024).trunc::<i32>(), (n / 1024).trunc::<i32>()) {
                    i += 1;
                } else {
                    o += 1;
                }
            }
        }
        (i, o)
    };
    let (inside, outside) = lit(&gs, &|x, y| (128..896).contains(&x) && (84..684).contains(&y));
    assert!(inside > 768 * 600 / 2 && outside == 0, "splash drawn: {inside} lit inside, {outside} outside");
    now.set(now.get() + 3100);
    for _ in 0..20 {
        fw.on_idle();
        if win.current_screen.borrow().as_ref().is_some_and(|s| s.get_id() == REGION_SCREEN_WINDOW_ID) {
            break;
        }
    }
    let screen = win.current_screen.borrow().clone().expect("region screen");
    eprintln!("screen id 0x{:08x}", screen.get_id());
    assert_eq!(screen.get_id(), REGION_SCREEN_WINDOW_ID, "splash replaced by the region screen (0xea659793)");
    for _ in 0..5 {
        fw.on_idle();
    }
    assert_eq!(app.get_app_state(), 1, "region posted 0xcbb5bb45");
    // The region UI (layout 0xaa920991, bottom left) is drawn.
    let (ui, _) = lit(&gs, &|x, y| x < 512 && y > 500);
    assert!(ui > 1000, "region UI drawn: {ui}");

    // The av_win window and control managers sit on the graphic draw path (screen, draw system, font service).
    // They are added to the framework when the COM director starts, so the system services' own copies are refused.
    let svc: av_base::ServiceRef = app.clone();
    assert!(!fw.remove_from_tick(&svc), "cSC4App is not on the tick list");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log: TargetRef = Rc::new(Data1Log(seen.clone()));
    let ms2 = avenue::sl::ms2().expect("SL::spMS2");
    ms2.add_notification(&log, <msg::AppIdle as MessageId>::ID);
    let t = app.idle_timers_for_tests();
    t.t410.set_elapsed_time(1001);
    t.t440.set_elapsed_time(300);
    for _ in 0..8 {
        fw.on_idle();
    }
    assert_eq!(*seen.borrow(), [60], "the framework's OnIdle ran cSC4App::OnIdle once");
    // Init ends by registering the app as an idle callback, not a tick callback. The framework's OnIdle runs every 4 ticks (the onIdleInterval) and calls the app's idle handler.
    // With t410 >= 1001 ms and t440 >= 300 s, it posts a message with data 1 = 60.
    assert!(app.shutdown());
    assert!(!fw.remove_from_on_idle(&svc), "Shutdown took cSC4App off the idle list");
    t.t410.set_elapsed_time(1001);
    t.t440.set_elapsed_time(300);
    for _ in 0..8 {
        fw.on_idle();
    }
    assert_eq!(*seen.borrow(), [60], "no cSC4App::OnIdle after Shutdown");
    ms2.remove_notification(&log, <msg::AppIdle as MessageId>::ID);
    av_win::rz::set_clock(None);
}
