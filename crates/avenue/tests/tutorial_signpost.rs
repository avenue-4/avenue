//! The region view's tutorial signpost loaded from the real UI script, after a headless boot with the real
//! `GameData` (as `dialog_win_procs.rs`). Skips without the game.
use std::cell::Cell;
use std::rc::Rc;

use av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID;
use avenue::app::Application;

mod common;

fn game_data() -> Option<String> {
    common::game_data_dir().map(|p| p.to_string_lossy().into_owned())
}

/// The framework, the app and the shared tick counter of a booted app.
type Booted = (Rc<av_base::Framework>, Rc<Application>, Rc<Cell<u32>>);

/// The boot of boot.rs up to the region screen.
fn boot() -> Option<Booted> {
    let Some(gd) = game_data() else {
        eprintln!("skip: no GameData");
        return None;
    };
    // SAFETY: single test in this binary sets it before anything reads it.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || n.get())));
    let fw = av_base::Framework::new();
    let app = Application::new("SimCity 4");
    fw.set_application(app.clone());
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
    let win = app.get_win_app().expect("cWinSC4App");
    for _ in 0..5 {
        fw.on_idle();
    }
    now.set(now.get() + 3100);
    for _ in 0..20 {
        fw.on_idle();
        if win.current_screen.borrow().as_ref().is_some_and(|s| s.get_id() == REGION_SCREEN_WINDOW_ID) {
            break;
        }
    }
    for _ in 0..5 {
        fw.on_idle();
    }
    assert_eq!(app.get_app_state(), 1, "region screen");
    Some((fw, app, now))
}

/// Behaviour: the region view's tutorial signpost draws straight to the screen (no private buffer), and its bouncing arrow has a private buffer presented with alpha blending and no erase flag.
/// Why it matters: the arrow is blended each frame over whatever the screen holds, so the screen under it must be restored every frame. `UiBackingStore` does this; without it, a ghost trail of past arrows is left behind.
#[test]
fn tutorial_signpost_arrow_is_alpha_blended_over_the_screen() {
    let Some((_fw, _app, _now)) = boot() else { return };
    use av_win::flags::*;
    let key = av_iface::PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xca53_9343 };
    let sign = av_lib::utility::game_create_window_from_script(&key, None, 0x0a55_1c53).expect("the signpost");
    assert!(!sign.get_flag(PRIVATE_BUFFER), "the signpost draws into its parent's buffer");
    let arrow = sign.get_child_window_from_id_recursive(0x4a63_0000).expect("the arrow");
    assert_eq!(arrow.win().flags() & (PRIVATE_BUFFER | ALPHA_BLEND), PRIVATE_BUFFER | ALPHA_BLEND);
    assert_eq!(arrow.win().flags() & (PRIVATE_BUFFER_TRANSPARENT | PRIVATE_BUFFER_ERASE), 0);
    av_win::services::wm().expect("RZ::WM()").destroy_window(&sign);
    av_win::rz::set_clock(None);
}
