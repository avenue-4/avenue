//! The platform swap point: the event queue the OS thread feeds, the three message targets
//! `dispatch` stands for, the private-event filter, gestures and the event pump.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::message::{Message, key_flags, msg, vk};
use av_win::mgr::{WIN32_END_MODAL, WindowManager};
use av_win::platform::{
    CanvasEvent, Gesture, GesturePhase, PRIVATE_EVENT_TYPE, StepAccumulator, TRACKPAD_POINTS_PER_NOTCH, WheelNotches,
    WinEventQueue, canvas_kind, dispatch, dispatch_gesture_fallback, set_gesture_handler, wheel_deltas_for_scroll,
};
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::math::Rect;

type Log = Rc<RefCell<Vec<String>>>;

/// A window that logs the messages these tests route to it.
struct Rec {
    win: Window,
    log: Log,
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        let line = match m.msg_type {
            msg::ACTIVATE_APP => Some(format!("activate({})", m.p1)),
            msg::MOUSE_WHEEL => {
                Some(format!("wheel({},{},{:#x},{})", m.mouse_x(), m.mouse_y(), m.mouse_flags(), m.wheel_delta()))
            }
            msg::MOUSE_DOWN_L => Some(format!("down({},{},{:#x})", m.mouse_x(), m.mouse_y(), m.mouse_flags())),
            msg::KEY_DOWN => Some(format!("key({},{:#x},{})", m.p1, m.p2, m.p3)),
            _ => None,
        };
        if let Some(line) = line {
            self.log.borrow_mut().push(line);
        }
        av_win::win::base::do_message(self, m)
    }
}

/// An 800 x 600 manager with a canvas and a recording window covering (0, 0) .. (200, 200).
fn env() -> (Rc<WindowManager>, Rc<WinEventQueue>, WinRef, Log) {
    let (wm, _gs) = testing::setup(800, 600);
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let rec = finish_new(Rec { win: Window::new(), log: log.clone() });
    let w: WinRef = rec;
    w.set_area(0, 0, 200, 200);
    assert!(wm.get_main_window().unwrap().child_add(&w));
    (wm, canvas, w, log)
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

/// Removes the gesture handler when a test ends, also when it fails.
struct NoGestureHandler;
impl Drop for NoGestureHandler {
    fn drop(&mut self) {
        set_gesture_handler(None);
    }
}

fn scroll(dy: f64, phase: GesturePhase) -> CanvasEvent {
    CanvasEvent::Gesture(Gesture::Scroll { x: 20, y: 30, key_flags: key_flags::SHIFT, dx: 7.0, dy, phase })
}

// ---------------------------------------------------------------------------
// Step accumulation
// ---------------------------------------------------------------------------

/// Whole steps come out as soon as they are complete; the rest waits, keeps its sign and is
/// cut toward zero.
#[test]
fn steps_accumulate_and_keep_the_rest() {
    let mut a = StepAccumulator::new(10.0);
    assert_eq!(a.feed(25.0, GesturePhase::Moved), 2);
    assert_eq!(a.feed(4.0, GesturePhase::Moved), 0, "5 + 4 is still short of a step");
    assert_eq!(a.feed(1.0, GesturePhase::Moved), 1);
    assert_eq!(a.feed(-25.0, GesturePhase::Moved), -2);
    assert_eq!(a.feed(-5.0, GesturePhase::Moved), -1, "-5 left over plus -5");
    assert_eq!(a.feed(5.0, GesturePhase::Moved), 0);
    assert_eq!(a.feed(-12.0, GesturePhase::Moved), 0, "5 - 12 = -7 is not a whole step");
    assert_eq!(a.feed(-3.0, GesturePhase::Moved), -1);
    assert_eq!(a.feed(0.0, GesturePhase::Moved), 0);
}

/// A gesture's start and end drop the partial step, so the next gesture starts from zero.
#[test]
fn gesture_phases_drop_the_partial_step() {
    let mut a = StepAccumulator::new(10.0);
    assert_eq!(a.feed(9.0, GesturePhase::Moved), 0);
    assert_eq!(a.feed(9.0, GesturePhase::Started), 0, "the 9 before the start is gone");
    assert_eq!(a.feed(1.0, GesturePhase::Moved), 1);
    assert_eq!(a.feed(9.0, GesturePhase::Moved), 0);
    assert_eq!(a.feed(12.0, GesturePhase::Ended), 2, "the end still counts its own steps");
    assert_eq!(a.feed(9.0, GesturePhase::Moved), 0, "and then drops the rest");
    let mut fresh = StepAccumulator::new(10.0);
    fresh.feed(9.0, GesturePhase::Moved);
    assert_eq!(a, fresh);
}

/// NaN and infinite amounts, and a step size that is not positive and finite, give no steps and
/// never poison what was accumulated.
#[test]
fn bad_amounts_and_step_sizes_are_ignored() {
    let mut a = StepAccumulator::new(10.0);
    assert_eq!(a.feed(5.0, GesturePhase::Moved), 0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(a.feed(bad, GesturePhase::Moved), 0);
    }
    assert_eq!(a.feed(5.0, GesturePhase::Moved), 1, "the 5 before the bad input is still there");
    assert_eq!(a.feed(5.0, GesturePhase::Moved), 0);
    assert_eq!(a.feed(f64::NAN, GesturePhase::Ended), 0);
    assert_eq!(a.feed(5.0, GesturePhase::Moved), 0, "an ignored end still drops the rest");
    for per_step in [0.0, -10.0, f64::NAN, f64::INFINITY] {
        let mut b = StepAccumulator::new(per_step);
        assert_eq!(b.feed(1e9, GesturePhase::Moved), 0, "{per_step}");
        assert_eq!(b.feed(-1e9, GesturePhase::Ended), 0, "{per_step}");
    }
}

/// A count past `i32` saturates; the accumulator recovers on the next event.
#[test]
fn huge_amounts_saturate_and_recover() {
    let mut a = StepAccumulator::new(1.0);
    assert_eq!(a.feed(1e12, GesturePhase::Moved), i32::MAX);
    assert_eq!(a.feed(-1e12, GesturePhase::Moved), i32::MIN);
    let step = 2f64.powi(-1000);
    let mut tiny = StepAccumulator::new(step);
    assert_eq!(tiny.feed(2f64.powi(1000), GesturePhase::Moved), i32::MAX, "an infinite step count");
    assert_eq!(tiny.feed(2.0 * step, GesturePhase::Moved), 2, "the infinite rest was dropped");
}

/// Trackpad scrolling gives one wheel message of +-100 per 50 points; horizontal motion and
/// partial notches give none.
#[test]
fn scrolling_becomes_whole_wheel_notches() {
    let mut n: WheelNotches = StepAccumulator::new(TRACKPAD_POINTS_PER_NOTCH);
    assert_eq!(wheel_deltas_for_scroll(&mut n, 120.0, GesturePhase::Started), [100, 100]);
    assert_eq!(wheel_deltas_for_scroll(&mut n, 30.0, GesturePhase::Moved), [100], "20 left over plus 30");
    assert!(wheel_deltas_for_scroll(&mut n, 0.0, GesturePhase::Moved).is_empty());
    assert_eq!(wheel_deltas_for_scroll(&mut n, -100.0, GesturePhase::Moved), [-100, -100]);
    assert!(wheel_deltas_for_scroll(&mut n, 49.0, GesturePhase::Moved).is_empty());
    assert!(wheel_deltas_for_scroll(&mut n, f64::NAN, GesturePhase::Moved).is_empty());
    assert_eq!(wheel_deltas_for_scroll(&mut n, 1.0, GesturePhase::Ended), [100]);
}

// ---------------------------------------------------------------------------
// The queue
// ---------------------------------------------------------------------------

/// Mouse (512, 513, 514, 516, 517, 522), key (256, 257) and activate (28) messages are dropped;
/// every other Win32 code, other mouse codes included, becomes a private event in post order.
#[test]
fn system_messages_post_private_events_except_input() {
    let (q, _sender) = WinEventQueue::new();
    for dropped in [512, 513, 514, 516, 517, 522, 256, 257, 28] {
        assert!(!q.post_system_message(dropped, 1, 2), "{dropped}");
    }
    assert_eq!(q.pop(), None);
    let kept = [0, 27, 29, 255, 258, 511, 515, 518, 519, 520, 521, 523, WIN32_END_MODAL, u32::MAX];
    for (i, code) in kept.into_iter().enumerate() {
        assert!(q.post_system_message(code, i as u64, u64::MAX - i as u64), "{code}");
    }
    for (i, code) in kept.into_iter().enumerate() {
        assert_eq!(q.pop(), Some(CanvasEvent::Private { code, data1: i as u64, data2: u64::MAX - i as u64 }));
    }
    assert_eq!(q.pop(), None);
    assert_eq!(PRIVATE_EVENT_TYPE, 0x8000);
}

/// The manager's post maps message types to Win32 codes and the mouse key flags to the Win32
/// button bits (shift 4, control 8, left 1, right 2, middle 0x10); the canvas then drops the input
/// codes, so only `EndModal` and the unmapped types (code 0) arrive. Without a canvas nothing is
/// posted.
#[test]
fn posted_window_messages_reach_the_queue_as_win32_codes() {
    let (wm, q, _w, _log) = env();
    assert!(wm.win_msg_post(msg::END_MODAL, 7, 9));
    for input in [msg::MOUSE_MOVE, msg::MOUSE_DOWN_L, msg::MOUSE_WHEEL, msg::KEY_DOWN, msg::KEY_UP, msg::ACTIVATE_APP] {
        assert!(!wm.win_msg_post(input, 1, 1), "{input}");
    }
    assert!(wm.win_msg_post(msg::COMMAND, 0x77, 5), "an unmapped type is posted with code 0");
    let all = key_flags::SHIFT | key_flags::CONTROL | key_flags::LBUTTON | key_flags::RBUTTON | key_flags::MBUTTON;
    assert!(wm.win_msg_post(msg::MOUSE_DOWN_M, u64::from(all), 1));
    assert!(wm.win_msg_post(msg::MOUSE_UP_M, u64::from(key_flags::SHIFT), 2));
    assert!(wm.win_msg_post(msg::MOUSE_DOWN_M, u64::from(key_flags::MBUTTON | key_flags::ALT), 3));
    assert!(wm.win_msg_post_mouse(msg::MOUSE_UP_M, -1, 2, key_flags::RBUTTON));
    let got: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
    let private = |code, data1, data2| CanvasEvent::Private { code, data1, data2 };
    assert_eq!(
        got,
        [
            private(WIN32_END_MODAL, 7, 9),
            private(0, 0x77, 5),
            private(0, 0x1F, 1),
            private(0, 0x04, 2),
            private(0, 0x10, 3),
            private(0, 0x02, 0x2_FFFF),
        ]
    );
    wm.set_canvas(None);
    assert!(!wm.win_msg_post(msg::END_MODAL, 7, 9));
    assert_eq!(q.pop(), None);
}

/// The OS thread's sender feeds the queue in order; a Quit closes it (and is queued too), and the
/// canvas rectangle set from either side is shared. The rectangle is empty until it is set.
#[test]
fn the_sender_feeds_the_queue_from_another_thread() {
    let (q, sender) = WinEventQueue::new();
    assert_eq!(q.canvas_rect(), Rect::new(0, 0, 0, 0));
    assert!(!q.is_closed());
    let s = sender.clone();
    std::thread::spawn(move || {
        s.set_canvas_rect(Rect::new(0, 0, 1024, 768));
        s.send(CanvasEvent::Mouse { kind: msg::MOUSE_MOVE, x: -3, y: 4, key_flags: 0, wheel: 0 });
        s.send(CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 });
        s.send(CanvasEvent::Quit);
    })
    .join()
    .unwrap();
    assert_eq!(q.pop(), None, "nothing is read before the pump");
    q.pump_os();
    assert_eq!(q.canvas_rect(), Rect::new(0, 0, 1024, 768));
    assert!(q.is_closed());
    q.push(CanvasEvent::Canvas { kind: canvas_kind::PAINT });
    let got: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
    assert_eq!(
        got,
        [
            CanvasEvent::Mouse { kind: msg::MOUSE_MOVE, x: -3, y: 4, key_flags: 0, wheel: 0 },
            CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 },
            CanvasEvent::Quit,
            CanvasEvent::Canvas { kind: canvas_kind::PAINT },
        ]
    );
    q.set_canvas_rect(Rect::new(5, 5, 6, 6));
    assert_eq!(q.canvas_rect(), Rect::new(5, 5, 6, 6));
    sender.send(CanvasEvent::Quit);
    assert!(q.is_closed(), "a second Quit keeps it closed");
}

/// The cursor warp is optional; the manager stores the position and warps through the canvas.
/// Flushing the input queue does nothing.
#[test]
fn cursor_warp_and_input_flush() {
    let (wm, q, _w, _log) = env();
    q.set_cursor_position(1, 2);
    let warps = Rc::new(RefCell::new(Vec::new()));
    let w2 = warps.clone();
    q.set_cursor_warp(Some(Box::new(move |x, y| w2.borrow_mut().push((x, y)))));
    q.set_cursor_position(3, 4);
    wm.set_cursor_position(-5, 600);
    assert_eq!(*warps.borrow(), [(3, 4), (-5, 600)]);
    assert_eq!(wm.get_cursor_screen_position(), (-5, 600));
    q.set_cursor_warp(None);
    wm.set_cursor_position(7, 8);
    assert_eq!(warps.borrow().len(), 2);
    assert!(!q.flush_input_message_queue());
    assert!(!wm.flush_input_message_queue());
}

/// Quit runs the installed handler every time; without one it does nothing. A handler that
/// installs another one during its call is replaced by it.
#[test]
fn quit_requests_run_the_installed_handler() {
    let (q, _sender) = WinEventQueue::new();
    q.request_quit();
    assert!(!q.is_closed(), "the request itself does not close the queue");
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (c1, weak) = (calls.clone(), Rc::downgrade(&q));
    q.set_quit_handler(Some(Box::new(move || {
        c1.borrow_mut().push("first");
        if c1.borrow().len() == 2 {
            let c2 = c1.clone();
            weak.upgrade().unwrap().set_quit_handler(Some(Box::new(move || c2.borrow_mut().push("second"))));
        }
    })));
    q.request_quit();
    q.request_quit();
    q.request_quit();
    assert_eq!(*calls.borrow(), ["first", "first", "second"]);
    q.set_quit_handler(None);
    q.request_quit();
    assert_eq!(calls.borrow().len(), 3);
}

// ---------------------------------------------------------------------------
// The message targets
// ---------------------------------------------------------------------------

/// Mouse and key events become `Message`s with the packed coordinates, flags, wheel delta,
/// key and repeat count.
#[test]
fn mouse_and_key_events_reach_the_windows() {
    let (wm, _q, w, log) = env();
    let flags = key_flags::SHIFT | key_flags::LBUTTON;
    dispatch(&wm, CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 10, y: 20, key_flags: flags, wheel: 0 });
    dispatch(&wm, CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x: 10, y: 20, key_flags: 0, wheel: 0 });
    dispatch(
        &wm,
        CanvasEvent::Mouse {
            kind: msg::MOUSE_WHEEL,
            x: 30,
            y: 40,
            key_flags: key_flags::SHIFT | key_flags::CONTROL,
            wheel: -240,
        },
    );
    dispatch(&wm, CanvasEvent::Mouse { kind: msg::MOUSE_WHEEL, x: 300, y: 300, key_flags: 0, wheel: 120 });
    wm.set_focus(Some(&w));
    dispatch(&wm, CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::F4, key_flags: key_flags::ALT, repeat: 3 });
    assert_eq!(take(&log), ["down(10,20,0x11)", "wheel(30,40,0x3,-240)", "key(115,0x4,3)"]);
    assert_eq!(wm.get_cursor_screen_position(), (300, 300), "the last mouse position is kept");
}

/// INIT, RESIZED and RESTORED size the main window to the canvas rectangle, moved to (0, 0);
/// other kinds leave it, and so does a manager without a canvas.
#[test]
fn canvas_events_resize_the_main_window() {
    let (wm, q, _w, _log) = env();
    let main = wm.get_main_window().unwrap();
    q.set_canvas_rect(Rect::new(10, 20, 650, 500));
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::INIT });
    assert_eq!(main.get_area(), Rect::new(0, 0, 640, 480));
    q.set_canvas_rect(Rect::new(0, 0, 1280, 720));
    for kind in [1, 6, 8, 99, u32::MAX] {
        dispatch(&wm, CanvasEvent::Canvas { kind });
        assert_eq!(main.get_area(), Rect::new(0, 0, 640, 480), "{kind}");
    }
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::RESIZED });
    assert_eq!(main.get_area(), Rect::new(0, 0, 1280, 720));
    q.set_canvas_rect(Rect::new(0, 0, 800, 600));
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::RESTORED });
    assert_eq!(main.get_area(), Rect::new(0, 0, 800, 600));
    wm.set_canvas(None);
    q.set_canvas_rect(Rect::new(0, 0, 10, 10));
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::RESIZED });
    assert_eq!(main.get_area(), Rect::new(0, 0, 800, 600));
}

/// Activation posts ACTIVATE_APP to every window (p1 = 1 active, 0 inactive); deactivation also
/// releases the mouse capture.
#[test]
fn activation_is_broadcast_and_deactivation_releases_capture() {
    let (wm, _q, w, log) = env();
    wm.set_capture(Some(&w));
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::ACTIVATE });
    assert!(wm.get_capture().is_some(), "activation keeps the capture");
    assert!(take(&log).is_empty(), "the message is posted, not sent");
    wm.process_posted_messages();
    assert_eq!(take(&log), ["activate(1)"]);
    dispatch(&wm, CanvasEvent::Canvas { kind: canvas_kind::DEACTIVATE });
    assert!(wm.get_capture().is_none());
    wm.process_posted_messages();
    assert_eq!(take(&log), ["activate(0)"]);
}

/// A Quit event asks the manager's canvas to quit; private events dispatched directly do nothing.
#[test]
fn quit_and_private_events_at_the_targets() {
    let (wm, q, _w, log) = env();
    let quits = Rc::new(Cell::new(0));
    let n = quits.clone();
    q.set_quit_handler(Some(Box::new(move || n.set(n.get() + 1))));
    dispatch(&wm, CanvasEvent::Quit);
    assert_eq!(quits.get(), 1);
    dispatch(&wm, CanvasEvent::Private { code: WIN32_END_MODAL, data1: 1, data2: 2 });
    assert!(!wm.on_private_event(WIN32_END_MODAL, 1, 2, 1), "no modal loop is running");
    wm.process_posted_messages();
    assert!(take(&log).is_empty());
    wm.set_canvas(None);
    dispatch(&wm, CanvasEvent::Quit);
    assert_eq!(quits.get(), 1, "without a canvas nobody quits");
}

/// A gesture goes to the installed handler first; what it does not take falls back. Scrolling
/// falls back to wheel notches at the gesture's point with its key flags; zoom and rotate fall
/// back to nothing.
#[test]
fn gestures_go_to_the_handler_before_the_fallback() {
    let _g = NoGestureHandler;
    let (wm, _q, _w, log) = env();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    set_gesture_handler(Some(Rc::new(move |g: &Gesture| {
        s.borrow_mut().push(format!("{g:?}").split(' ').next().unwrap().to_string());
        matches!(g, Gesture::Zoom { .. })
    })));
    dispatch(&wm, CanvasEvent::Gesture(Gesture::Zoom { x: 1, y: 1, steps: 2 }));
    dispatch(&wm, CanvasEvent::Gesture(Gesture::Rotate { x: 1, y: 1, steps: -1 }));
    dispatch(&wm, scroll(120.0, GesturePhase::Started));
    assert_eq!(*seen.borrow(), ["Zoom", "Rotate", "Scroll"]);
    assert_eq!(take(&log), ["wheel(20,30,0x1,100)", "wheel(20,30,0x1,100)"]);
    set_gesture_handler(Some(Rc::new(|_: &Gesture| true)));
    dispatch(&wm, scroll(500.0, GesturePhase::Moved));
    assert!(take(&log).is_empty(), "a taken scroll sends no wheel messages");
}

/// The fallback keeps the partial notch between events of one gesture and drops it at the end.
#[test]
fn fallback_scrolling_carries_partial_notches() {
    let _g = NoGestureHandler;
    set_gesture_handler(None);
    let (wm, _q, _w, log) = env();
    dispatch_gesture_fallback(
        &wm,
        &Gesture::Scroll { x: 5, y: 6, key_flags: 0, dx: 0.0, dy: 30.0, phase: GesturePhase::Started },
    );
    assert!(take(&log).is_empty());
    dispatch(&wm, scroll(30.0, GesturePhase::Moved));
    assert_eq!(take(&log), ["wheel(20,30,0x1,100)"]);
    dispatch(&wm, scroll(-120.0, GesturePhase::Moved));
    assert_eq!(take(&log), ["wheel(20,30,0x1,-100)", "wheel(20,30,0x1,-100)"], "10 - 120 = -110");
    dispatch(&wm, scroll(-45.0, GesturePhase::Ended));
    assert_eq!(take(&log), ["wheel(20,30,0x1,-100)"], "-10 - 45");
    dispatch(&wm, scroll(45.0, GesturePhase::Moved));
    assert!(take(&log).is_empty(), "the end dropped the rest");
    dispatch_gesture_fallback(&wm, &Gesture::Zoom { x: 5, y: 6, steps: 9 });
    dispatch_gesture_fallback(&wm, &Gesture::Rotate { x: 5, y: 6, steps: 9 });
    assert!(take(&log).is_empty());
}

// ---------------------------------------------------------------------------
// The pump
// ---------------------------------------------------------------------------

/// One turn dispatches everything queued, in order. Private events are handed to the manager and,
/// outside a modal loop, dropped without ending the turn. Handlers can pump again: the nested turn
/// runs one level deeper on the same queue.
#[test]
fn a_pump_turn_dispatches_everything_queued() {
    let _g = NoGestureHandler;
    let (_wm, q, _w, log) = env();
    let depths = Rc::new(RefCell::new(Vec::new()));
    let (d, weak) = (depths.clone(), Rc::downgrade(&q));
    set_gesture_handler(Some(Rc::new(move |g: &Gesture| {
        let q = weak.upgrade().unwrap();
        d.borrow_mut().push(q.pump_depth());
        if let Gesture::Zoom { steps: 1, .. } = g {
            q.push(CanvasEvent::Gesture(Gesture::Zoom { x: 0, y: 0, steps: 2 }));
            q.pump_turn();
        }
        true
    })));
    q.push(CanvasEvent::Private { code: WIN32_END_MODAL, data1: 99, data2: 1 });
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 1, y: 2, key_flags: 0, wheel: 0 });
    q.push(CanvasEvent::Gesture(Gesture::Zoom { x: 0, y: 0, steps: 1 }));
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 3, y: 4, key_flags: 0, wheel: 0 });
    assert_eq!(q.pump_depth(), 0);
    q.pump_turn();
    assert_eq!(q.pump_depth(), 0);
    assert_eq!(*depths.borrow(), [1, 2]);
    assert_eq!(take(&log), ["down(1,2,0x0)", "down(3,4,0x0)"]);
    assert_eq!(q.pop(), None);
}

/// A queue without live message targets drops what it reads; a manager that moves to another
/// canvas stops being the old one's target.
#[test]
fn events_without_targets_are_dropped() {
    let (wm, q, _w, log) = env();
    let (other, _sender) = WinEventQueue::new();
    other.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 1, y: 1, key_flags: 0, wheel: 0 });
    other.pump_turn();
    assert_eq!(other.pop(), None);
    wm.set_canvas(Some(other.clone()));
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 2, y: 2, key_flags: 0, wheel: 0 });
    q.pump_turn();
    other.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 3, y: 3, key_flags: 0, wheel: 0 });
    other.pump_turn();
    assert_eq!(take(&log), ["down(3,3,0x0)"]);
    wm.set_canvas(Some(other.clone()));
    other.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 4, y: 4, key_flags: 0, wheel: 0 });
    other.pump_turn();
    assert_eq!(take(&log), ["down(4,4,0x0)"], "setting the same canvas again keeps it registered");
    wm.set_canvas(None);
    other.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 5, y: 5, key_flags: 0, wheel: 0 });
    other.pump_turn();
    assert!(take(&log).is_empty());
}

/// The framework's pump runs one turn of the canvas and lets the loop idle; once the canvas is
/// gone the pump only idles.
#[test]
fn the_framework_pumps_the_canvas() {
    let (wm, q, _w, log) = env();
    let fw = testing::framework_with_idle(&wm, &q, || {});
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 7, y: 8, key_flags: key_flags::CONTROL, wheel: 0 });
    assert!(fw.pump_events());
    assert_eq!(take(&log), ["down(7,8,0x2)"]);
    wm.set_canvas(None);
    drop(q);
    assert!(fw.pump_events());
    assert!(take(&log).is_empty());
}
