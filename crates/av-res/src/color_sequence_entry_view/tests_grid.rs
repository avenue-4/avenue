use super::*;

fn setup_view(pairs: &[(u32, u32)]) -> Rc<ColorSequenceEntryView> {
    av_win::testing::setup(640, 480);
    let v = ColorSequenceEntryView::create();
    v.set_area(0, 0, 300, 200);
    *v.entries.borrow_mut() = pairs.to_vec();
    assert!(WinInterface::init(&*v));
    v
}

fn row(v: &ColorSequenceEntryView, r: i32) -> (String, String) {
    let gw = v.grid();
    let g = query_grid(&*gw).unwrap();
    (g.get_cell_text_value(0, r).unwrap_or_default(), g.get_cell_text_value(1, r).unwrap_or_default())
}

fn cmd(v: &ColorSequenceEntryView, id: u32) -> bool {
    let mut m = Message::new(MSG_COMMAND, u64::from(WIN_CMD_BUTTON), u64::from(id), 0);
    WinInterface::do_message(v, &mut m)
}

#[test]
fn init_builds_buttons_and_grid() {
    let v = setup_view(&[(0, 0xff102030), (128, 0x80ffffff)]);
    // The three buttons (IDs -368265587, 1242347153, 705543662) and the grid (-1442206989).
    for id in [ID_ADD_BUTTON, ID_DELETE_BUTTON, ID_REFRESH_BUTTON, ID_GRID] {
        assert!(v.get_child_window_from_id(id).is_some(), "{id:#x}");
    }
    let add = v.get_child_window_from_id(ID_ADD_BUTTON).unwrap();
    let del = v.get_child_window_from_id(ID_DELETE_BUTTON).unwrap();
    assert_eq!((add.get_l(), add.get_t()), (5, 5));
    assert_eq!(del.get_l(), add.get_r());
    assert_eq!(v.grid().get_t(), add.get_b());
    // "%d" e "%08lx" (RefreshGridRow).
    assert_eq!(row(&v, 0), ("0".into(), "ff102030".into()));
    assert_eq!(row(&v, 1), ("128".into(), "80ffffff".into()));
    // Init again: the init flag returns true without redoing it.
    assert!(WinInterface::init(&*v));
}

#[test]
fn add_delete_refresh() {
    let v = setup_view(&[(0, 1), (10, 2), (20, 3)]);
    // Add without a selection duplicates the last row.
    assert!(cmd(&v, ID_ADD_BUTTON));
    assert_eq!(*v.entries.borrow(), vec![(0, 1), (10, 2), (20, 3), (20, 3)]);
    assert_eq!(row(&v, 3), ("20".into(), "00000003".into()));
    // Delete without a selection: nothing.
    assert!(cmd(&v, ID_DELETE_BUTTON));
    assert_eq!(v.entries.borrow().len(), 4);
    // Another command code: false; another button ID: true.
    let mut m = Message::new(MSG_COMMAND, 1, u64::from(ID_ADD_BUTTON), 0);
    assert!(!WinInterface::do_message(&*v, &mut m));
    assert!(cmd(&v, 12345));
    // Delete com a linha 1 selecionada.
    let gw = v.grid();
    let g = query_grid(&*gw).unwrap();
    g.set_selection(0, 1);
    assert!(cmd(&v, ID_DELETE_BUTTON));
    assert_eq!(*v.entries.borrow(), vec![(0, 1), (20, 3), (20, 3)]);
    // Add with row 0 selected: the copy goes into position 1.
    g.set_selection(0, 0);
    assert!(cmd(&v, ID_ADD_BUTTON));
    assert_eq!(*v.entries.borrow(), vec![(0, 1), (0, 1), (20, 3), (20, 3)]);
    // Refresh: SortColumn by position (atoi) and rereads position and color (strtoul base 16).
    g.set_cell_text_value(0, 0, Some(b"30"), 0, 1, true);
    g.set_cell_text_value(1, 0, Some(b"abc"), 0, 1, true);
    assert!(cmd(&v, ID_REFRESH_BUTTON));
    let e = v.entries.borrow().clone();
    assert_eq!(e[3], (30, 0xabc));
    assert_eq!(e.iter().map(|p| p.0).collect::<Vec<_>>(), vec![0, 20, 20, 30]);
    // Messages that are not in the switch: false; grid rows: true.
    let mut m = Message::new(0x1234, 0, 0, 0);
    assert!(!WinInterface::do_message(&*v, &mut m));
    let mut m = Message::new(owner_draw::VERTICAL_LINE, 0, 0, 0);
    assert!(WinInterface::do_message(&*v, &mut m));
}
