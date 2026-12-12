//! Covers `ProcessCommand`, and the key post-pass in `DoMessage` (message case 27) that routes Control X to it through the command server.

use super::*;
use av_win::key_accelerator::{WinKeyAccelerator, WinKeyAcceleratorInterface, pack_key};
use av_win::message::{WinPayload, key_flags, msg as wmsg};
use av_win::rz::MessageTarget;
use framework::message2::{MessageServer2, MessageServer2Interface};

/// Records the window manager's modal broadcasts as (type, window handle).
struct ModalRec(Rc<RefCell<Vec<(u32, u64)>>>);

impl MessageTarget for ModalRec {
    fn do_message(&self, m: &mut Message) -> bool {
        self.0.borrow_mut().push((m.msg_type, m.p2));
        true
    }
}

/// The window manager, the game window, the recorded broadcasts and the recorder itself (the
/// message server holds its targets weakly).
type Setup = (Rc<av_win::mgr::WindowManager>, Rc<WinApp>, Rc<RefCell<Vec<(u32, u64)>>>, Rc<dyn MessageTarget>);

/// A window manager with its main window and message server (no canvas, so `DoModalWin`'s
/// loop returns at once), a recorder of `MSG_BEGIN_MODAL`, and the game window under it.
fn setup() -> Setup {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let log = Rc::new(RefCell::new(Vec::new()));
    let t: Rc<dyn MessageTarget> = Rc::new(ModalRec(log.clone()));
    av_win::services::ms().expect("RZ::MS()").add_notification(&t, av_win::ids::MSG_BEGIN_MODAL);
    let app = Application::new("SimCity 4");
    let win = WinApp::new(&app);
    win.set_window_manager(Some(&wm));
    // The app's Weak goes dead with `app`; ProcessCommand does not read it.
    drop(app);
    (wm, win, log, t)
}

fn teardown() {
    ctx().clear_services();
    av_win::services::clear_all();
}

/// 0x2a9496c9 (`OpenCheatCodeDialog`) runs `DoModalWin` on a new CheatCodeEntryDialog (the
/// main window takes it, as it has no parent) and then `DestroyWindow`s it; the result is 0.
#[test]
fn open_cheat_code_dialog_runs_the_modal_dialog_and_destroys_it() {
    let (wm, win, log, _rec) = setup();
    let main = wm.get_main_window().expect("main window");
    let children = main.get_child_count();
    assert_eq!(win.process_command(0x2a94_96c9), 0);
    let begins: Vec<u64> =
        log.borrow().iter().filter(|(t, _)| *t == av_win::ids::MSG_BEGIN_MODAL).map(|&(_, h)| h).collect();
    assert_eq!(begins.len(), 1, "exactly one DoModalWin: {begins:?}");
    // DestroyWindow: shut down (Init flag clear) and under no parent, if still reachable at all.
    if let Some(dlg) = wm.window_from_handle(begins[0]) {
        assert!(!dlg.get_flag(av_win::flags::INITIALIZED), "the dialog is shut down after the modal");
        assert!(dlg.get_parent_win().is_none(), "the dialog is detached after the modal");
    }
    assert_eq!(main.get_child_count(), children, "nothing is left under the main window");
    teardown();
}

/// Any other command is not `ProcessCommand`'s: no dialog, 0.
#[test]
fn other_commands_do_nothing() {
    let (_wm, win, log, _rec) = setup();
    for id in [0, 0x6a93_5e3c, 0x2a94_96c8, u32::MAX] {
        assert_eq!(win.process_command(id), 0);
    }
    assert!(log.borrow().is_empty(), "no modal for other commands: {:?}", log.borrow());
    teardown();
}

/// The key post-pass envelope `{27, target, 5, &key}` of Control X: the accelerator gives
/// 0x2a9496c9, `ExecuteCommand` on the real command server sends it on MS2, the game
/// window's notification (Init's `AddNotification`) reaches `ProcessCommand` and the cheat box
/// goes modal. A key the accelerator does not know is not handled (false) and opens nothing.
#[test]
fn control_x_reaches_the_cheat_code_dialog_through_the_command_server() {
    let (_wm, win, log, _rec) = setup();
    let ms2 = MessageServer2::new();
    let ms2c = ms2.clone();
    let cs =
        av_lib::command::CommandServerImpl::new(Rc::new(move || Some(ms2c.clone() as Rc<dyn MessageServer2Interface>)));
    assert!(cs.init());
    ctx().set_command_server(Some(cs.clone() as Rc<dyn av_iface::sl::CommandServerInterface>));
    let target: TargetRef = win.clone();
    ms2.add_notification(&target, MSG_CHEAT_ENTRY);
    let acc = WinKeyAccelerator::new();
    assert!(acc.init());
    const VK_X: u32 = 0x58;
    assert!(acc.register_accelerator_cmd(pack_key(VK_X, key_flags::CONTROL, true), MSG_CHEAT_ENTRY));
    *win.key_accelerator.borrow_mut() = Some(acc);

    let envelope = |key: u32, mods: u32| {
        let inner = Rc::new(RefCell::new(Message::new(wmsg::KEY_DOWN, u64::from(key), u64::from(mods), 0)));
        Message::new(wmsg::KEY_FILTER_POST, 0, u64::from(wmsg::KEY_DOWN), 0).with_payload(WinPayload::Envelope(inner))
    };
    assert!(!WinInterface::do_message(&*win, &mut envelope(VK_X, 0)), "plain X is no accelerator");
    assert!(log.borrow().is_empty());
    assert!(WinInterface::do_message(&*win, &mut envelope(VK_X, key_flags::CONTROL)));
    let begins = log.borrow().iter().filter(|(t, _)| *t == av_win::ids::MSG_BEGIN_MODAL).count();
    assert_eq!(begins, 1, "Control X opened the cheat box once");
    ms2.remove_notification(&target, MSG_CHEAT_ENTRY);
    teardown();
}

/// A buffered window that counts its presents.
struct Counted {
    win: Window,
    presents: Cell<u32>,
}

impl WinInterface for Counted {
    av_win::impl_win_plumbing!(win);
    fn plot_present(&self) -> bool {
        self.presents.set(self.presents.get() + 1);
        base::plot_present(self)
    }
}

/// Behaviour (live play): the application window, which covers the whole screen and paints every frame, reports that
/// its paint writes nothing on the screen; it still counts every frame, and a clean buffered panel inside it is
/// skipped instead of being presented again every frame. Why: its paint only counts frames, yet its plot used to
/// count as a write over the whole screen before any screen inside it plotted, so nothing in the game was skipped.
#[test]
fn the_app_window_writes_nothing_so_the_clean_panels_inside_it_are_skipped() {
    let (wm, win, _log, _rec) = setup();
    let main = wm.get_main_window().expect("main window");
    let mut areas = Vec::new();
    assert!(win.paint_screen_areas(&mut areas), "the app window says where its paint writes");
    assert!(areas.is_empty(), "nowhere: {areas:?}");
    let app: WinRef = win.clone();
    // Already initialised: its `Init` loads resources and the splash screen, which this test does not need.
    app.set_flag(av_win::flags::INITIALIZED, true);
    app.set_area(0, 0, 800, 600);
    main.child_add(&app);
    app.show_window();
    let panel = av_win::win::finish_new(Counted { win: Window::new(), presents: Cell::new(0) });
    panel.init();
    panel.set_area(10, 10, 110, 60);
    let pr: WinRef = panel.clone();
    app.child_add(&pr);
    panel.set_flag(av_win::flags::PRIVATE_BUFFER, true);
    panel.show_window();
    wm.invalidate_all_windows();
    wm.plot();
    let (presents, frames) = (panel.presents.get(), win.get_frame_count());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(panel.presents.get(), presents, "the clean panel is not presented again");
    assert_eq!(win.get_frame_count(), frames + 3, "the app window still counts every frame");
    teardown();
}

/// Behaviour: the region screen announces itself to the mods: installing it sends `RegionOpened` once, and taking it
/// down sends `RegionClosed` once; taking down another screen (or none) sends nothing. Why: a mod offers its region
/// buttons when the region opens (Giant City's Mega City button) and must hear each change of the region screen
/// exactly once, from the screen lifecycle itself. (The region screen's own constructor needs the game's resources,
/// so a plain window stands in for it.)
#[test]
fn the_region_screen_announces_itself() {
    use crate::mod_cli::test_mod;
    let _turn = crate::mod_boot::decide_turn();
    let dir = tempfile::tempdir().expect("a temp folder");
    test_mod::install(dir.path());
    let (_wm, win, _log, _rec) = setup();
    let screen = || -> WinRef { av_win::win::finish_new(Counted { win: Window::new(), presents: Cell::new(0) }) };
    win.install_region_screen(&screen());
    let while_up = test_mod::lines("a");
    let closed = win.destroy_current_screen();
    let after_close = test_mod::lines("a");
    let nothing_to_close = win.destroy_current_screen();
    win.install_screen(&screen());
    let other_screen_closed = win.destroy_current_screen();
    let lines = test_mod::lines("a");
    av_mods::site::uninstall();
    teardown();
    assert!(closed && !nothing_to_close && other_screen_closed);
    assert_eq!(while_up, ["region opened"]);
    assert_eq!(after_close, ["region opened", "region closed"]);
    assert_eq!(lines, after_close, "only the region screen's changes are announced");
}

/// Behaviour: each paint of the game window is the region jobs' turn: a job the mod asked for on the region screen
/// (no city, so no tick) is packed and its `JobDone` delivered by the next paint. The named source does not exist, so
/// the job ends as `Failed` with the reason and nothing is read or written.
#[test]
fn each_paint_runs_the_region_jobs_turn() {
    use crate::mod_cli::test_mod;
    let _turn = crate::mod_boot::decide_turn();
    let dir = tempfile::tempdir().expect("a temp folder");
    test_mod::install_region_maker(dir.path());
    let (_wm, win, _log, _rec) = setup();
    let args = ["region", "W22 no such region", "W22 never written", "x"].map(str::to_owned).to_vec();
    let answer = av_mods::site::cli_command("maker", args);
    let before = test_mod::lines("maker");
    win.on_paint();
    let after = test_mod::lines("maker");
    av_mods::site::uninstall();
    teardown();
    assert_eq!(answer, Ok(0));
    assert!(before.is_empty(), "{before:?}");
    let [line] = after.as_slice() else { panic!("one JobDone line: {after:?}") };
    assert!(line.starts_with("job done: failed "), "{line}");
}
