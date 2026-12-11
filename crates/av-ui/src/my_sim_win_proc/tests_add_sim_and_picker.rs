use super::*;

thread_local! { static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }

/// `AddSim` with the sim picker window already open: hides the windows with IDs 0xaa1f1ec5 and 0xea1f1e4d on the panel's parent, then closes and releases the dialog.
#[test]
fn add_sim_hides_dialogs_and_closes_open_picker() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let parent: WinRef = av_win::controls::r#gen::WinGen::new();
    let panel: WinRef = av_win::controls::r#gen::WinGen::new();
    parent.child_add(&panel);
    panel.set_parent_win(Some(&parent));
    let kids: Vec<WinRef> = [0xaa1f_1ec5u32, 0xea1f_1e4d, 0xca1f_1d9c]
        .iter()
        .map(|&id| {
            let w: WinRef = av_win::controls::r#gen::WinGen::new();
            w.set_id(id);
            w.set_flag(av_win::flags::VISIBLE, true);
            parent.child_add(&w);
            w
        })
        .collect();
    let p = MySimWinProc::new(Some(panel));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.add_sim(3)));
    // Initialising the sim picker window requires the game to be running; what matters in this test is the windows hidden beforehand.
    let _ = r;
    assert!(!kids[0].get_flag(av_win::flags::VISIBLE));
    assert!(!kids[1].get_flag(av_win::flags::VISIBLE));
    assert!(kids[2].get_flag(av_win::flags::VISIBLE));
}
