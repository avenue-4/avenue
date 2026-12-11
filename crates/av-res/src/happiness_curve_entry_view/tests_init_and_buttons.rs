use super::*;

fn view(values: &[f32]) -> Rc<GeneralResponseCurveEntryView> {
    av_win::testing::setup(640, 480);
    let base = crate::standard_type_entry_views::StandardTypeEntryView::new();
    let v = GeneralResponseCurveEntryView::with_base(Window::default(), base);
    v.set_area(0, 0, 400, 300);
    *v.value.borrow_mut() = values.to_vec();
    assert!(WinInterface::init(&*v));
    v
}

fn set_text(v: &GeneralResponseCurveEntryView, id: u32, s: &str) {
    let w = v.get_child_window_from_id(id).unwrap();
    query_text_edit(&*w).unwrap().set_text_string(s, false);
}

fn text(v: &GeneralResponseCurveEntryView, id: u32) -> String {
    let w = v.get_child_window_from_id(id).unwrap();
    query_text_edit(&*w).unwrap().get_text_string()
}

fn pts(v: &GeneralResponseCurveEntryView) -> Vec<(f32, f32)> {
    v.points.borrow().iter().map(|p| (p.x, p.y)).collect()
}

#[test]
fn init_layout_and_points() {
    // Odd count: only the complete pairs (resize(count >> 1)).
    let v = view(&[0.0, 1.0, 2.0, 3.0, 9.0]);
    assert_eq!(pts(&v), vec![(0.0, 1.0), (2.0, 3.0)]);
    for id in [
        ID_ADD_BUTTON,
        ID_DELETE_BUTTON,
        ID_PREV_BUTTON,
        ID_NEXT_BUTTON,
        ID_X_INPUT,
        ID_Y_INPUT,
        ID_VALUE_LABEL,
        ID_GRAPH,
    ] {
        assert!(v.get_child_window_from_id(id).is_some(), "{id}");
    }
    let add = v.get_child_window_from_id(ID_ADD_BUTTON).unwrap();
    let del = v.get_child_window_from_id(ID_DELETE_BUTTON).unwrap();
    let prev = v.get_child_window_from_id(ID_PREV_BUTTON).unwrap();
    let next = v.get_child_window_from_id(ID_NEXT_BUTTON).unwrap();
    assert_eq!((add.get_l(), add.get_t()), (5, 5));
    assert_eq!(del.get_l(), add.get_w() + 10);
    assert_eq!(prev.get_l(), del.get_w() + add.get_w() + 15);
    assert_eq!(next.get_l(), prev.get_l() + prev.get_w() + 5);
    let lbl = v.get_child_window_from_id(ID_VALUE_LABEL).unwrap();
    assert_eq!(lbl.get_w(), v.get_w() - 10);
    let g = v.get_child_window_from_id(ID_GRAPH).unwrap();
    assert_eq!((g.get_l(), g.get_r(), g.get_b()), (5, v.get_w() - 5, v.get_h() - 5));
    assert_eq!(g.get_t(), lbl.get_b() + 5);
}

#[test]
fn button_presses() {
    let v = view(&[1.0, 10.0, 3.0, 30.0]);
    // Add: inserts the point before the first existing x value that is larger.
    set_text(&v, ID_X_INPUT, "2");
    set_text(&v, ID_Y_INPUT, "20");
    assert!(v.do_button_press(ID_ADD_BUTTON));
    assert_eq!(pts(&v), vec![(1.0, 10.0), (2.0, 20.0), (3.0, 30.0)]);
    // Add with equal x (|dx| < 1e-5): only swaps y.
    set_text(&v, ID_X_INPUT, "2.000001");
    set_text(&v, ID_Y_INPUT, "-5");
    assert!(v.do_button_press(ID_ADD_BUTTON));
    assert_eq!(pts(&v), vec![(1.0, 10.0), (2.0, -5.0), (3.0, 30.0)]);
    // Add com x maior que todos: push_back.
    set_text(&v, ID_X_INPUT, "7");
    set_text(&v, ID_Y_INPUT, "70");
    assert!(v.do_button_press(ID_ADD_BUTTON));
    assert_eq!(pts(&v).len(), 4);
    // Next do último volta ao primeiro; Previous do primeiro vai ao último.
    set_text(&v, ID_X_INPUT, "7");
    assert!(v.do_button_press(ID_NEXT_BUTTON));
    assert_eq!(text(&v, ID_X_INPUT), "1.000000");
    assert_eq!(text(&v, ID_Y_INPUT), "10.000000");
    assert!(v.do_button_press(ID_PREV_BUTTON));
    assert_eq!(text(&v, ID_X_INPUT), "7.000000");
    // Delete do último: o ponto atual vira o anterior.
    assert!(v.do_button_press(ID_DELETE_BUTTON));
    assert_eq!(pts(&v), vec![(1.0, 10.0), (2.0, -5.0), (3.0, 30.0)]);
    assert_eq!(text(&v, ID_X_INPUT), "3.000000");
    // Delete the first: the current one is the one that occupies the position.
    set_text(&v, ID_X_INPUT, "1");
    assert!(v.do_button_press(ID_DELETE_BUTTON));
    assert_eq!(text(&v, ID_X_INPUT), "2.000000");
    // x that does not exist: Delete/Next return false; unknown ID: false.
    set_text(&v, ID_X_INPUT, "99");
    assert!(!v.do_button_press(ID_DELETE_BUTTON));
    assert!(!v.do_button_press(ID_NEXT_BUTTON));
    assert!(!v.do_button_press(ID_GRAPH));
    // OnCommand: only the button code.
    assert!(!v.on_command(1, u64::from(ID_ADD_BUTTON)));
}

/// Requests the system font used for the scatter graph's symbol and axis labels.
#[test]
fn init_uses_system_font_0x68963c4c() {
    av_win::testing::setup(640, 480);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    let wcm = av_win::services::wcm().expect("RZ::WCM()");
    wcm.set_system_font(0x6896_3c4c, Some(font.clone()));
    wcm.set_system_font(0x6896_f04c, None);
    let base = crate::standard_type_entry_views::StandardTypeEntryView::new();
    let v = GeneralResponseCurveEntryView::with_base(Window::default(), base);
    v.set_area(0, 0, 400, 300);
    assert!(WinInterface::init(&*v));
    let gw = v.get_child_window_from_id(ID_GRAPH).expect("graph child");
    let sg = query_scatter_graph(&*gw).expect("cIGZScatterGraph");
    let sym = sg.scatter_graph().symbol_font.borrow().clone().expect("symbol font");
    assert!(Rc::ptr_eq(&sym, &font));
    let g = query_graph(&*gw).expect("cIGZGraph");
    let lbl = g.graph().axis_label_font[0].borrow().clone().expect("axis 0 label font");
    assert!(Rc::ptr_eq(&lbl, &font));
}
