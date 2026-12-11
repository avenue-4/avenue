use super::*;
use av_win::win::WinRef;

fn rect(w: &dyn WinInterface) -> (i32, i32, i32, i32) {
    let a = w.get_area();
    (a.left, a.top, a.right, a.bottom)
}

fn child(main: &WinRef, sizes: &[(i32, i32)]) -> Rc<WinSnapshotTaker> {
    let t = WinSnapshotTaker::new();
    // Already started: the ChildAdd does not run the Init.
    t.st.borrow_mut().initialized = true;
    let tw: WinRef = t.clone();
    main.child_add(&tw);
    t.set_area(100, 100, 300, 250);
    t.st.borrow_mut().sizes = sizes.to_vec();
    t
}

#[test]
fn r9_o0_31_go_to_size_index() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let t = child(&main, &[]);
    assert!(!t.go_to_size_index(0));
    t.st.borrow_mut().sizes = vec![(160, 120), (320, 240)];
    // Centro (200, 175): (200 - 80, 175 - 60, +160, +120).
    assert!(t.go_to_size_index(0));
    assert_eq!(rect(&*t), (120, 115, 280, 235));
    assert_eq!(t.st.borrow().size_index, 0);
    // Index past the end: the last one.
    assert!(t.go_to_size_index(7));
    assert_eq!(t.st.borrow().size_index, 1);
    assert_eq!(rect(&*t), (40, 55, 360, 295));
    // Space: next, and after the last one it goes back to 0.
    assert!(t.on_key_down(32, 0));
    assert_eq!(t.st.borrow().size_index, 0);
    assert!(t.on_key_down(32, 0));
    assert_eq!(t.st.borrow().size_index, 1);
    // Leaving to the left/above the parent: AdjustPosition pushes it inside.
    t.set_area(-50, -50, 10, 10);
    assert!(t.go_to_size_index(0));
    assert_eq!(rect(&*t), (0, 0, 160, 120));
}

#[test]
fn r9_o0_31_quality_keys() {
    let t = WinSnapshotTaker::new();
    // (tecla * 5 << 1) - 470, piso 10, teto 100.
    for (k, q) in [(48u32, 10u32), (49, 20), (52, 50), (57, 100)] {
        assert!(t.on_key_down(k, 0));
        assert_eq!(t.st.borrow().quality, q, "tecla {k}");
    }
    // Another key: nothing.
    assert!(t.on_key_down(65, 0));
    assert_eq!(t.st.borrow().quality, 100);
}

#[test]
fn r9_o0_31_mouse_move_centres() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let t = child(&main, &[(160, 120)]);
    assert!(t.on_mouse_move(50, 40, 0));
    // Point (50, 40) of the window = (150, 140) of the parent; centered: (150 - 100, 140 - 75).
    assert_eq!(rect(&*t), (50, 65, 250, 215));
}

#[test]
fn r9_o0_31_init_and_create() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let t = WinSnapshotTaker::new();
    *t.font.borrow_mut() = Some(av_win::testing::MonoFont::new(6, 12));
    t.st.borrow_mut().text = EngineString::from("x");
    let tw: WinRef = t.clone();
    main.child_add(&tw);
    assert!(t.init());
    assert_eq!(t.get_id(), 0x85202c0e);
    assert!(t.st.borrow().initialized);
    // Parent of 800: 160x120, 320x240, 480x360, 640x480 (>= 641) and the 800x600 itself; does not
    // go past 801.
    assert_eq!(*t.st.borrow().sizes, vec![(160, 120), (320, 240), (480, 360), (640, 480), (800, 600)]);
    assert_eq!(t.st.borrow().size_index, 4);
    assert_eq!((t.get_w(), t.get_h()), (800, 600));
    assert_eq!(t.st.borrow().text.as_str(), "x");
    // Already exists: CreateWinSnapshotTaker only shows it.
    t.hide_window();
    assert!(WinSnapshotTaker::create_win_snapshot_taker(&main, 1));
    assert!(t.is_visible());
    assert_eq!(main.win().children().len(), 1);
}
