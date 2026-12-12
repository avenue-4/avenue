//! The swap point with the platform: the events the window manager receives from the platform layer, through the graphic module's canvas.
//! Events flow from SDL into the canvas as one of three kinds: a mouse, key or canvas message on the canvas's message server. The window manager's three message targets read them, then either build a message for mouse or keyboard processing or act on the canvas event directly. [`CanvasEvent`] is the message at the point where the targets read it, so everything below the swap point (the window manager) is unchanged. The winit adapter (`winit_input`, feature `winit`) produces these events from winit in the same role that SDL's handler and the canvas played.
//! The queue is shared with the OS thread through [`CanvasEventSender`]: winit must own the main thread, while the game (and its nested modal loops, which pump events from inside a handler) runs on another.
//! The queue is an SDL-style event queue, and the framework pumps it: [`install_event_pump`] makes it the event pump of the framework's run loop (pump OS events, then dispatch each pending event). The modal loop of the window manager calls the same pump. `EndModal` travels through the queue as a private event (SDL type 0x8000, code 0x700).

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use framework::math::Rect;

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use av_base::Framework;

use crate::message::Message;
use crate::mgr::WindowManager;
use framework::cast::*;

/// The SDL event type of the private events. It is registered once as the first user event type, so it is 0x8000.
/// Its code field holds the Win32 message: `EndModal` uses 0x700.
pub const PRIVATE_EVENT_TYPE: u32 = 0x8000;

/// Kinds of `CanvasEvent`, as the canvas message target reads them.
pub mod canvas_kind {
    /// 0: the canvas was created (resize the main window).
    pub const INIT: u32 = 0;
    /// 2: activated (OnActivate(active) posts `kind = !active | 2`).
    pub const ACTIVATE: u32 = 2;
    /// 3: deactivated.
    pub const DEACTIVATE: u32 = 3;
    /// 4: paint (`OnPaint`) → Plot.
    pub const PAINT: u32 = 4;
    /// 5: resized.
    pub const RESIZED: u32 = 5;
    /// 7: restored (Restore).
    pub const RESTORED: u32 = 7;
}

/// One event as the WinMgrW32 message targets receive it.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasEvent {
    /// cMouseMessageTarget: `{EventType, x, y, KeyFlags << 16 | (u16)WheelDelta}`.
    Mouse { kind: u32, x: i32, y: i32, key_flags: u32, wheel: i32 },
    /// cKeyMessageTarget: `{EventType, Key, KeyFlags, RepeatCount}`.
    Key { kind: u32, key: u32, key_flags: u32, repeat: u32 },
    /// cCanvasMessageTarget: the canvas event kind.
    Canvas { kind: u32 },
    /// An SDL user event (type [`PRIVATE_EVENT_TYPE`]) posted by the private event sender: `code`
    /// holds the event code, `data1` and `data2` hold its two data values (`EndModal` and the other
    /// Win32 codes the message posting path does not drop).
    Private { code: u32, data1: u64, data2: u64 },
    /// The window was closed (`SDL_QUIT)`: ends modal loops.
    Quit,
    /// A Mac trackpad gesture ([`Gesture`]). Not in the original (its SDL saw a trackpad only
    /// as wheel events); see [`Gesture`].
    Gesture(Gesture),
}

/// The phase of a trackpad gesture (winit's `TouchPhase`, without winit in this module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    Started,
    Moved,
    Ended,
}

/// Trackpad gestures are a deliberate departure in the platform input layer. Trackpad scrolling becomes wheel notches, there is no magnify or rotate handling, and panning requires holding the right mouse button, which a trackpad cannot do comfortably. Mouse wheels and buttons never produce these gestures; they keep their standard messages.
/// The game side is the handler [`set_gesture_handler`] installs (avenue's trackpad module: pan, zoom and rotate the city view through the camera's own calls). What it does not take falls back to [`dispatch_gesture_fallback`]: scrolling becomes wheel notches ([`WheelNotches`]), so lists and other windows still scroll; pinch and rotate do nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// Two-finger scroll of (dx, dy) logical points at canvas point (x, y): the content under
    /// the fingers moves by (dx, dy) (macOS scrollingDelta, natural direction applied).
    Scroll { x: i32, y: i32, key_flags: u32, dx: f64, dy: f64, phase: GesturePhase },
    /// Pinch: `steps` zoom levels, in (> 0) or out (< 0), already accumulated.
    Zoom { x: i32, y: i32, steps: i32 },
    /// Two-finger rotation: `steps` 90-degree turns, counter-clockwise (> 0) or clockwise (< 0).
    Rotate { x: i32, y: i32, steps: i32 },
}

/// Turns a continuous gesture amount into whole steps: the amount adds up and every whole
/// `per_step` is one step, the rest waits for the next event; a gesture's start and end drop the
/// rest so a new gesture does not inherit a partial step. Platform plumbing (not in the
/// original).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepAccumulator {
    pub per_step: f64,
    acc: f64,
}

impl StepAccumulator {
    pub const fn new(per_step: f64) -> Self {
        Self { per_step, acc: 0.0 }
    }

    /// Adds `amount` in phase `phase`; returns the whole steps it completed (signed).
    /// Non-finite inputs or non-positive `per_step` are ignored so the accumulator can never be poisoned.
    pub fn feed(&mut self, amount: f64, phase: GesturePhase) -> i32 {
        if phase == GesturePhase::Started {
            self.acc = 0.0;
        }
        if !self.per_step.is_finite() || self.per_step <= 0.0 {
            if phase == GesturePhase::Ended {
                self.acc = 0.0;
            }
            return 0;
        }
        if !amount.is_finite() {
            if phase == GesturePhase::Ended {
                self.acc = 0.0;
            }
            return 0;
        }
        if !self.acc.is_finite() {
            self.acc = 0.0;
        }
        self.acc += amount;
        let steps = (self.acc / self.per_step).trunc();
        self.acc -= steps * self.per_step;
        if phase == GesturePhase::Ended {
            self.acc = 0.0;
        }
        steps.trunc_sat::<i32>()
    }
}

/// Logical points of trackpad vertical scrolling per wheel notch, where scrolling is not a pan.
/// Rounding each trackpad delta away from zero turned every event into a whole notch, so the city view zoomed one level per message. macOS reports trackpad deltas at about a tenth of the scrolling delta (SDL 2.0.10+ scales precise deltas by 0.1 for that reason), so 10 points are one line and a notch is five lines.
pub const TRACKPAD_POINTS_PER_NOTCH: f64 = 50.0;

/// The wheel notches trackpad scrolling gives where nobody pans with it.
pub type WheelNotches = StepAccumulator;

/// A handler that takes trackpad gestures first and answers true when it used one.
type GestureHandler = Rc<dyn Fn(&Gesture) -> bool>;

thread_local! {
    static GESTURE_HANDLER: RefCell<Option<GestureHandler>> = const { RefCell::new(None) };
    static SCROLL_NOTCHES: Cell<WheelNotches> = const { Cell::new(StepAccumulator::new(TRACKPAD_POINTS_PER_NOTCH)) };
}

/// Installs (on the game thread) what takes trackpad gestures first; it answers true when it
/// used the gesture. Not part of the original (see [`Gesture`]).
pub fn set_gesture_handler(h: Option<GestureHandler>) {
    GESTURE_HANDLER.with(|g| *g.borrow_mut() = h);
}

/// The wheel messages that a trackpad scroll nobody panned with becomes: one message of one line (delta 100, i.e. lines × 100) per whole notch.
/// Horizontal motion sends nothing. The earlier path posted a delta of 0, which the zoom handler took as a zoom out, since it zooms in only for positive deltas.
pub fn wheel_deltas_for_scroll(notches: &mut WheelNotches, dy: f64, phase: GesturePhase) -> Vec<i32> {
    let n = notches.feed(dy, phase);
    vec![if n > 0 { 100 } else { -100 }; n.unsigned_abs() as usize]
}

/// What a gesture the handler did not take does (see [`Gesture`]).
pub fn dispatch_gesture_fallback(mgr: &Rc<WindowManager>, g: &Gesture) {
    if let Gesture::Scroll { x, y, key_flags, dy, phase, .. } = *g {
        let mut n = SCROLL_NOTCHES.with(std::cell::Cell::get);
        let deltas = wheel_deltas_for_scroll(&mut n, dy, phase);
        SCROLL_NOTCHES.with(|c| c.set(n));
        for d in deltas {
            let mut m = Message::mouse(crate::message::msg::MOUSE_WHEEL, x, y, key_flags, d);
            mgr.process_mouse_message(&mut m);
        }
    }
}

/// Thread-safe end of the queue for the OS thread.
#[derive(Clone)]
pub struct CanvasEventSender {
    shared: Arc<(Mutex<SharedQueue>, Condvar)>,
}

#[derive(Default)]
struct SharedQueue {
    events: VecDeque<CanvasEvent>,
    canvas_rect: Option<Rect>,
    closed: bool,
}

impl CanvasEventSender {
    pub fn send(&self, ev: CanvasEvent) {
        let (m, cv) = &*self.shared;
        let mut q = m.lock().unwrap();
        if ev == CanvasEvent::Quit {
            q.closed = true;
        }
        q.events.push_back(ev);
        cv.notify_all();
    }

    /// The canvas area (window client size, in UI pixels).
    pub fn set_canvas_rect(&self, r: Rect) {
        let (m, _) = &*self.shared;
        m.lock().unwrap().canvas_rect = Some(r);
    }
}

/// Moves the OS cursor to a canvas position.
type CursorWarp = Box<dyn FnMut(i32, i32)>;

/// The canvas as `Window` uses it: an input queue, the canvas rectangle, the
/// private-event poster, cursor warping and the framework idle hook.
pub struct WinEventQueue {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<QueueState>,
    shared: Arc<(Mutex<SharedQueue>, Condvar)>,
    /// Events already pulled from the shared queue (`SDL_PumpEvents` copies
    /// OS events into SDL's queue; `PeepEvents` reads that one).
    local: std::cell::RefCell<VecDeque<CanvasEvent>>,
    /// The canvas's message targets, set when the window manager registers with [`WindowManager::set_canvas`].
    targets: RefCell<Weak<WindowManager>>,
    cursor_warp: std::cell::RefCell<Option<CursorWarp>>,
    /// `SDL_QUIT` handling (`MacRequestQuit`: the game's quit command, else the
    /// framework's Quit(0)).
    quit: std::cell::RefCell<Option<Box<dyn FnMut()>>>,
    /// How long `pump_os` waits for an event when the queue is empty (the
    /// game loop paces itself; tests use 0).
    pub wait: std::cell::Cell<Duration>,
}

/// Plain-data state of [`WinEventQueue`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct QueueState {
    /// How many [`WinEventQueue::pump_turn`] calls are running (nested
    /// pumps from handlers and modal loops).
    pump_depth: u32,
    /// When the next `pump_os` stops waiting. It counts from the previous turn, so the frame's
    /// own work is part of the period.
    deadline: Option<Instant>,
}

impl QueueState {
    fn new() -> Self {
        Self { pump_depth: 0, deadline: None }
    }
}

impl WinEventQueue {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&QueueState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut QueueState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinEventQueue {
    pub fn new() -> (Rc<WinEventQueue>, CanvasEventSender) {
        let shared = Arc::new((Mutex::new(SharedQueue::default()), Condvar::new()));
        let q = Rc::new(WinEventQueue {
            shared: shared.clone(),
            local: std::cell::RefCell::new(VecDeque::new()),
            targets: RefCell::new(Weak::new()),
            st: RefCell::new(QueueState::new()),
            cursor_warp: std::cell::RefCell::new(None),
            quit: std::cell::RefCell::new(None),
            wait: std::cell::Cell::new(Duration::from_millis(0)),
        });
        (q, CanvasEventSender { shared })
    }

    /// Registers (or with an empty `Weak`, removes) the message targets.
    pub fn register_targets(&self, mgr: Weak<WindowManager>) {
        *self.targets.borrow_mut() = mgr;
    }

    /// The pump turns running now.
    pub fn pump_depth(&self) -> u32 {
        self.rd(|s| s.pump_depth)
    }

    pub fn set_cursor_warp(&self, f: Option<CursorWarp>) {
        *self.cursor_warp.borrow_mut() = f;
    }

    /// Installs what a Quit event does (`MacRequestQuit`). Without one, Quit
    /// only marks the queue closed (the framework's Quit(0)); a modal loop
    /// keeps running until its `EndModal`, as in the original.
    pub fn set_quit_handler(&self, f: Option<Box<dyn FnMut()>>) {
        *self.quit.borrow_mut() = f;
    }

    /// `SDLHandleEvent`'s `SDL_QUIT` case.
    pub fn request_quit(&self) {
        let f = self.quit.borrow_mut().take();
        if let Some(mut f) = f {
            f();
            let mut slot = self.quit.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
    }

    /// `SDL_PumpEvents`: moves what the OS thread queued into the local queue.
    /// When there is nothing, it first waits for the frame deadline (the port's pacing of the
    /// loop, not the original's); an event ends the wait at once. Live play keeps the deadlines on
    /// a fixed grid ([`next_frame_deadline`]), so a late wake-up does not push every later frame
    /// back. Deterministic runs count each period from the previous turn.
    pub fn pump_os(&self) {
        let period = self.wait.get();
        let live = !framework::clock::deterministic();
        let spin = if live { timer::prepare(period) } else { Duration::ZERO };
        let (m, cv) = &*self.shared;
        let mut q = m.lock().unwrap();
        let start = Instant::now();
        // The `min` covers a period that was just shortened.
        let due = self.rd(|s| s.deadline).map_or(start + period, |d| d.min(start + period));
        while q.events.is_empty() && !q.closed {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if left > spin {
                q = cv.wait_timeout(q, left.saturating_sub(spin)).unwrap().0;
            } else {
                // The last stretch is shorter than the OS timer can be trusted with.
                drop(q);
                std::thread::yield_now();
                q = m.lock().unwrap();
            }
        }
        self.local.borrow_mut().extend(q.events.drain(..));
        drop(q);
        let now = Instant::now();
        self.upd_with(Some(if live { next_frame_deadline(due, now, period) } else { now + period }), |s, v| {
            s.deadline = v
        });
    }

    /// `SDL_PeepEvents`(…, 1, `SDL_GETEVENT`, …): the next event, if any.
    pub fn pop(&self) -> Option<CanvasEvent> {
        self.local.borrow_mut().pop_front()
    }

    /// Queues an event from the game thread itself (tests, synthetic input).
    pub fn push(&self, ev: CanvasEvent) {
        self.local.borrow_mut().push_back(ev);
    }

    pub fn is_closed(&self) -> bool {
        self.shared.0.lock().unwrap().closed
    }

    /// Returns the canvas's area as a rectangle.
    pub fn canvas_rect(&self) -> Rect {
        self.shared.0.lock().unwrap().canvas_rect.unwrap_or(Rect::new(0, 0, 0, 0))
    }

    pub fn set_canvas_rect(&self, r: Rect) {
        self.shared.0.lock().unwrap().canvas_rect = Some(r);
    }

    /// Posts a Windows-style system message to the platform. Mouse (512, 513, 514, 516, 517, 522), key (256, 257) and activate (28) messages are dropped (return false); anything else becomes a private event.
    pub fn post_system_message(&self, win32: u32, wparam: u64, lparam: u64) -> bool {
        let v = win32.wrapping_sub(512);
        if v <= 10 && (1079u32 >> v) & 1 != 0 {
            return false;
        }
        if win32.wrapping_sub(256) < 2 || win32 == 28 {
            return false;
        }
        self.push(CanvasEvent::Private { code: win32, data1: wparam, data2: lparam });
        true
    }

    /// Flushes the input message queue. This is a no-op here: it returns 0.
    pub fn flush_input_message_queue(&self) -> bool {
        false
    }

    /// Moves the cursor to the given position in the window's client area: converts it to screen coordinates, then sets the cursor position.
    pub fn set_cursor_position(&self, x: i32, y: i32) {
        if let Some(f) = self.cursor_warp.borrow_mut().as_mut() {
            f(x, y);
        }
    }

    /// One turn of the event pump, shared by the framework's run loop and the modal loop: pump OS events, then take pending events one by one until the queue is empty. Every event other than the private ones is dispatched to the message targets.
    /// A private event is handed to the window manager ([`WindowManager::on_private_event`]). It belongs to the innermost modal loop when that loop is the one pumping, and it ends the peek loop when it is that loop's `EndModal` (anything left stays queued). Anywhere else it is dropped.
    /// Handlers can pump again (a modal window opened from a click); the nested turn reads the same queue.
    pub fn pump_turn(&self) {
        let depth = self.rd(|s| s.pump_depth) + 1;
        self.upd_with(depth, |s, v| s.pump_depth = v);
        self.pump_os();
        while let Some(ev) = self.pop() {
            // Without live message targets nobody reads the event, so it is skipped.
            let Some(mgr) = self.targets.borrow().upgrade() else { continue };
            if let CanvasEvent::Private { code, data1, data2 } = ev {
                if mgr.on_private_event(code, data1, data2, depth) {
                    break;
                }
                continue;
            }
            dispatch(&mgr, ev);
        }
        self.upd_with(depth - 1, |s, v| s.pump_depth = v);
    }
}

/// The deadline that follows `due` for a turn that ended its wait at `now`.
/// - Ended early (input arrived): the next period starts now.
/// - Ended on time or a little late: one period after `due`, so the lateness is not carried on.
/// - More than a period past that: starts over from now instead of running frames back to back.
fn next_frame_deadline(due: Instant, now: Instant, period: Duration) -> Instant {
    if now < due {
        return now + period;
    }
    let next = due + period;
    if now > next + period { now + period } else { next }
}

/// What the OS needs so that a timed wait ends close to its deadline.
mod timer {
    use std::time::Duration;

    /// Tunes the calling thread for waits of `period` and returns how long before the deadline
    /// to stop sleeping and poll instead.
    #[cfg(target_os = "macos")]
    pub fn prepare(period: Duration) -> Duration {
        thread_local! {
            /// The period the thread's real-time policy was last set for.
            static APPLIED: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
        }
        let wanted = wants_time_constraint(period).then_some(period);
        if APPLIED.get() != wanted {
            // A refusal (sandbox) leaves the normal scheduling in place and is not retried.
            let _ = match wanted {
                Some(p) => mach::set_time_constraint(p),
                None => mach::set_standard(),
            };
            APPLIED.set(wanted);
        }
        Duration::ZERO
    }

    /// Timer coalescing delays an ordinary thread's wake-up by a few milliseconds, which only
    /// matters for short frames. Very short periods are the uncapped loop, which must not run at
    /// real-time priority.
    #[cfg(target_os = "macos")]
    pub fn wants_time_constraint(period: Duration) -> bool {
        (Duration::from_millis(4)..=Duration::from_millis(12)).contains(&period)
    }

    #[cfg(target_os = "macos")]
    pub mod mach {
        use std::time::Duration;

        const THREAD_STANDARD_POLICY: u32 = 1;
        const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;
        /// CPU time asked for within each period.
        const COMPUTATION: Duration = Duration::from_millis(2);

        #[repr(C)]
        struct Timebase {
            numer: u32,
            denom: u32,
        }

        unsafe extern "C" {
            fn pthread_self() -> usize;
            fn pthread_mach_thread_np(thread: usize) -> u32;
            fn mach_timebase_info(info: *mut Timebase) -> i32;
            fn thread_policy_set(thread: u32, flavor: u32, info: *const u32, count: u32) -> i32;
        }

        fn set_policy(flavor: u32, info: &[u32]) -> bool {
            let count = u32::try_from(info.len()).expect("a policy has a few words");
            // SAFETY: no arguments.
            let thread = unsafe { pthread_self() };
            // SAFETY: `thread` is the calling thread, alive for the whole call.
            let port = unsafe { pthread_mach_thread_np(thread) };
            // SAFETY: `info` holds `count` words.
            unsafe { thread_policy_set(port, flavor, info.as_ptr(), count) == 0 }
        }

        /// Asks for the real-time scheduling class with a wake-up every `period`.
        pub fn set_time_constraint(period: Duration) -> bool {
            let mut base = Timebase { numer: 0, denom: 0 };
            // SAFETY: `base` is a valid out-parameter.
            if unsafe { mach_timebase_info(&raw mut base) } != 0 || base.numer == 0 {
                return false;
            }
            let ticks = |d: Duration| {
                u32::try_from(d.as_nanos() * u128::from(base.denom) / u128::from(base.numer)).unwrap_or(u32::MAX)
            };
            // period, computation, constraint, preemptible
            let info = [ticks(period), ticks(COMPUTATION.min(period / 2)), ticks(period), 1];
            set_policy(THREAD_TIME_CONSTRAINT_POLICY, &info)
        }

        /// Returns the thread to ordinary time sharing.
        pub fn set_standard() -> bool {
            set_policy(THREAD_STANDARD_POLICY, &[0])
        }
    }

    /// Raises the system timer to 1 ms once; short periods also poll for the last half
    /// millisecond.
    #[cfg(target_os = "windows")]
    pub fn prepare(period: Duration) -> Duration {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(milliseconds: u32) -> u32;
        }
        static FINE_TIMER: std::sync::Once = std::sync::Once::new();
        // SAFETY: no pointers; the system undoes the request when the process ends.
        FINE_TIMER.call_once(|| unsafe {
            timeBeginPeriod(1);
        });
        if period <= Duration::from_millis(10) { Duration::from_micros(500) } else { Duration::ZERO }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub fn prepare(_period: Duration) -> Duration {
        Duration::ZERO
    }
}

/// Installs `canvas` as the platform half of the framework's run loop ([`Framework::set_event_pump`]). Each turn is [`WinEventQueue::pump_turn`], and the loop then idles.
/// There is no counterpart to the Mac's system lock (screen saver / fast user switching), so the pump always lets the loop idle.
pub fn install_event_pump(fw: &Framework, canvas: &Rc<WinEventQueue>) {
    let q = Rc::downgrade(canvas);
    fw.set_event_pump(move |_fw| {
        if let Some(q) = q.upgrade() {
            q.pump_turn();
        }
        true
    });
}

/// What the three message targets do with an event.
pub fn dispatch(mgr: &Rc<WindowManager>, ev: CanvasEvent) {
    match ev {
        CanvasEvent::Mouse { kind, x, y, key_flags, wheel } => {
            let mut m = Message::mouse(kind, x, y, key_flags, wheel);
            mgr.process_mouse_message(&mut m);
        }
        CanvasEvent::Key { kind, key, key_flags, repeat } => {
            let mut m = Message::key(kind, key, key_flags, repeat);
            mgr.process_keyboard_message(&mut m);
        }
        CanvasEvent::Canvas { kind } => mgr.on_canvas_event(kind),
        CanvasEvent::Quit => {
            if let Some(c) = mgr.get_canvas() {
                c.request_quit();
            }
        }
        CanvasEvent::Private { .. } => {}
        CanvasEvent::Gesture(g) => {
            let h = GESTURE_HANDLER.with(|h| h.borrow().clone());
            if !h.is_some_and(|h| h(&g)) {
                dispatch_gesture_fallback(mgr, &g);
            }
        }
    }
}

#[cfg(test)]
mod pacing_tests {
    use super::*;

    const PERIOD: Duration = Duration::from_millis(8);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Late wake-ups do not accumulate: the deadlines stay on the grid of the first one.
    #[test]
    fn deadlines_advance_by_exact_periods() {
        let origin = Instant::now();
        let mut due = origin + PERIOD;
        for _ in 0..100 {
            due = next_frame_deadline(due, due + ms(3), PERIOD);
        }
        assert_eq!(due, origin + PERIOD * 101);
    }

    /// One slightly slow frame is made up; a long stall restarts the grid instead.
    #[test]
    fn a_stall_resynchronises_without_a_burst() {
        let due = Instant::now() + PERIOD;
        assert_eq!(next_frame_deadline(due, due + PERIOD * 2, PERIOD), due + PERIOD);
        let late = due + ms(200);
        assert_eq!(next_frame_deadline(due, late, PERIOD), late + PERIOD);
    }

    /// A wait ended by input starts the next period at that moment.
    #[test]
    fn an_early_wake_counts_from_now() {
        let now = Instant::now();
        assert_eq!(next_frame_deadline(now + ms(5), now, PERIOD), now + PERIOD);
    }

    /// An empty queue waits for the deadline; a queued event and a closed queue do not.
    #[test]
    fn pump_waits_only_when_there_is_nothing_to_read() {
        let (q, sender) = WinEventQueue::new();
        q.wait.set(ms(30));
        let t = Instant::now();
        q.pump_os();
        assert!(t.elapsed() >= ms(30));
        q.wait.set(Duration::from_secs(60));
        sender.send(CanvasEvent::Canvas { kind: canvas_kind::PAINT });
        q.pump_os();
        assert!(q.pop().is_some());
        sender.send(CanvasEvent::Quit);
        q.pump_os();
        q.pump_os();
        assert!(t.elapsed() < Duration::from_secs(30));
    }

    /// Behaviour: after a late wake-up live play keeps the next deadline on the fixed grid (previous deadline plus one
    /// period), and the deterministic kernel counts the period from the turn's end instead.
    /// Why: the grid pacing is a live-only optimisation; deterministic runs must follow the original's turn-by-turn pacing.
    #[test]
    fn the_grid_pacing_is_live_only() {
        // A long period: the wait ends at `due` (10 ms), and only a wake-up two periods late would restart the grid
        // (`a_stall_resynchronises_without_a_burst`), which a busy machine reached with a 30 ms period.
        let period = Duration::from_secs(1);
        let deadline_after = |deterministic: bool| {
            let _mode = framework::clock::deterministic_on_this_thread(deterministic);
            let (q, _sender) = WinEventQueue::new();
            q.wait.set(period);
            let due = Instant::now() + ms(10);
            q.upd_with(Some(due), |s, v| s.deadline = v);
            q.pump_os();
            (due, q.rd(|s| s.deadline).unwrap())
        };
        let (due, next) = deadline_after(false);
        assert_eq!(next, due + period, "live: on the grid");
        let (due, next) = deadline_after(true);
        assert!(next > due + period, "deterministic: counted from the end of the wait");
    }

    /// The real-time policy is accepted for a display period and can be undone.
    #[cfg(target_os = "macos")]
    #[test]
    fn time_constraint_policy_applies_to_short_periods() {
        assert!(timer::wants_time_constraint(PERIOD));
        assert!(!timer::wants_time_constraint(ms(1)), "the uncapped loop");
        assert!(!timer::wants_time_constraint(ms(16)));
        assert!(timer::mach::set_time_constraint(PERIOD));
        assert!(timer::mach::set_standard());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<QueueState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = QueueState::new();
        assert_eq!(s.pump_depth, 0);
        assert!(s.deadline.is_none());
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let (q, _tx) = WinEventQueue::new();
        assert_eq!(q.pump_depth(), 0);
        q.upd_with(q.pump_depth() + 1, |s, v| s.pump_depth = v);
        assert_eq!(q.pump_depth(), 1);
        let now = Instant::now();
        q.upd_with(Some(now), |s, v| s.deadline = v);
        assert_eq!(q.rd(|s| s.deadline), Some(now));
    }
}
