//! Covers the general-purpose dialog's behaviour: the interface lookup, initialisation per background style, the paint calls, dragging and mouse forwarding for fixed dialogs, the command callback, and the Add* helpers.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::gen_dlg::{
    self, ControlSetFont, Ctor, TextEditSetTextBytes, WinGenDlg, WinGenDlgInterface, style,
};
use av_win::controls::text;
use av_win::draw::{BufferInterface, FontInterface};
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::services;
use av_win::testing::{self, MemBuffer};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;
use framework::cast::*;
use framework::math::Rect;

fn env() -> (Rc<WindowManager>, WinRef, Rc<RecFont>) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let wcm = services::wcm().unwrap();
    let caption_font = RecFont::new(6, 12);
    let f: Rc<dyn FontInterface> = caption_font.clone();
    wcm.set_system_font(gen_dlg::FONT_CAPTION, Some(f));
    let f: Rc<dyn FontInterface> = RecFont::new(5, 10);
    wcm.set_system_font(gen_dlg::FONT_CONTROLS, Some(f));
    (wm, main, caption_font)
}

fn dlg_at(main: &WinRef, st: u32) -> Rc<WinGenDlg> {
    let d = WinGenDlg::new(st);
    d.set_area(100, 100, 400, 300);
    assert!(main.child_add(&as_ref(&d)));
    d
}

#[test]
fn constants_query_interface_and_defaults() {
    let (_wm, _main, _f) = env();
    // Interface queries for ID 1 or 0x20FEDAA6 return the interface pointer.
    assert_eq!(gen_dlg::IID_IGZWINGENDLG, 553573030);
    let d = WinGenDlg::new(style::FILL);
    for iid in [1, 553573030, ids::IID_IGZWIN, ids::IID_GZWIN_BASE] {
        assert!(d.query_interface(iid));
    }
    assert!(!d.query_interface(ids::IID_IGZWINBTN));
    assert!(gen_dlg::as_win_gen_dlg(d.as_win()).is_some());
    // Construction only sets the style.
    assert_eq!(d.get_style(), style::FILL);
    assert!(d.font().is_none() && d.caption_font().is_none() && d.background().is_none());
    // Default border widths and the dialog edge rectangle.
    assert_eq!(gen_dlg::DEFAULT_BORDER_WIDTHS, Rect::new(6, 23, 6, 8));
    assert_eq!(gen_dlg::DIALOG_EDGE_RECT, Rect::new(0, 0, 24, 24));
    assert_eq!(gen_dlg::BMP_DIALOG, -929677613);
    assert_eq!(gen_dlg::COLOR_CONTROL_FILL, 1754677103);
    assert_eq!(gen_dlg::TEXT_EDIT_STYLE, 4607);
    // Not registered with the director.
    assert!(!av_win::com::registered_clsids().contains(&553573030));
}

#[test]
fn init_per_style() {
    let (_wm, main, _f) = env();
    // FILL needs no background; the fonts come from the WCM.
    let d = dlg_at(&main, style::FILL);
    assert!(d.font().is_some() && d.caption_font().is_some());
    assert_eq!(d.get_border_widths(), Rect::new(0, 0, 0, 0), "only EDGE sets them");
    // EDGE without SystemBMP(-929677613): Init fails.
    let e = WinGenDlg::new(style::EDGE);
    e.set_area(0, 0, 100, 100);
    assert!(!main.child_add(&as_ref(&e)));
    // With it: the background, a private buffer, the default border widths.
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(72, 72);
    services::wcm().unwrap().set_system_bmp(gen_dlg::BMP_DIALOG, Some(bmp));
    let e = dlg_at(&main, style::EDGE);
    assert!(e.background().is_some());
    assert!(e.get_flag(PRIVATE_BUFFER));
    assert_eq!(e.get_border_widths(), gen_dlg::DEFAULT_BORDER_WIDTHS);
    // BITMAP without SetBackground fails, with it succeeds.
    let b = WinGenDlg::new(style::BITMAP);
    assert!(!main.child_add(&as_ref(&b)));
    let b = WinGenDlg::new(style::BITMAP);
    b.set_background(Some(MemBuffer::new(10, 10)));
    assert!(main.child_add(&as_ref(&b)));
    // Without a WCM Init succeeds before doing anything.
    services::set_wcm(None);
    let n = WinGenDlg::new(style::EDGE);
    assert!(main.child_add(&as_ref(&n)));
    assert!(n.font().is_none());
    // Shutdown: hidden, EDGE drops the private buffer, references released.
    assert!(e.shutdown());
    assert!(!e.is_visible() && e.win.private_buffer_ref().is_none());
    assert!(e.background().is_none() && e.font().is_none() && e.caption_font().is_none());
}

#[test]
fn paint_calls() {
    let (_wm, main, font) = env();
    // FILL: SetColor(fill), Fill(area).
    let d = dlg_at(&main, style::FILL);
    d.set_fill_color_rgb(0x123456);
    take_dc_log(&*d);
    assert!(d.on_paint());
    let a = d.win.area_to_draw_to();
    assert_eq!(
        take_dc_log(&*d),
        ["SetColor(0x123456)".to_string(), format!("Fill({},{},{},{})", a.left, a.top, a.right, a.bottom)]
    );
    // BITMAP: Blt(background, its area, area).
    let b = WinGenDlg::new(style::BITMAP);
    b.set_background(Some(MemBuffer::new(10, 20)));
    b.set_area(0, 0, 50, 60);
    assert!(main.child_add(&as_ref(&b)));
    take_dc_log(&*b);
    b.on_paint();
    let a = b.win.area_to_draw_to();
    assert_eq!(take_dc_log(&*b), [format!("Blt(0,0,10,20 -> {},{},{},{})", a.left, a.top, a.right, a.bottom)]);
    // EDGE: DrawBltEdge with the 24x24 tile; then, with a caption, the
    // caption font's DrawTextParagraph centred in the 23-pixel strip.
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(72, 72);
    services::wcm().unwrap().set_system_bmp(gen_dlg::BMP_DIALOG, Some(bmp));
    let e = dlg_at(&main, style::EDGE);
    take_dc_log(&*e);
    font.take();
    e.on_paint();
    let l = take_dc_log(&*e);
    assert_eq!(l[0], "PushState");
    assert!(l[2].starts_with("Blt(0,0,24,24 -> 0,0,24,24)"), "{l:?}");
    assert!(font.draws().is_empty(), "no caption, no text");
    e.set_caption("Dialog");
    e.on_paint();
    // (23 - CharHeight) / 2 = 5; alignment 1; colours 0x8000000.
    assert_eq!(font.draws(), ["DrawTextParagraph(0,5,300,23,\"Dialog\",1,0x8000000,0x8000000,false)"]);
    // Other styles: Init needs a background (only FILL does without), and
    // Paint draws nothing.
    let o = WinGenDlg::new(7);
    o.set_area(0, 0, 10, 10);
    assert!(!main.child_add(&as_ref(&o)));
    let o = WinGenDlg::new(7);
    o.set_area(0, 0, 10, 10);
    o.set_background(Some(MemBuffer::new(5, 5)));
    assert!(main.child_add(&as_ref(&o)));
    take_dc_log(&*o);
    assert!(o.on_paint());
    assert!(take_dc_log(&*o).is_empty());
}

#[test]
fn dragging_and_forwarding_mouse_moves() {
    let (wm, main, _f) = env();
    let log = log();
    let parent = Rec::new("parent", &log);
    parent.set_area(50, 50, 700, 500);
    assert!(main.child_add(&as_ref(&parent)));
    let d = WinGenDlg::new(style::FILL);
    d.set_area(100, 100, 300, 200);
    assert!(parent.child_add(&as_ref(&d)));
    // MOVEABLE (Window default): down sets the drag flag and captures.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 160, 160, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(d.get_flag(gen_dlg::DRAGGING));
    let dw: WinRef = d.clone();
    assert!(Rc::ptr_eq(&wm.get_capture().unwrap(), &dw));
    let mut m = Message::mouse(msg::MOUSE_MOVE, 170, 165, 0, 0);
    wm.process_mouse_message(&mut m);
    assert_eq!(d.get_area(), Rect::new(110, 105, 310, 205));
    let mut m = Message::mouse(msg::MOUSE_UP_L, 170, 165, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(!d.get_flag(gen_dlg::DRAGGING) && wm.get_capture().is_none());
    // Not MOVEABLE: no drag flag; moves go to the parent in its coordinates
    // with the key flags as p3 (SendMsg(parent, 13, x, y, flags)).
    d.set_flag(MOVEABLE, false);
    assert!(d.on_mouse_down_l(5, 5, 0));
    assert!(!d.get_flag(gen_dlg::DRAGGING));
    d.on_mouse_up_l(5, 5, 0);
    take(&log);
    assert!(d.on_mouse_move(5, 6, 0x10));
    // (110 + 5, 105 + 6) in the parent; the flags (0x10) land in p3's low
    // half, so the parent reads key flags 0.
    assert_eq!(take(&log), ["parent:move(115,111)"]);
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

thread_local! {
    static CALLS: RefCell<Vec<(u32, u32, bool)>> = const { RefCell::new(Vec::new()) };
}

/// The callback with or without a context (the original's `void* ctx`, captured here).
fn callback(with_ctx: bool) -> gen_dlg::CommandCallback {
    let ctx: Option<Rc<u8>> = with_ctx.then(|| Rc::new(1u8));
    Rc::new(move |code, param| CALLS.with(|c| c.borrow_mut().push((code, param, ctx.is_some()))))
}

fn calls() -> Vec<(u32, u32, bool)> {
    CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

#[test]
fn commands_and_the_callback() {
    let (wm, main, _f) = env();
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let d = dlg_at(&main, style::FILL);
    let log = log();
    let child = Rec::new("child", &log);
    child.set_id(33);
    assert!(d.child_add(&as_ref(&child)));
    // No callback: nothing; OnCommand is always false.
    assert!(!d.on_command(5, 6));
    d.set_command_callback(Some(callback(true)));
    assert!(!d.on_command(5, 6));
    assert_eq!(calls(), [(5, 6, true)]);
    // A button activation with a child window as the parameter: the callback.
    let h = child.win.handle();
    assert!(!d.on_command(btn::NOTIFY_ACTIVATED, h));
    assert_eq!(calls(), [(btn::NOTIFY_ACTIVATED, h.trunc::<u32>(), true)]);
    // With something that is not a child (e.g. a button ID): nothing.
    assert!(!d.on_command(btn::NOTIFY_ACTIVATED, 0x1234_5678));
    assert!(calls().is_empty());
    // A child with ID 0: EndModal(this, 0), no callback.
    child.set_id(0);
    assert!(!d.on_command(btn::NOTIFY_ACTIVATED, h));
    assert!(calls().is_empty());
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: d.win.handle(), data2: 0 }));
    d.set_command_callback(None);
    assert!(!d.on_command(5, 6));
    assert!(calls().is_empty());
}

#[test]
fn add_helpers_through_the_control_manager() {
    let (_wm, main, _f) = env();
    let d = dlg_at(&main, style::FILL);
    let r = Rect::new(10, 30, 110, 50);
    // AddBtn: WCM CreateButton(0, caption), SetID(the low 32 bits of its
    // address), the area, a child.
    let b = d.add_btn(&r, "Go").expect("button");
    assert_eq!(b.get_caption(), "Go");
    assert_eq!(b.get_id(), (Rc::as_ptr(&b).cast::<()>() as usize).trunc::<u32>());
    // SetArea comes before ChildAdd, whose Init fits the button to its
    // content (FIT_TO_CONTENT is one of WinBtn's default flags): the
    // position stays, the size is GetMinMaxInfo's minimum.
    assert_eq!((b.get_l(), b.get_t()), (r.left, r.top));
    let mut mm = Rect::new(0, 0, 0, 0);
    assert!(btn::as_btn(&*b).unwrap().get_min_max_info(&mut mm));
    assert_eq!((b.get_w(), b.get_h()), (mm.left, mm.top));
    assert!(d.child_exists(&b));
    // Such an ID is not the window, so its activation reaches no callback.
    d.set_command_callback(Some(callback(false)));
    calls();
    d.on_command(btn::NOTIFY_ACTIVATED, u64::from(b.get_id()));
    assert!(calls().is_empty());
    // AddCheck: CreateButton(4, 0, caption): a radio / check button, ID 0.
    let c = d.add_check(&r, "Check").unwrap();
    assert_eq!(btn::as_btn(&*c).unwrap().get_style(), btn::style::RADIO_CHECK);
    assert_eq!(c.get_id(), 0);
    // AddBMP: CreateWinBMP(0, image, false).
    let img: Rc<dyn BufferInterface> = MemBuffer::new(4, 4);
    let bm = d.add_bmp(&r, Some(img)).unwrap();
    assert!(av_win::controls::bmp::as_bmp(&*bm).is_some());
    assert_eq!(bm.get_area(), r);
    // AddText: CreateLabel(0, caption), the dialog font, the alignment,
    // notify-parent, opaque unless transparent, the control fill, at the back.
    services::wcm().unwrap().set_default_color_rgb(gen_dlg::COLOR_CONTROL_FILL, 9, 8, 7);
    let t = d.add_text(&r, "Label", 4, true).unwrap();
    let ti = text::query_text(&*t).unwrap();
    assert_eq!(ti.get_alignment(), 4);
    assert!(ti.get_win_text_flag(text::text_flag::NOTIFY_PARENT));
    assert!(!ti.is_background_opaque());
    assert_eq!(t.get_fill_color_rgb(), 0x090807);
    assert!(Rc::ptr_eq(d.win.children().last().unwrap(), &t), "ChildToBack");
    assert!(!t.get_flag(SORTABLE));
    let t2 = d.add_text(&r, "Opaque", 0, false).unwrap();
    assert!(text::query_text(&*t2).unwrap().is_background_opaque());
    // The value controls through the control manager's factories.
    let s = d.add_slider(&r, 0, 1, 2, 3).expect("slider");
    assert!(av_win::controls::slider::as_slider(&*s).is_some());
    assert_eq!(s.get_area(), r);
    assert!(d.scrollbar(&r, 0, 1, 2, 3).is_some_and(|w| av_win::controls::scrollbar::as_scrollbar(&*w).is_some()));
    assert!(d.add_spinner(&r, 0, 1, 2).is_some_and(|w| av_win::controls::spinner::as_spinner(&*w).is_some()));
    assert!(d.add_line_input(&r).is_some_and(|w| av_win::controls::line_input::as_line_input(&*w).is_some()));
    // The graphs are built directly (`new WinLineGraph`).
    assert!(d.add_line_graph(&r).is_some());
    // The list box through COM (new WinListBox(false)) and the option
    // group through CreateOptGrp.
    assert!(d.add_list_box(&r).is_some_and(|w| av_win::controls::list_box::as_list_box(&*w).is_some()));
    // CreateOptGrp; its caption and buttons come from CreateDefaultCtrl.
    assert!(d.add_option_group(&r, "x").is_some_and(|w| av_win::controls::opt_grp::as_opt_grp(&*w).is_some()));
    // The text edit through COM (new WinTextEdit(0x11FF)), its text set.
    let te = d.add_text_edit(&r, "xyz").expect("text edit");
    assert!(
        av_win::controls::text_edit::as_text_edit(&*te)
            .is_some_and(|t| av_win::controls::text_edit::WinTextEditInterface::text_edit_data(t).text() == b"xyz")
    );
    // The combo through the construction controls::link installs
    // (`new WinCombo(editable)`).
    assert!(d.add_combo(&r, false).is_some_and(|w| av_win::controls::combo::as_combo(&*w).is_some()));
}

/// A stand-in text edit: answers WinTextEditInterface and records `SetFont` /
/// `SetText`.
struct FakeEdit {
    win: Window,
    log: RefCell<Vec<String>>,
}

impl WinInterface for FakeEdit {
    fn set_font_face(&self) -> Option<&dyn ControlSetFont> {
        Some(self)
    }
    fn text_edit_set_text_bytes_face(&self) -> Option<&dyn TextEditSetTextBytes> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);
    // the WinTextEditInterface IID a text edit answers (the fake has no face for it)
    av_win::win_interface_ids! { FakeEdit { iid ids::IID_IGZWINTEXTEDIT } }
}

impl ControlSetFont for FakeEdit {
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        self.log.borrow_mut().push(format!("SetFont({})", font.is_some()));
    }
}

impl TextEditSetTextBytes for FakeEdit {
    fn set_text_bytes(&self, text: &[u8], notify: bool) {
        self.log.borrow_mut().push(format!("SetText({},{notify})", String::from_utf8_lossy(text)));
    }
}

// The constructor signature `set_ctor` expects returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn edit_ctor(ctor_flags: u32) -> Option<WinRef> {
    assert_eq!(ctor_flags, 4607, "new cGZWinTextEdit(0x11FF)");
    Some(finish_new(FakeEdit { win: Window::new(), log: RefCell::new(Vec::new()) }))
}

// The constructor signature `set_ctor` expects returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn graph_ctor(_arg: u32) -> Option<WinRef> {
    Some(av_win::win::new_gzwin())
}

#[test]
fn add_helpers_with_installed_constructions() {
    let (_wm, main, _f) = env();
    gen_dlg::set_ctor(Ctor::TextEdit, edit_ctor);
    gen_dlg::set_ctor(Ctor::LineGraph, graph_ctor);
    services::wcm().unwrap().set_default_color_rgb(gen_dlg::COLOR_CONTROL_FILL, 1, 1, 1);
    let d = dlg_at(&main, style::FILL);
    let r = Rect::new(1, 2, 3, 4);
    // AddTextEdit: sets the area, sets the caption, sets the font, the fill, sets the text
    // (false), adds it as a child.
    let w = d.add_text_edit(&r, "abc").unwrap();
    assert_eq!(w.get_area(), r);
    assert_eq!(w.get_caption(), "abc");
    assert_eq!(w.get_fill_color_rgb(), 0x010101);
    let fe = (&*w as &dyn std::any::Any).downcast_ref::<FakeEdit>().unwrap();
    assert_eq!(*fe.log.borrow(), ["SetFont(true)", "SetText(abc,false)"]);
    assert!(d.child_exists(&w));
    // AddLineGraph: the area and a child.
    let g = d.add_line_graph(&r).unwrap();
    assert_eq!(g.get_area(), r);
    assert!(d.child_exists(&g));
    // The bar graph's construction is installed by the controls module.
    assert!(gen_dlg::construct(Ctor::BarGraph, 0).is_some());
    assert!(gen_dlg::construct(Ctor::Combo, 0).is_some());
}
