//! Covers the window app and its splash screen.
//! Expected output is a recorded fixture of the splash's transition timer callback, run against a stub message server. The port, run against a fake message server that prints the same lines, must produce the same fixture, except for the null-`this` case, which a `&Rc<SplashScreen>` cannot express.
//! The game-data tests (skipped without the game) boot the app the way the game does (`Framework::SInit`). The window app's init runs under the main window: the splash is stored in its field, layout 0x8aa9aa14 is centred, the first `Paint` arms a 3000 ms one-shot, and the timer plus the MS2 tick deliver 0x09DC338F to the message handler, which swaps screens.
use std::cell::Cell;
use std::rc::Rc;

use av_win::win::WinInterface;
use avenue::sl;
use avenue::ui::splash::{self, SplashScreen};
use avenue::win_app::{self, WinApp};
use framework::message2::MessageServer2Interface;

fn reset() {
    sl::clear();
    av_iface::prelude::ctx().clear_services();
}

// ---- real data ----

mod common;

fn game_data() -> Option<String> {
    common::game_data_dir().map(|p| p.to_string_lossy().into_owned())
}

struct Game {
    app: Rc<WinApp>,
    ms2: Rc<dyn MessageServer2Interface>,
    clock: Rc<Cell<u32>>,
    _fw: Rc<av_base::Framework>,
    _app: Rc<avenue::app::Application>,
}

/// The app as the boot builds it: `Framework::SInit` with the app object, the headless wgpu driver and av_win's Graphic draw path. System services are registered, then the service-locator setup fills the resource manager and message server handles from them. The app's init makes the nation the region screen reads. Its window setup adds the window app under the main window and runs that app's init, which stores the splash screen.
fn boot() -> Option<Game> {
    static ENV: std::sync::Once = std::sync::Once::new();
    let gd = game_data()?;
    // SAFETY: set once, before any test of this binary reads it (Once blocks the others).
    ENV.call_once(|| unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) });
    reset();
    let clock = Rc::new(Cell::new(0u32));
    let c = clock.clone();
    av_win::rz::set_clock(Some(Rc::new(move || c.get())));
    let fw = av_base::Framework::new();
    let sc4 = avenue::app::Application::new("SimCity 4");
    fw.set_application(sc4.clone());
    avenue::platform::set_display(Some(Rc::new(avenue::platform::FixedDisplay {
        current: (1024, 768, 32),
        window_max: (1024, 768),
        natives: vec![(1024, 768)],
    })));
    let d = graphic::wgpu_driver::WgpuDriver::new_headless_ready(1024, 768).expect("headless wgpu driver");
    avenue::platform::add_gdriver(d);
    let (_wm, _gs) = av_win::graphic_bind::setup(1024, 768).expect("Graphic draw system");
    let cmdline = vec!["SimCity 4".to_string(), "-w".to_string()];
    assert!(fw.s_init(&cmdline, false), "SInit");
    let app = sc4.get_win_app().expect("cWinSC4App (WindowSetup)");
    let ms2 = sl::ms2().expect("SL::spMS2");
    Some(Game { app, ms2, clock, _fw: fw, _app: sc4 })
}

fn splash_of(app: &WinApp) -> Rc<SplashScreen> {
    let cur = app.current_screen.borrow().clone().expect("current screen");
    assert!(cur.query_interface(splash::IID_WINSPLASHSCREEN));
    assert!(app.win.children().iter().any(|c| av_win::win::same(c, cur.as_win())), "ChildAdd");
    let s = (&*cur as &dyn std::any::Any).downcast_ref::<SplashScreen>().expect("splash");
    s.self_ref.borrow().upgrade().expect("rc")
}

fn teardown(g: Game) {
    av_win::rz::set_clock(None);
    av_win::script_props::set_buffer_loader(None);
    av_win::script_props::set_string_loader(None);
    drop(g);
    reset();
}

#[test]
fn win_app_init_and_splash_game_data() {
    let Some(g) = boot() else { return };
    let app = &g.app;
    // Init sets the caption, the ID 0x6104489a, a full-screen area, and a frame rate of 1.0 (set by the constructor).
    assert_eq!(app.get_caption(), "WinSC4App");
    assert_eq!(app.get_id(), 0x6104489a);
    assert_eq!((app.get_w(), app.get_h()), (1024, 768));
    assert_eq!(app.get_frame_rate(), 1.0);
    // The interface lookup (:65) answers MessageTarget2Interface 0x452294aa.
    assert!(app.query_interface(0x452294aa));
    let s = splash_of(app);
    // The splash screen answers interface queries for 0xaa38326e, 0x452294aa and 1.
    assert!(s.query_interface(0xaa38326e) && s.query_interface(0x452294aa) && s.query_interface(1));
    assert_eq!((s.get_w(), s.get_h()), (1024, 768));
    // SetupScriptWindow (:47): WinGen 0xaaa9c9d9 of layout 0x8aa9aa14, centred.
    let w = s.win.children().iter().find(|c| c.get_id() == splash::SPLASH_WINDOW_ID).cloned().expect("layout window");
    assert!(w.query_interface(av_win::ids::IID_IGZWINGEN));
    assert_eq!((w.get_l(), w.get_t()), ((1024 - w.get_w()) / 2, (768 - w.get_h()) / 2));
    // Paint (:206): the first paint arms StartOneShot(3000).
    assert!(!s.timer.is_running());
    s.on_paint();
    assert!(s.timer.is_running());
    assert_eq!(s.timer.get_period(), splash::SPLASH_TIMEOUT_MS);
    // SInit leaves its own posts queued (no tick yet): the timer must add none before 3000 ms.
    let queued = g.ms2.get_message_queue_size();
    g.clock.set(2999);
    av_win::rz::poll_timers();
    assert_eq!(g.ms2.get_message_queue_size(), queued);
    g.clock.set(3100);
    av_win::rz::poll_timers();
    assert!(!s.timer.is_running(), "one-shot fired");
    drop(s);
    // A message-server tick delivers 0x09DC338F to the splash, which destroys the current screen (deleting the splash) and then creates the region screen. The region screen (0xea659793) becomes the current screen and the only child, and the ready-to-hear-music flag is set.
    g.ms2.on_tick(0);
    let cur = app.current_screen.borrow().clone().expect("region screen");
    assert_eq!(cur.get_id(), av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID);
    assert!(!cur.query_interface(splash::IID_WINSPLASHSCREEN), "splash replaced");
    let kids = app.win.children();
    assert_eq!(kids.len(), 1, "splash deleted");
    assert!(av_win::win::same(&kids[0], cur.as_win()));
    assert!(win_app::ready_to_hear_music());
    drop(cur);
    teardown(g);
}

#[test]
fn splash_click_skips_timer_game_data() {
    let Some(g) = boot() else { return };
    let s = splash_of(&g.app);
    s.on_paint();
    assert!(s.timer.is_running());
    // OnMouseDownL (:190): Stop, then TransitionTimerCallback at once; returns 0.
    assert!(!s.on_mouse_down_l(10, 10, 0));
    assert!(!s.timer.is_running());
    g.clock.set(10_000);
    av_win::rz::poll_timers();
    // Exactly one general post queued for the splash (delivered on the next
    // tick): DoMessage -> DestroyCurrentScreen -> CreateRegionScreen.
    drop(s);
    g.ms2.on_tick(0);
    let cur = g.app.current_screen.borrow().clone().expect("region screen");
    assert_eq!(cur.get_id(), av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID);
    assert_eq!(g.app.win.children().len(), 1);
    drop(cur);
    teardown(g);
}
