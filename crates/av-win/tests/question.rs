//! A question a front end hosts: the window manager asks it without a window, runs its modal loop until the front
//! end answers, and keeps the game's input away from the world meanwhile, as a modal dialog does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::msg_box::{button, style};
use av_win::message::{Message, msg};
use av_win::mgr::WindowGate;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::question::{self, Question};
use av_win::testing;
use av_win::win::{WinInterface, WinMessageFilter, WinRef, Window, finish_new};

type Log = Rc<RefCell<Vec<String>>>;

/// A window that logs its clicks and keys.
struct Pane {
    win: Window,
    name: &'static str,
    log: Log,
}

impl WinInterface for Pane {
    av_win::impl_win_plumbing!(win);

    fn on_mouse_down_l(&self, x: i32, y: i32, _f: u32) -> bool {
        self.log.borrow_mut().push(format!("{}:downL({x},{y})", self.name));
        true
    }
    fn on_key_down(&self, key: u32, _f: u32) -> bool {
        self.log.borrow_mut().push(format!("{}:keydown({key})", self.name));
        true
    }
}

/// A key filter that logs the keys it sees.
struct KeySpy(Log);

impl WinMessageFilter for KeySpy {
    fn do_message(&self, _w: Option<&WinRef>, m: &mut Message) -> bool {
        if m.msg_type == msg::KEY_FILTER_PRE && m.p2 == u64::from(msg::KEY_DOWN) {
            let key = m.envelope().map_or(0, |k| k.borrow().p1);
            self.0.borrow_mut().push(format!("filter:keydown({key})"));
        }
        false
    }
}

fn pane(parent: &WinRef, name: &'static str, log: &Log, area: (i32, i32, i32, i32)) -> WinRef {
    let w: WinRef = finish_new(Pane { win: Window::new(), name, log: log.clone() });
    w.set_area(area.0, area.1, area.2, area.3);
    assert!(parent.child_add(&w));
    w
}

/// While a hosted question is open, no window is created, the world gets neither clicks nor keys (the overlay keeps
/// its clicks and the key filters still see the keys), the game counts as modal, and the answer the front end gives
/// during a frame is what the asker gets back, with the check box's state.
#[test]
fn a_hosted_question_holds_the_input_until_it_is_answered() {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let world = pane(&main, "world", &log, (0, 0, 700, 600));
    let overlay = pane(&main, "overlay", &log, (700, 500, 800, 600));
    wm.set_overlay(Some(&overlay));
    let world_handle = world.win().handle();
    let gate: Rc<WindowGate> = Rc::new(move |w: &WinRef| w.win().handle() == world_handle);
    wm.set_window_gate(Some(gate));
    let spy: Rc<dyn WinMessageFilter> = Rc::new(KeySpy(log.clone()));
    wm.register_key_filter(spy);
    wm.set_focus(Some(&world));
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 100, y: 100, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 710, y: 510, key_flags: 0, wheel: 0 });
    canvas.push(CanvasEvent::Key { kind: msg::KEY_DOWN, key: 65, key_flags: 0, repeat: 0 });
    let children = main.win().children().len();
    let frames = Rc::new(Cell::new(0));
    let seen = Rc::new(RefCell::new(None));
    {
        let (frames, seen, wm2) = (frames.clone(), seen.clone(), wm.clone());
        testing::framework_with_idle(&wm, &canvas, move || {
            frames.set(frames.get() + 1);
            if frames.get() == 3 {
                let open = question::open().expect("the question is open");
                *seen.borrow_mut() = Some((open.question.text.clone(), wm2.is_modal()));
                assert!(question::set_checked(open.serial, true));
                assert!(question::answer(open.serial, button::NO));
            }
        });
    }
    question::set_hosted(true);
    let mut asked = Question::message_box("Save first?", "City", style::YES_NO).unwrap();
    asked.check = Some(question::Check { id: 9, label: "Always".into(), checked: false });
    let reply = wm.ask(asked);
    question::set_hosted(false);
    assert_eq!((reply.code, reply.checked), (button::NO, true));
    assert_eq!(frames.get(), 3, "the frames went on until the answer");
    assert_eq!(*seen.borrow(), Some(("Save first?".to_owned(), true)));
    assert_eq!(main.win().children().len(), children, "no window was made");
    assert_eq!(*log.borrow(), ["overlay:downL(10,10)", "filter:keydown(65)"]);
    assert!(!wm.is_modal() && !question::is_open());
}

/// A message box asked while the questions are hosted is the same question: its buttons answer with their ids.
#[test]
fn a_message_box_becomes_a_hosted_question() {
    let (wm, _gs) = testing::setup(800, 600);
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let asked = Rc::new(RefCell::new(Vec::new()));
    {
        let asked = asked.clone();
        testing::framework_with_idle(&wm, &canvas, move || {
            if let Some(open) = question::open() {
                let q = &open.question;
                asked.borrow_mut().push((q.title.clone(), q.text.clone(), q.answers.len()));
                assert!(question::escape(open.serial));
            }
        });
    }
    question::set_hosted(true);
    let code = wm.msg_box("Write out the frames?", "Recorder", style::YES_NO);
    let failed = wm.msg_box("", "", 9);
    question::set_hosted(false);
    assert_eq!(code, button::CANCEL.cast_signed(), "Escape answers Cancel");
    assert_eq!(failed, av_win::ids::MODAL_FAILED.cast_signed());
    assert_eq!(*asked.borrow(), [("Recorder".to_owned(), "Write out the frames?".to_owned(), 2)]);
}

/// A dialog that asks a question when a key reaches it, and logs the answer.
struct Asker {
    win: Window,
    wm: Rc<av_win::WindowManager>,
    order: Log,
}

impl WinInterface for Asker {
    av_win::impl_win_plumbing!(win);

    fn on_key_down(&self, _key: u32, _f: u32) -> bool {
        let reply = self.wm.ask(Question::message_box("Inner", "", style::OK).unwrap());
        self.order.borrow_mut().push(format!("question:{:x}", reply.code));
        true
    }
}

/// An end of modal posted for the modal dialog under an open question waits for the question, then ends the dialog.
#[test]
fn an_outer_end_of_modal_waits_for_the_question() {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let order: Log = Rc::new(RefCell::new(Vec::new()));
    let dlg: WinRef = finish_new(Asker { win: Window::new(), wm: wm.clone(), order: order.clone() });
    dlg.set_area(200, 200, 300, 300);
    assert!(main.child_add(&dlg));
    wm.set_focus(Some(&dlg));
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    canvas.push(CanvasEvent::Key { kind: msg::KEY_DOWN, key: 65, key_flags: 0, repeat: 0 });
    let step = Rc::new(Cell::new(0));
    {
        let (wm2, d, step) = (wm.clone(), dlg.clone(), step.clone());
        testing::framework_with_idle(&wm, &canvas, move || {
            let Some(open) = question::open() else { return };
            step.set(step.get() + 1);
            if step.get() == 1 {
                wm2.end_modal(&d, 7);
            } else {
                assert!(question::answer(open.serial, button::OK));
            }
        });
    }
    question::set_hosted(true);
    let code = wm.do_modal_win(&dlg);
    question::set_hosted(false);
    order.borrow_mut().push(format!("dialog:{code}"));
    assert_eq!(*order.borrow(), ["question:5301814a", "dialog:7"]);
}
