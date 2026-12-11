//! Tests for the drag-and-drop manager: drags driven by mouse and key messages through the window manager, and the messages the source and target windows receive.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use av_win::Message;
use av_win::com;
use av_win::controls::dnd::{self, *};
use av_win::draw::BufferInterface;
use av_win::flags::*;
use av_win::message::{key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::services;
use av_win::testing;
use av_win::win::{self, WinInterface, WinRef, Window, base};

/// Clears the thread-local services before the thread exits (see the note
/// in tests/tooltip.rs).
struct Teardown;

impl Drop for Teardown {
    fn drop(&mut self) {
        services::clear_all();
    }
}

/// A window that records (type, p2, p3, drag type at receive time) of every message, then runs the standard window message handler.
struct RecWin {
    win: Window,
    log: RefCell<Vec<(u32, u64, u64, u32)>>,
}

impl WinInterface for RecWin {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        let dt = dnd::drag_data_of(m).map_or(0, |d| d.borrow().drag_type);
        self.log.borrow_mut().push((m.msg_type, m.p2, m.p3, dt));
        base::do_message(self, m)
    }
}

fn rec_win(parent: &WinRef, r: Rect) -> Rc<RecWin> {
    let w = win::finish_new(RecWin { win: Window::new(), log: RefCell::new(Vec::new()) });
    w.set_area_rect(&r);
    let wr: WinRef = w.clone();
    assert!(parent.child_add(&wr));
    w
}

const DND_CODES: [u32; 6] = [MSG_DRAG_BEGIN, MSG_DRAG_LEAVE, MSG_DRAG_ENTER, MSG_DRAG_OVER, MSG_DROP, MSG_DRAG_CANCEL];

/// The drag-and-drop messages a window received: (code, x, y, drag type).
fn dnd_log(w: &RecWin) -> Vec<(u32, u64, u64, u32)> {
    w.log.borrow().iter().copied().filter(|e| DND_CODES.contains(&e.0)).collect()
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<testing::TestGraphicSystem>,
    main: WinRef,
    src: Rc<RecWin>,
    target: Rc<RecWin>,
    dnd: Rc<WinDragAndDropManager>,
    dnd_win: WinRef,
    _teardown: Teardown,
}

/// Source at (10, 10)-(60, 40), target at (200, 200)-(300, 300), the manager
/// from its class factory, Init'ed as the framework does for services.
fn setup() -> Env {
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let src = rec_win(&main, Rect::new(10, 10, 60, 40));
    let target = rec_win(&main, Rect::new(200, 200, 300, 300));
    let obj =
        com::get_class_object(CLSID_GZWIN_DRAG_AND_DROP_MANAGER, av_win::ids::IID_IGZSYSTEMSERVICE).expect("factory");
    let dnd_win = obj.as_win().unwrap();
    let dnd = dnd::dnd_manager_rc(&dnd_win).unwrap();
    assert!(WinDragAndDropManagerInterface::init(&*dnd));
    Env { wm, gs, main, src, target, dnd, dnd_win, _teardown: Teardown }
}

fn mouse(env: &Env, kind: u32, x: i32, y: i32, flags: u32) {
    let mut m = Message::mouse(kind, x, y, flags, 0);
    env.wm.process_mouse_message(&mut m);
}

fn key(env: &Env, k: u32) {
    let mut m = Message::key(msg::KEY_DOWN, k, 0, 0);
    env.wm.process_keyboard_message(&mut m);
}

fn is_capture(env: &Env, w: &WinRef) -> bool {
    env.wm.get_capture().is_some_and(|c| c.win().handle() == w.win().handle())
}

/// Press on the source, a move over it (takes the capture), the first
/// captured move (begins), then a move over the target.
fn drag_to_target(env: &Env) {
    let src: WinRef = env.src.clone();
    assert!(!env.dnd.add_drop_source_proxy(Some(&src), true), "AddDropSourceProxy returns 0 on add");
    mouse(env, msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON);
    mouse(env, msg::MOUSE_MOVE, 21, 21, key_flags::LBUTTON);
    mouse(env, msg::MOUSE_MOVE, 40, 30, key_flags::LBUTTON);
    mouse(env, msg::MOUSE_MOVE, 210, 220, key_flags::LBUTTON);
}

#[test]
fn constants_and_query_interface() {
    let env = setup();
    // WinCOMDirector AddCls(-1408731944); QI cases 0x22BA0121,
    // 0x4C0874D7, 0xC6AE7085, 0x287FB697; ctor SystemService(0xC0874C6,
    // 0x1312CF, 0x1312CF).
    assert_eq!(CLSID_GZWIN_DRAG_AND_DROP_MANAGER.cast_signed(), -1408731944);
    assert_eq!(IID_IGZWINDRAGANDDROPMANAGER, 1275622615);
    assert_eq!(IID_IGZWINMESSAGEFILTER.cast_signed(), -961646459);
    assert_eq!((SERVICE_ID, SERVICE_PRIORITY, SERVICE_TICK_PRIORITY), (201880774, 1249999, 1249999));
    assert_eq!(env.dnd.service_id(), 201880774);
    for iid in [
        av_win::ids::IID_IGZWIN,
        IID_IGZWINDRAGANDDROPMANAGER,
        IID_IGZWINMESSAGEFILTER,
        av_win::ids::IID_IGZSYSTEMSERVICE,
    ] {
        assert!(env.dnd_win.query_interface(iid), "{iid}");
    }
    assert!(!env.dnd_win.query_interface(1));
    assert!(!env.dnd_win.query_interface(av_win::ids::IID_GZWIN_BASE));
    // Message codes (immediates in OnMouseMove, Drop, CancelDrag).
    assert_eq!(MSG_DRAG_BEGIN.cast_signed(), -1408243859);
    assert_eq!(MSG_DRAG_LEAVE, 1812488005);
    assert_eq!(MSG_DRAG_ENTER.cast_signed(), -1408737469);
    assert_eq!(MSG_DRAG_OVER.cast_signed(), -1408737465);
    assert_eq!(MSG_DROP.cast_signed(), -1945608376);
    assert_eq!(MSG_DRAG_CANCEL.cast_signed(), -1945493556);
    assert_eq!(DRAG_TYPE_WINDOW.cast_signed(), -871584205);
    assert_eq!(DRAG_BUTTON_LEFT.cast_signed(), -1408467126);
    assert_eq!(DRAG_BUTTON_RIGHT, 202145617);
    // Init: drag data created, window flags 0x40000 | 0x20000 | 4.
    let dd = env.dnd.get_drag_data().unwrap();
    assert_eq!(dd.borrow().drag_type, 0);
    assert_eq!(dd.borrow().button, DRAG_BUTTON_LEFT);
    assert!(!env.dnd.is_dragging());
    assert!(env.dnd_win.get_flag(PRIVATE_BUFFER_ERASE));
    assert!(env.dnd_win.get_flag(PRIVATE_BUFFER_TRANSPARENT));
    assert!(env.dnd_win.get_flag(ALPHA_BLEND));
    // Shutdown deletes the drag data; a second Shutdown returns false.
    assert!(WinDragAndDropManagerInterface::shutdown(&*env.dnd));
    assert!(env.dnd.get_drag_data().is_none());
    assert!(!WinDragAndDropManagerInterface::shutdown(&*env.dnd));
    assert!(!env.dnd.start_drag(None, false), "not inited");
}

#[test]
fn left_drag_and_drop_sequence() {
    let env = setup();
    let src: WinRef = env.src.clone();
    let dnd_win = env.dnd_win.clone();
    assert!(!env.dnd.add_drop_source_proxy(Some(&src), true));
    assert!(env.dnd.add_drop_source_proxy(Some(&src), true), "already a proxy");
    assert_eq!(env.dnd.proxies().len(), 1);

    // Press at (20, 20) = (10, 10) in the source: the filter creates a
    // pending drag of the source window.
    mouse(&env, msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON);
    assert!(env.dnd.is_dragging());
    {
        let dd = env.dnd.get_drag_data().unwrap();
        let d = dd.borrow();
        assert_eq!(d.drag_type, DRAG_TYPE_WINDOW);
        assert_eq!((d.grab_x, d.grab_y), (10, 10));
        assert!(d.pending);
        assert_eq!(d.button, DRAG_BUTTON_LEFT);
        assert_eq!(d.data.type_id(), 16);
        assert!(d.data.as_win().is_some_and(|w| w.win().handle() == src.win().handle()));
        assert!(d.source.as_ref().is_some_and(|w| w.win().handle() == src.win().handle()));
    }
    assert!(!is_capture(&env, &dnd_win));
    // A move over the source: the filter takes the capture.
    mouse(&env, msg::MOUSE_MOVE, 21, 21, key_flags::LBUTTON);
    assert!(is_capture(&env, &dnd_win));
    assert!(dnd_log(&env.src).is_empty());

    // First captured move: the drag begins (the drag window is not in the
    // tree yet, so its coordinates are the screen's).
    mouse(&env, msg::MOUSE_MOVE, 40, 30, key_flags::LBUTTON);
    assert_eq!(dnd_log(&env.src), vec![(MSG_DRAG_BEGIN, 0, 0, DRAG_TYPE_WINDOW)]);
    assert!(env.main.child_exists(&dnd_win), "AddWindow");
    // At the press point in main coordinates, 16x16 without an image.
    assert_eq!(dnd_win.get_area(), Rect::new(20, 20, 36, 36));
    assert!(env.src.get_flag(PRIVATE_BUFFER), "forced on for the snapshot");
    assert!(!env.dnd.source_private_buffer_flag());
    assert!(env.wm.get_focus().is_some_and(|f| f.win().handle() == dnd_win.win().handle()));

    // Over the target: snapshot of the source (50x30), the window follows
    // the mouse with the grab offset, the target is found under the cursor.
    mouse(&env, msg::MOUSE_MOVE, 210, 220, key_flags::LBUTTON);
    assert_eq!(dnd_win.get_area(), Rect::new(200, 210, 250, 240));
    assert!(!env.src.get_flag(PRIVATE_BUFFER), "flag put back");
    {
        let dd = env.dnd.get_drag_data().unwrap();
        let d = dd.borrow();
        let img = d.image.clone().unwrap();
        assert_eq!((img.width(), img.height()), (50, 30));
        assert!(Rc::ptr_eq(&img, d.image_alt.as_ref().unwrap()));
        assert!(d.target.as_ref().is_some_and(|t| t.win().handle() == env.target.win().handle()));
        assert_eq!((d.x, d.y), (190, 200));
    }
    let enter_over = vec![(MSG_DRAG_ENTER, 190, 200, DRAG_TYPE_WINDOW), (MSG_DRAG_OVER, 190, 200, DRAG_TYPE_WINDOW)];
    assert_eq!(dnd_log(&env.target), enter_over);

    // Release: Drop to (target, source), then the data is cleared.
    mouse(&env, msg::MOUSE_UP_L, 210, 220, 0);
    assert!(!env.dnd.is_dragging());
    let drop = (MSG_DROP, 190, 200, DRAG_TYPE_WINDOW);
    assert_eq!(dnd_log(&env.target), vec![enter_over[0], enter_over[1], drop]);
    assert_eq!(dnd_log(&env.src), vec![(MSG_DRAG_BEGIN, 0, 0, DRAG_TYPE_WINDOW), enter_over[0], enter_over[1], drop]);
    let dd = env.dnd.get_drag_data().unwrap();
    assert!(dd.borrow().source.is_none() && dd.borrow().target.is_none() && dd.borrow().image.is_none());
    // Drop keeps the capture; the next paint takes the window out of the
    // tree, which releases it.
    assert!(is_capture(&env, &dnd_win));
    env.wm.plot();
    assert!(!env.main.child_exists(&dnd_win));
    assert!(env.wm.get_capture().is_none());
    assert!(dnd_win.get_parent_win().is_none());
}

#[test]
fn escape_cancels_an_active_drag() {
    let env = setup();
    drag_to_target(&env);
    key(&env, vk::ESCAPE);
    assert!(!env.dnd.is_dragging());
    let cancel = (MSG_DRAG_CANCEL, 190, 200, DRAG_TYPE_WINDOW);
    assert_eq!(*dnd_log(&env.target).last().unwrap(), cancel);
    assert_eq!(*dnd_log(&env.src).last().unwrap(), cancel);
    assert!(env.wm.get_capture().is_none(), "CancelDrag releases the capture");
}

#[test]
fn presses_and_capture_loss_cancel() {
    // Right press while dragging.
    let env = setup();
    drag_to_target(&env);
    mouse(&env, msg::MOUSE_DOWN_R, 210, 220, key_flags::RBUTTON);
    assert!(!env.dnd.is_dragging());
    assert_eq!(dnd_log(&env.target).last().unwrap().0, MSG_DRAG_CANCEL);
    drop(env);

    // Left press while dragging.
    let env = setup();
    drag_to_target(&env);
    mouse(&env, msg::MOUSE_DOWN_L, 210, 220, key_flags::LBUTTON);
    assert!(!env.dnd.is_dragging());
    assert_eq!(dnd_log(&env.src).last().unwrap().0, MSG_DRAG_CANCEL);
    drop(env);

    // Another window takes the capture.
    let env = setup();
    drag_to_target(&env);
    let other: WinRef = env.target.clone();
    env.wm.set_capture(Some(&other));
    assert!(!env.dnd.is_dragging());
    assert_eq!(dnd_log(&env.target).last().unwrap().0, MSG_DRAG_CANCEL);
}

#[test]
fn release_while_pending_cancels_without_a_message() {
    let env = setup();
    let src: WinRef = env.src.clone();
    env.dnd.add_drop_source_proxy(Some(&src), true);
    mouse(&env, msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON);
    assert!(env.dnd.is_dragging());
    // The filter's left release: CancelDrag; pending, so no message.
    mouse(&env, msg::MOUSE_UP_L, 20, 20, 0);
    assert!(!env.dnd.is_dragging());
    assert!(dnd_log(&env.src).is_empty());
    // A key down on the source while dragging cancels too.
    mouse(&env, msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON);
    env.wm.set_focus(Some(&src));
    key(&env, 65);
    assert!(!env.dnd.is_dragging());
}

#[test]
fn threshold_compares_window_origins() {
    // OnMouseMove compares the drag-window point with the same point in
    // source coordinates: with the source origin within (3, 3) of the drag
    // window's (0, 0) the drag never begins, however far the mouse goes.
    let (wm, _gs) = testing::setup(800, 600);
    let _t = Teardown;
    let main = wm.get_main_window().unwrap();
    let src = rec_win(&main, Rect::new(2, 1, 60, 40));
    let w = com::create_window(CLSID_GZWIN_DRAG_AND_DROP_MANAGER).unwrap();
    let m = dnd::dnd_manager_rc(&w).unwrap();
    WinInterface::init(&*m);
    let s: WinRef = src.clone();
    m.add_drop_source_proxy(Some(&s), true);
    let mut e = Message::mouse(msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON, 0);
    wm.process_mouse_message(&mut e);
    let mut e = Message::mouse(msg::MOUSE_MOVE, 21, 21, key_flags::LBUTTON, 0);
    wm.process_mouse_message(&mut e);
    for (x, y) in [(100, 100), (500, 400), (21, 21)] {
        let mut e = Message::mouse(msg::MOUSE_MOVE, x, y, key_flags::LBUTTON, 0);
        wm.process_mouse_message(&mut e);
    }
    assert!(m.get_drag_data().unwrap().borrow().pending);
    assert!(dnd_log(&src).is_empty());
    assert!(!main.child_exists(&w));
}

#[test]
fn right_button_drag_started_by_hand() {
    let env = setup();
    let src: WinRef = env.src.clone();
    let dnd_win = env.dnd_win.clone();
    env.dnd.add_drop_source_proxy(Some(&src), true);
    let dd = Rc::new(RefCell::new(DragData::default()));
    env.dnd.create_drag_data(
        &mut dd.borrow_mut(),
        77,
        &DragVariant::Value(VariantValue::Uint32(5)),
        Some(&src),
        DRAG_BUTTON_RIGHT,
        5,
        5,
        None,
        None,
    );
    {
        let d = dd.borrow();
        assert_eq!((d.drag_type, d.button, d.grab_x, d.grab_y, d.pending), (77, DRAG_BUTTON_RIGHT, 5, 5, false));
        assert_eq!((d.x, d.y, d.image_index), (0, 0, 0));
    }
    // Not pending: AddWindow at once, at (10 + 5, 10 + 5).
    assert!(env.dnd.start_drag(Some(&dd), false));
    assert!(env.main.child_exists(&dnd_win));
    assert_eq!(dnd_win.get_area(), Rect::new(15, 15, 31, 31));
    // A move over the uncovered part of the source takes the capture.
    mouse(&env, msg::MOUSE_MOVE, 50, 35, 0);
    assert!(is_capture(&env, &dnd_win));
    mouse(&env, msg::MOUSE_MOVE, 250, 250, key_flags::RBUTTON);
    // (250 - 15, 250 - 15) = (235, 235); offset by (235 - 5, 235 - 5).
    assert_eq!(dnd_win.get_area(), Rect::new(245, 245, 261, 261));
    assert_eq!(dnd_log(&env.target), vec![(MSG_DRAG_ENTER, 235, 235, 77), (MSG_DRAG_OVER, 235, 235, 77)]);
    // The left release does nothing for a right-button drag.
    mouse(&env, msg::MOUSE_UP_L, 250, 250, 0);
    assert!(env.dnd.is_dragging());
    mouse(&env, msg::MOUSE_UP_R, 250, 250, 0);
    assert!(!env.dnd.is_dragging());
    assert_eq!(*dnd_log(&env.target).last().unwrap(), (MSG_DROP, 235, 235, 77));
    assert_eq!(*dnd_log(&env.src).last().unwrap(), (MSG_DROP, 235, 235, 77));
}

#[test]
fn leaving_one_target_for_another() {
    let env = setup();
    let other = rec_win(&env.main, Rect::new(400, 200, 500, 300));
    drag_to_target(&env);
    mouse(&env, msg::MOUSE_MOVE, 410, 220, key_flags::LBUTTON);
    // (410 - 200, 220 - 210) = (210, 10) in the drag window.
    assert_eq!(*dnd_log(&env.target).last().unwrap(), (MSG_DRAG_LEAVE, 210, 10, DRAG_TYPE_WINDOW));
    assert_eq!(
        dnd_log(&other),
        vec![(MSG_DRAG_ENTER, 210, 10, DRAG_TYPE_WINDOW), (MSG_DRAG_OVER, 210, 10, DRAG_TYPE_WINDOW)]
    );
    // Off every target: LEAVE to the old one, OVER to the source only.
    mouse(&env, msg::MOUSE_MOVE, 700, 500, key_flags::LBUTTON);
    assert_eq!(dnd_log(&other).last().unwrap().0, MSG_DRAG_LEAVE);
    let last_src = *dnd_log(&env.src).last().unwrap();
    assert_eq!(last_src.0, MSG_DRAG_OVER);
    assert!(env.dnd.get_drag_data().unwrap().borrow().target.is_none());
}

#[test]
fn target_search_rules() {
    let env = setup();
    // A nested child of the target is searched after its parent and wins;
    // windows without ACCEPT_FOCUS or with IGNORE_MOUSE are skipped.
    let tw: WinRef = env.target.clone();
    let inner = rec_win(&tw, Rect::new(5, 5, 50, 50));
    let blocker = rec_win(&env.main, Rect::new(200, 200, 230, 230));
    blocker.set_flag(ACCEPT_FOCUS, false);
    drag_to_target(&env);
    let dd = env.dnd.get_drag_data().unwrap();
    assert!(dd.borrow().target.as_ref().is_some_and(|t| t.win().handle() == inner.win().handle()));
    assert!(dnd_log(&blocker).is_empty());
    assert!(dnd_log(&env.target).is_empty());
    inner.set_flag(IGNORE_MOUSE, true);
    mouse(&env, msg::MOUSE_MOVE, 211, 221, key_flags::LBUTTON);
    assert!(dd.borrow().target.as_ref().is_some_and(|t| t.win().handle() == env.target.win().handle()));
    assert_eq!(dnd_log(&inner).last().unwrap().0, MSG_DRAG_LEAVE);
}

#[test]
fn paint_blits_the_snapshot() {
    let env = setup();
    drag_to_target(&env);
    let soft = env.gs.screen.soft_context();
    soft.take_log();
    env.wm.plot();
    let log = soft.take_log();
    let i = log.iter().position(|s| s == "OffsetAbsolute(200,210)").expect("drag window plotted");
    assert!(log[i..].iter().take(14).any(|s| s == "Blt(0,0,50,30 -> 0,0,50,30)"), "{log:?}");
    // image_index 1 paints the second image.
    let dd = env.dnd.get_drag_data().unwrap();
    let alt: Rc<dyn BufferInterface> = testing::MemBuffer::new(8, 4);
    dd.borrow_mut().image_alt = Some(alt);
    dd.borrow_mut().image_index = 1;
    env.wm.plot();
    assert!(soft.take_log().iter().any(|s| s == "Blt(0,0,8,4 -> 0,0,8,4)"));
}

#[test]
fn proxies_by_id_and_removal() {
    let env = setup();
    env.src.set_id(4242);
    // Null parent: the main window, searched recursively.
    assert!(!env.dnd.add_drop_source_proxy_id(4242, None, true));
    assert_eq!(env.dnd.proxies().len(), 1);
    assert!(!env.dnd.add_drop_source_proxy_id(999, None, true), "unknown id");
    assert!(env.dnd.add_drop_source_proxy_id(4242, None, false));
    assert!(env.dnd.proxies().is_empty());
    assert!(env.dnd.add_drop_source_proxy(None, false));
    // The filter is gone: a press no longer starts a drag.
    mouse(&env, msg::MOUSE_DOWN_L, 20, 20, key_flags::LBUTTON);
    assert!(!env.dnd.is_dragging());
}

#[test]
fn set_drag_data_and_start_drag_copy_everything() {
    let env = setup();
    let src: WinRef = env.src.clone();
    let dd = Rc::new(RefCell::new(DragData::default()));
    {
        let mut d = dd.borrow_mut();
        d.drag_type = 9;
        d.source = Some(src.clone());
        d.grab_x = 1;
        d.grab_y = 2;
        d.x = 3;
        d.y = 4;
        d.image_index = 1;
        d.pending = true;
        d.button = DRAG_BUTTON_RIGHT;
    }
    env.dnd.set_drag_data(&dd);
    {
        let mine = env.dnd.get_drag_data().unwrap();
        let d = mine.borrow();
        assert_eq!(
            (d.drag_type, d.grab_x, d.grab_y, d.x, d.y, d.image_index, d.pending, d.button),
            (9, 1, 2, 3, 4, 1, true, DRAG_BUTTON_RIGHT)
        );
    }
    // StartDrag cancels the running drag (pending: no message), copies,
    // then sets `pending` from its argument.
    dd.borrow_mut().drag_type = 10;
    assert!(env.dnd.start_drag(Some(&dd), true));
    let mine = env.dnd.get_drag_data().unwrap();
    assert_eq!((mine.borrow().drag_type, mine.borrow().pending), (10, true));
    assert!(dnd_log(&env.src).is_empty());
    // Type 0: nothing to start (the running drag was cancelled first).
    dd.borrow_mut().drag_type = 0;
    assert!(env.dnd.start_drag(Some(&dd), false));
    assert!(!env.dnd.is_dragging());
}
