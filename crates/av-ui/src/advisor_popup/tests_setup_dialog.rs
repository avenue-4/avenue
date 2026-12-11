use super::*;
use ::av_networks::fakes::FakeAdviceInterface;
use ::av_networks::fakes::Val;
use av_win::controls::r#gen::WinGen;
use av_win::draw::FontInterface as _;

/// A WinHTML that records the `SetupDialog` calls and answers a document height.
struct FakeHtml {
    win: WinRef,
    doc_h: i32,
    log: RefCell<Vec<String>>,
}
impl PopupHTML for FakeHtml {
    fn as_igz_win(&self) -> WinRef {
        self.win.clone()
    }
    fn clear_flag(&self, bit_mask: i32) {
        self.log.borrow_mut().push(format!("ClearFlag({bit_mask:#x})"));
    }
    fn set_document(&self, html: &[u8], base_url: &str) {
        self.log.borrow_mut().push(format!("SetDocument({},{base_url})", String::from_utf8_lossy(html)));
    }
    fn get_document_size(&self) -> (i32, i32) {
        self.log.borrow_mut().push("GetDocumentSize".into());
        (123, self.doc_h)
    }
}

fn mk_win(id: u32, l: i32, t: i32, r: i32, b: i32) -> WinRef {
    let w: WinRef = WinGen::new();
    w.set_id(id);
    w.set_area(l, t, r, b);
    w
}

/// The fake advice answers the interface query for `0x8a09f5f5`, with mood and advisor programmed.
fn advice(mood: i32) -> Rc<FakeAdviceInterface> {
    let a = FakeAdviceInterface::new("adv");
    a.iid(IID_ADVICE, None);
    a.ret("GetMood", mood);
    a.ret("GetAdvisorID", 3);
    // GetTextTitle / GetTextMessage: the fake returns the empty EngineString (it is not Clone,
    // nothing can be programmed); popup_document_colors_fonts_and_bold covers the texts.
    a
}

/// The dialog of the popup: parent 800x600, dialog 300x200, the HTML child (100 high), the
/// child 5 under it and the head (WinGenInterface 4).
struct Tree {
    parent: WinRef,
    dlg: WinRef,
    html_win: WinRef,
    five: WinRef,
    head: WinRef,
}
fn tree() -> Tree {
    let parent = mk_win(1, 0, 0, 800, 600);
    let dlg = mk_win(77, 0, 0, 300, 200);
    let html_win = mk_win(9, 10, 20, 290, 120);
    html_win.set_fill_color_rgb3(0xde, 0xe8, 0xe3);
    let five = mk_win(POPUP_MOVED_CHILD_ID, 7, 180, 57, 195);
    let head = mk_win(POPUP_IMAGE_CHILD_ID, 200, 10, 290, 90);
    assert!(parent.child_add(&dlg));
    assert!(dlg.child_add(&html_win));
    assert!(dlg.child_add(&five));
    assert!(dlg.child_add(&head));
    Tree { parent, dlg, html_win, five, head }
}

/// Text formatting: for a good mood (`< 3`) the text is red with a yellow link; for a bad mood it is blue with a blue link. The `<B>` tag is only used for bold fonts.
#[test]
fn popup_document_colors_fonts_and_bold() {
    let good = popup_document(2, (1, 2, 3), &("Mono".into(), true, 2), "T", &("Arta".into(), false, 3), "M");
    assert_eq!(
        good,
        "<HTML><HEAD></HEAD><BODY TEXT=\"#723939\" BGCOLOR=\"#010203\" LINK=\"#ff0000\"><P><FONT FACE=\"Mono\" SIZE=2><B>T</B></FONT></P><P><FONT FACE=\"Arta\" SIZE=3>M</FONT></P></BODY></HTML>"
    );
    let bad = popup_document(3, (0xde, 0xe8, 0xe3), &("Arta".into(), false, 4), "T", &("X".into(), true, 1), "M");
    assert_eq!(
        bad,
        "<HTML><HEAD></HEAD><BODY TEXT=\"#394472\" BGCOLOR=\"#dee8e3\" LINK=\"#0000ff\"><P><FONT FACE=\"Arta\" SIZE=4>T</FONT></P><P><FONT FACE=\"X\" SIZE=1><B>M</B></FONT></P></BODY></HTML>"
    );
}

/// The font part uses the font name, style flag 1 and size `(size * 4 + 8) / 18` as an unsigned value. With no font, it uses "Arta", not bold, at the given size.
#[test]
fn popup_font_size_and_defaults() {
    let f = av_win::testing::MonoFont::new(6, 12);
    f.set_size(10);
    f.set_style(1, true);
    assert_eq!(popup_font(Some(f.clone() as Rc<dyn av_win::draw::FontInterface>), 9), ("Mono".into(), true, 2));
    f.set_size(0xffff_ffff);
    f.set_style(1, false);
    // 0xffffffff * 4 + 8 wraps to 4: 4 / 18 = 0.
    assert_eq!(popup_font(Some(f as Rc<dyn av_win::draw::FontInterface>), 9), ("Mono".into(), false, 0));
    assert_eq!(popup_font(None, 4), ("Arta".into(), false, 4));
}

/// With the HTML child: the document goes in with base "sc4://" after ClearFlag(0x40), the
/// dialog and the HTML grow by `doc + 20 - html height`, the child 5 goes down as much, the
/// dialog is centred in its parent, the advice is the window's 0xea9f13c0 parameter and the
/// head gets a new AdvisorUIImageWinProc as its win proc.
#[test]
fn setup_dialog_grows_centres_and_installs_the_head() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let wcm = av_win::services::wcm().expect("WCM");
    let title = av_win::testing::MonoFont::new(6, 12);
    title.set_size(14);
    title.set_style(1, true);
    wcm.set_system_font(FONT_POPUP_TITLE.cast_signed(), Some(title));
    wcm.set_system_font(FONT_POPUP_TEXT.cast_signed(), None);
    let tr = tree();
    let html = Rc::new(FakeHtml { win: tr.html_win.clone(), doc_h: 150, log: RefCell::new(Vec::new()) });
    let a = advice(1);
    let adv: Rc<dyn AdviceInterface> = a.clone();
    let t = AdvisorPopupTracker::new();
    t.setup_dialog_with(&tr.dlg, &adv, Some(html.clone() as Rc<dyn PopupHTML>));
    let doc = popup_document(1, (0xde, 0xe8, 0xe3), &("Mono".into(), true, 3), "", &("Arta".into(), false, 3), "");
    assert_eq!(
        *html.log.borrow(),
        ["ClearFlag(0x40)".to_string(), format!("SetDocument({doc},sc4://)"), "GetDocumentSize".into()]
    );
    // 150 + 20 - 100 = 70.
    assert_eq!((tr.dlg.get_w(), tr.dlg.get_h()), (300, 270));
    assert_eq!((tr.html_win.get_w(), tr.html_win.get_h()), (280, 170));
    assert_eq!((tr.five.get_l(), tr.five.get_t()), (7, 250));
    assert_eq!((tr.dlg.get_l(), tr.dlg.get_t()), ((800 - 300) / 2, (600 - 270) / 2));
    let v = tr.dlg.get_param(PARAM_ADVICE).expect("0xea9f13c0");
    assert_eq!(framework::variant::VariantValue::type_id(&v.borrow()), 16);
    let back = variant_advice(&v).expect("GetValUnknown(0x8a09f5f5)");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&back), Rc::as_ptr(&a)));
    let d = t.dialog.borrow().clone().expect("+0x30");
    let wp = av_win::controls::r#gen::as_win_gen(&*tr.head).unwrap().get_win_proc().expect("SetWinProc");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&wp), Rc::as_ptr(&d)));
    assert!(tr.parent.get_child_window_from_id(77).is_some());
    // A second setup replaces (releases) the old `dialog_handle`.
    let weak = Rc::downgrade(&d);
    drop((d, wp));
    t.setup_dialog_with(&tr.dlg, &adv, None);
    assert!(weak.upgrade().is_none());
    assert!(t.dialog.borrow().is_some());
}

/// The growth stops at a 450 high dialog; a document that
/// fits does not resize anything; no head child leaves `dialog_handle` alone.
#[test]
fn setup_dialog_growth_is_capped_and_optional() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let tr = tree();
    tr.head.set_id(40);
    let html = Rc::new(FakeHtml { win: tr.html_win.clone(), doc_h: 1000, log: RefCell::new(Vec::new()) });
    let adv: Rc<dyn AdviceInterface> = advice(4);
    let t = AdvisorPopupTracker::new();
    t.setup_dialog_with(&tr.dlg, &adv, Some(html.clone() as Rc<dyn PopupHTML>));
    // grow = 450 - 200 = 250
    assert_eq!(tr.dlg.get_h(), 450);
    assert_eq!(tr.html_win.get_h(), 350);
    assert_eq!(tr.five.get_t(), 430);
    assert_eq!(tr.dlg.get_t(), (600 - 450) / 2);
    assert!(t.dialog.borrow().is_none());
    let fits = Rc::new(FakeHtml { win: tr.html_win.clone(), doc_h: 330, log: RefCell::new(Vec::new()) });
    t.setup_dialog_with(&tr.dlg, &adv, Some(fits as Rc<dyn PopupHTML>));
    assert_eq!((tr.dlg.get_h(), tr.html_win.get_h(), tr.five.get_t()), (450, 350, 430));
}

/// Without the HTML child (a WinGen 2 does not answer WinHTML) nothing asks the WCM:
/// the dialog is only centred (C division toward zero) and gets the parameter.
#[test]
fn setup_dialog_without_html_child() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    av_win::services::set_wcm(None);
    let parent = mk_win(1, 0, 0, 101, 51);
    let dlg = mk_win(77, 0, 0, 300, 200);
    let two = mk_win(POPUP_HTML_CHILD_ID, 0, 0, 10, 10);
    assert!(parent.child_add(&dlg));
    assert!(dlg.child_add(&two));
    let adv: Rc<dyn AdviceInterface> = advice(0);
    let t = AdvisorPopupTracker::new();
    t.setup_dialog(&dlg, &adv);
    assert_eq!((dlg.get_l(), dlg.get_t()), ((101 - 300) / 2, (51 - 200) / 2));
    assert_eq!((dlg.get_l(), dlg.get_t()), (-99, -74));
    assert!(dlg.get_param(PARAM_ADVICE).is_some());
}

/// The message handler reads the advice back from the dialog parameter. An advice that is no longer valid (flag check 2 fails) closes the dialog: it is disabled and released, and the parameter is cleared. A valid advice lets the message through (attach: true, other: false). A parameter of another type is treated as no advice.
#[test]
fn do_win_proc_message_reads_the_advice_parameter() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let tr = tree();
    let a = advice(1);
    let adv: Rc<dyn AdviceInterface> = a.clone();
    let t = AdvisorPopupTracker::new();
    t.setup_dialog_with(&tr.dlg, &adv, None);
    assert!(t.dialog.borrow().is_some());
    a.on("CheckFlags", |c| c.ret = Val::Int(u64::from(c.int(0) == 2)));
    let mut m = Message::new(MSG_ATTACH, 0, 0, 0);
    assert!(WinProcInterface::do_win_proc_message(&*t, &*tr.dlg, &mut m));
    let mut m = Message::new(0x1234, 0, 0, 0);
    assert!(!WinProcInterface::do_win_proc_message(&*t, &*tr.dlg, &mut m));
    assert!(t.dialog.borrow().is_some());
    a.on("CheckFlags", |c| c.ret = Val::Int(0));
    let mut m = Message::new(0x1234, 0, 0, 0);
    assert!(WinProcInterface::do_win_proc_message(&*t, &*tr.dlg, &mut m));
    assert!(t.dialog.borrow().is_none());
    assert!(tr.dlg.get_param(PARAM_ADVICE).is_none());
    let other = mk_win(78, 0, 0, 10, 10);
    other.set_param(PARAM_ADVICE, Some(av_win::rz::variant(framework::variant::VariantValue::Uint32(5))));
    let mut m = Message::new(0x1234, 0, 0, 0);
    assert!(!WinProcInterface::do_win_proc_message(&*t, &*other, &mut m));
    let _ = framework::refcount::get(&*a);
}
