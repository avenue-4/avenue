use super::*;

fn setup() -> (Rc<av_win::mgr::WindowManager>, WinRef) {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

#[test]
fn ctor_defaults() {
    // `f128` is set to 1; all other fields are zeroed and the lists are empty.
    let s = SubBudgetWindow::blank();
    assert_eq!(s.value_multiplier(), 1);
    assert_eq!(s.ref_count(), 0);
    assert_eq!(s.updating(), 0);
    assert!(s.neighbor_deals.borrow().is_empty());
}

#[test]
fn add_slider_area_and_flags() {
    // Sets the area to `(x, y, x + w, y + 14)`, then sets flag `0x1_0000` to 0, flag `4` to 1, and flag `0x800` to 0.
    let (_wm, main) = setup();
    let s = SubBudgetWindow::blank();
    s.add_slider(&*main, 77, 10, 20, 100, 0, 0, 50, 5);
    let c = main.get_child_window_from_id_recursive(77).expect("slider");
    assert_eq!(c.get_area(), Rect::new(10, 20, 110, 34));
    assert!(!c.get_flag(av_win::flags::PRIVATE_BUFFER));
    assert!(c.get_flag(av_win::flags::ALPHA_BLEND));
    assert!(!c.get_flag(av_win::flags::SORTABLE));
}

#[test]
fn add_text_alignments() {
    // Case 0 moves to `(x, y)`. Case 6 moves to `(x - width, y)` with the area already set to `(r, t, 1000, b)`. Case 99 sets the area to `(x, y, parent_width - 2x, parent_height - y)`.
    let (_wm, main) = setup();
    let s = SubBudgetWindow::blank();
    s.add_text(&*main, 1, 30, 40, "abc", 0, 0, 1, 2, 3);
    let a = main.get_child_window_from_id_recursive(1).unwrap().get_area();
    assert_eq!((a.left, a.top), (30, 40));
    s.add_text(&*main, 2, 300, 40, "abc", 6, 0, 1, 2, 3);
    let a = main.get_child_window_from_id_recursive(2).unwrap().get_area();
    assert_eq!((a.left, a.top), (300 - a.width(), 40));
    s.add_text(&*main, 3, 10, 50, "abc", 99, 0, 1, 2, 3);
    let a = main.get_child_window_from_id_recursive(3).unwrap().get_area();
    // SetArea(l, t, r, b) takes W_parent - 2x and H_parent - y as right and bottom (not width).
    assert_eq!(a, Rect::new(10, 50, 800 - 20, 600 - 50));
}

#[test]
fn window_void_ptr_needs_child_and_type_15() {
    // Returns null if there is no child or the variant is of a different type. For a void-pointer variant, returns its address.
    let (_wm, main) = setup();
    let s = SubBudgetWindow::blank();
    s.add_slider(&*main, 5, 0, 0, 10, 0, 0, 1, 0);
    assert!(window_void_ptr(&*main, 99).is_none());
    assert!(window_void_ptr(&*main, 5).is_none());
    let c = main.get_child_window_from_id_recursive(5).unwrap();
    c.set_param(PARAM_BUDGET_OBJECT, Some(Rc::new(RefCell::new(VariantValue::Uint32(7)))));
    assert!(window_void_ptr(&*main, 5).is_none());
    set_window_void_ptr(&*main, 5, || 0x1234);
    assert_eq!(window_void_ptr(&*main, 5), Some(0x1234));
    assert!(s.get_window_department(&*main, 5).is_none());
    // The registry returns the object alive by its address and releases what died.
    let reg: PtrRegistry<dyn std::any::Any> = PtrRegistry::new();
    let obj: Rc<dyn std::any::Any> = Rc::new(3u8);
    let addr = reg.register(&obj);
    assert!(Rc::ptr_eq(&reg.resolve(addr).unwrap(), &obj));
    drop(obj);
    assert!(reg.resolve(addr).is_none());
}
