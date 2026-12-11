use super::*;

#[test]
fn typed_payload_round_trip() {
    let hit = Rc::new(RefCell::new(HitInfo::default()));
    let m = Message::new(1, 2, 3, 4).with_payload(WinPayload::HitInfo(hit.clone()));
    assert!(Rc::ptr_eq(&m.hit_info().unwrap(), &hit));
    assert!(m.tip_info().is_none() && m.drag_answer().is_none());
    let answer = Rc::new(Cell::new(false));
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::DragAnswer(answer.clone()));
    m.drag_answer().unwrap().set(true);
    assert!(answer.get(), "same cell");
    assert!(m.hit_info().is_none());
    let env = Rc::new(RefCell::new(Message::new(9, 0, 0, 0)));
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::Envelope(env.clone()));
    assert_eq!(m.envelope().unwrap().borrow().msg_type, 9);
    assert!(Rc::ptr_eq(&m.envelope_inner().unwrap(), &env));
    let t = Rc::new(EngineString::from_str("x"));
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::Text(t.clone()));
    assert!(Rc::ptr_eq(&m.text().unwrap(), &t));
    assert!(Message::new(1, 0, 0, 0).payload().is_none());
}

#[test]
fn equality_compares_the_payload_pointer() {
    let a = Rc::new(Cell::new(false));
    let m1 = Message::new(1, 0, 0, 0).with_payload(WinPayload::DragAnswer(a.clone()));
    let m2 = Message::new(1, 0, 0, 0).with_payload(WinPayload::DragAnswer(a));
    let m3 = Message::new(1, 0, 0, 0).with_payload(WinPayload::DragAnswer(Rc::new(Cell::new(false))));
    assert_eq!(m1, m2);
    assert_ne!(m1, m3);
    assert_ne!(m1, Message::new(1, 0, 0, 0));
}

#[test]
fn file_browser_payloads_round_trip() {
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::FileBrowserPath(Rc::new("/a/".into())));
    assert_eq!(m.file_browser_path().unwrap().as_str(), "/a/");
    assert!(m.file_browser_selection().is_none());
    let sel = Selection { kind: 3, ..Default::default() };
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::FileBrowserSelection(Rc::new(sel.clone())));
    assert_eq!(*m.file_browser_selection().unwrap(), sel);
    assert!(m.file_browser_path().is_none());
}

#[test]
fn unknown_payload_round_trip() {
    struct U;
    // the `Rc` is the count: the trait defaults
    impl Object for U {}
    let u: Rc<dyn Object> = Rc::new(U);
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::Unknown(u.clone()));
    assert!(Rc::ptr_eq(&m.unknown().unwrap(), &u));
    let fb = Message::new(1, 0, 0, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit::default())));
    assert!(fb.grid_hit().is_some() && fb.file_browser_cell().is_none());
}
