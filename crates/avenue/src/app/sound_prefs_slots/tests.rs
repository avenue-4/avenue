use super::*;

/// The calls a [`Fake`] slot object has received: the slot offset and its integer arguments.
type CallLog = Rc<RefCell<Vec<(u16, Vec<u64>)>>>;

/// A slot object that answers one slot with a fixed result and logs every call.
struct Fake {
    log: CallLog,
    answers: HashMap<u16, VRet>,
}

impl ComObj for Fake {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        self.log
            .borrow_mut()
            .push((off, args.iter().map(|a| if let VArg::I(v) = a { *v } else { u64::MAX }).collect()));
        self.answers.get(&off).cloned().unwrap_or_default()
    }
}

fn fake(log: &CallLog, answers: Vec<(u16, VRet)>) -> Rc<dyn ComObj> {
    Rc::new(Fake { log: log.clone(), answers: answers.into_iter().collect() })
}

#[test]
fn get_property_value_u32_walks_holder_property_variant() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let var = fake(&log, vec![(0xc0, VRet { i: 1, words: vec![1234], ..Default::default() })]);
    let prop = fake(&log, vec![(0x30, VRet { obj: Some(var), ..Default::default() })]);
    let holder = fake(&log, vec![(0x28, VRet { obj: Some(prop), ..Default::default() })]);
    let mut v = 7;
    assert!(get_property_value_u32(&*holder, 0x4a7c_b3bb, &mut v));
    assert_eq!(v, 1234);
    let offs: Vec<u16> = log.borrow().iter().map(|(o, _)| *o).collect();
    assert_eq!(offs, vec![0x28, 0x30, 0xc0]);
    assert_eq!(log.borrow()[0].1, vec![0x4a7c_b3bb]);
    // No property: false, the value untouched, nothing else called.
    log.borrow_mut().clear();
    let empty = fake(&log, vec![]);
    let mut v = 7;
    assert!(!get_property_value_u32(&*empty, 1, &mut v));
    assert_eq!(v, 7);
    assert_eq!(log.borrow().len(), 1);
}

#[test]
fn get_property_value_u32_returns_the_variant_result() {
    let log = Rc::new(RefCell::new(Vec::new()));
    // GetValUint32 false (not a u32 variant): false, value kept.
    let var = fake(&log, vec![(0xc0, VRet::default())]);
    let prop = fake(&log, vec![(0x30, VRet { obj: Some(var), ..Default::default() })]);
    let holder = fake(&log, vec![(0x28, VRet { obj: Some(prop), ..Default::default() })]);
    let mut v = 9;
    assert!(!get_property_value_u32(&*holder, 1, &mut v));
    assert_eq!(v, 9);
}

#[test]
fn gs_converts_rgb_to_native() {
    let gs = GsObj(av_win::testing::TestGraphicSystem::new(4, 4));
    let r = gs.vcall(0x118, &[VArg::I(237), VArg::I(243), VArg::I(240)]);
    assert_eq!(r.i.trunc::<u32>(), av_win::types::pack_rgb(237, 243, 240));
    assert_eq!(gs.vcall(0x8, &[]).i, 1);
}

#[test]
#[should_panic(expected = "not called by cSC4AudioPreferencesWinProc")]
fn gs_unused_slot_is_unreachable() {
    GsObj(av_win::testing::TestGraphicSystem::new(4, 4)).vcall(0x78, &[]);
}

#[test]
fn button_slots_drive_the_gzwin_button() {
    let b = new_win_btn();
    b.vcall(0x178, &[VArg::I(0x2a5b_a8a9)]);
    b.vcall(0x48, &[VArg::I(1)]);
    assert_eq!(b.vcall(0x50, &[]).i, 1);
    b.vcall(0x48, &[VArg::I(0)]);
    assert_eq!(b.vcall(0x50, &[]).i, 0);
    let w = win_of(Some(&b)).unwrap();
    assert_eq!(w.get_id(), 0x2a5b_a8a9);
    // AsWin is one object: the dialog compares its pointers.
    let a1 = b.vcall(0x18, &[]).obj.unwrap();
    let a2 = b.vcall(0x18, &[]).obj.unwrap();
    assert!(Rc::ptr_eq(&a1, &a2));
    // SetFlag / GetFlag through the WinInterface face (flag 2: enabled).
    a1.vcall(0x220, &[VArg::I(2), VArg::I(0)]);
    assert_eq!(a1.vcall(0x218, &[VArg::I(2)]).i, 0);
    a1.vcall(0x220, &[VArg::I(2), VArg::I(1)]);
    assert_eq!(a1.vcall(0x218, &[VArg::I(2)]).i, 1);
    // The null image of SetStyle / SetBuffer.
    assert!(image_of(0).is_none());
    b.vcall(0x88, &[VArg::I(0)]);
    b.vcall(0x168, &[VArg::I(2), VArg::I(0x8a5c_324a)]);
    assert_eq!(btn::as_btn(&*w).unwrap().get_sound_id(2), 0x8a5c_324a);
}

#[test]
#[should_panic(expected = "not an image of cSLBuffer")]
fn unknown_image_handle_is_loud() {
    image_of(0x1234);
}

#[test]
fn faces_follow_the_iid() {
    let w: WinRef = btn::WinBtn::new();
    assert_eq!(WinObj::for_iid(w.clone(), IID_IGZWINBTN).face, Face::Btn);
    assert_eq!(WinObj::for_iid(w.clone(), IID_IGZWINSLIDER).face, Face::Slider);
    assert_eq!(WinObj::for_iid(w.clone(), IID_IGZWINGRID).face, Face::Grid);
    assert_eq!(WinObj::for_iid(w.clone(), IID_IGZWINGEN).face, Face::Gen);
    let o = WinObj::for_iid(w.clone(), IID_IGZWIN);
    assert_eq!(o.face, Face::Win);
    // The WinInterface face is itself.
    assert!(Rc::ptr_eq(&o.as_igz_win(), &o));
    assert!(win_of(None).is_none());
}

#[test]
fn bridge_hands_back_the_dialog_face() {
    let wp = AudioPreferencesWinProc::new();
    let w: WinRef = btn::WinBtn::new();
    let g: Rc<dyn ComObj> = WinObj::new(w.clone(), Face::Gen);
    *wp.script_window.borrow_mut() = Some(g.clone());
    let face = AudioPrefsWinProcBridge::face_of(wp.script_window.borrow().as_ref(), &*w).unwrap();
    let as_win = g.vcall(0x18, &[]).obj.unwrap();
    assert!(Rc::ptr_eq(&face, &as_win));
    // Another window is not the dialog.
    let other: WinRef = btn::WinBtn::new();
    assert!(AudioPrefsWinProcBridge::face_of(wp.script_window.borrow().as_ref(), &*other).is_none());
    let mut m = Message::default();
    let bridge = AudioPrefsWinProcBridge(Rc::downgrade(&wp));
    assert!(!bridge.do_win_proc_message(&*other, &mut m));
    wp.script_window.borrow_mut().take();
}
