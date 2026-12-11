//! The window manager. The platform half drives SDL on the Mac; that part is replaced by [`crate::platform`]: the canvas event queue the winit adapter fills, read through the same three message targets (canvas / mouse / key).
//! Capture, focus, modal window, current mouse window and main window are held as strong references. The valid-window list is weak and never takes a reference.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use av_base::{Framework, Service};
use framework::math::Rect;

use crate::flags::*;
use crate::ids;
use crate::message::{Message, msg};
use crate::platform::{WinEventQueue, canvas_kind};
use crate::rz::{CursorManager, Keyboard};
use crate::services;
use crate::win::{WinInterface, WinMessageFilter, WinRef, Window, handle_of, new_gzwin};
use framework::cast::*;

mod question;
mod world;
pub use world::WindowGate;

/// The window-manager interface the game's modal dialogs call: the four slots of their `DoModalWin`. Callers look it up with `ctx().try_win_mgr()`; the app registers [`WindowManager`] under that id, and a test registers its fake.
pub trait WinMgrInterface {
    fn is_window_valid(&self, win: Option<&WinRef>) -> bool;
    fn get_focus(&self) -> Option<WinRef>;
    /// Sets focus to the given window: the result is not read by these callers.
    fn set_focus(&self, win: Option<&WinRef>);
    /// Runs the given window as a modal window: the result is not read by these callers.
    fn do_modal_win(&self, win: &WinRef);
}
framework::interface_id!(dyn WinMgrInterface = ids::IID_IGZWINMGR);

impl WinMgrInterface for WindowManager {
    fn is_window_valid(&self, win: Option<&WinRef>) -> bool {
        WindowManager::is_window_valid(self, win)
    }
    fn get_focus(&self) -> Option<WinRef> {
        WindowManager::get_focus(self)
    }
    fn set_focus(&self, win: Option<&WinRef>) {
        WindowManager::set_focus(self, win);
    }
    fn do_modal_win(&self, win: &WinRef) {
        WindowManager::do_modal_win(self, win);
    }
}

/// One posted message (56-byte list node in the original): target pointer,
/// then the Message. `target == 0` means "every valid window".
struct Posted {
    target: u64,
    msg: Message,
}

/// WinMgrW32 (WinMgrBase + the canvas/SDL plumbing).
pub struct WindowManager {
    st: RefCell<WinMgrState>,
    self_weak: RefCell<Weak<WindowManager>>,
    /// Queued posted messages. The original's critical section is not needed: the code is
    /// single-threaded here.
    posted: RefCell<VecDeque<Posted>>,
    capture: RefCell<Option<WinRef>>,
    focus: RefCell<Option<WinRef>>,
    modal: RefCell<Option<WinRef>>,
    current_mouse: RefCell<Option<WinRef>>,
    /// A window drawn over the whole game (the HTML HUD) that keeps the mouse where it claims a point, even while a
    /// game dialog is modal. Weak: its owner removes it.
    overlay: RefCell<Option<Weak<dyn WinInterface>>>,
    /// While a front end draws its own interface over the game: which windows may draw and take input (see the
    /// `world` module). None draws and dispatches as the window tree always does.
    gate: RefCell<Option<Rc<WindowGate>>>,
    /// main window
    main: RefCell<Option<WinRef>>,
    /// A set of windows keyed by handle: each handle maps to its window. Broadcast order is the
    /// hash-set order in the original (pointer hashes); here it is registration order
    /// (`valid_order`).
    valid: RefCell<HashMap<u64, Weak<dyn WinInterface>>>,
    valid_order: RefCell<Vec<u64>>,
    /// A weak reference to the framework, read during Init. The modal loop pumps it and calls its
    /// `OnIdle`. Weak: the framework owns the manager as a system service.
    framework: RefCell<Weak<Framework>>,
    /// The modal message loop frames currently running, innermost last. Each nested modal loop pushes one frame.
    modal_loops: RefCell<Vec<ModalFrame>>,
    /// The keyboard state.
    keyboard: Rc<Keyboard>,
    cursor_manager: RefCell<Option<Rc<CursorManager>>>,
    /// The plot strategy list, and whether plotting is active.
    plot_strategy: RefCell<VecDeque<WinRef>>,
    /// Windows that have been condemned.
    condemned: RefCell<Vec<Weak<dyn WinInterface>>>,
    /// Deferred `EndModal` codes, keyed by window.
    deferred_end_modal: RefCell<BTreeMap<u64, u64>>,
    /// Key filters.
    key_filters: RefCell<Vec<Rc<dyn WinMessageFilter>>>,
    /// Whether a new capture may replace an existing one (1).
    pub f270_capture_replaces: Cell<bool>,
    /// Whether the mouse outside the modal window updates the mouse-over window (0).
    pub f271_hover_outside_modal: Cell<bool>,
    /// `DoModalWin` releases the capture (1).
    pub f272_modal_releases_capture: Cell<bool>,
    /// `DoModalWin` shows the window (1).
    pub f273_modal_shows: Cell<bool>,
    /// `DoModalWin` pulls the window to front (1).
    pub f274_modal_to_front: Cell<bool>,
    /// Remove the window from its parent after the modal loop: always (0) / when `DoModalWin` added
    /// it (1).
    pub f275_modal_always_removes: Cell<bool>,
    pub f276_modal_removes_added: Cell<bool>,
    /// The canvas: an event queue standing in for SDL.
    canvas: RefCell<Option<Rc<WinEventQueue>>>,
}

/// Plain-data state of [`WindowManager`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinMgrState {
    inited: bool,
    /// The system service's ID and whether it is running. The priorities are the constants of the
    /// constructor, see [`ids`].
    rz_service_id: u32,
    rz_service_running: bool,
    /// The cursor position last seen, and the last mouse key flags.
    last_cursor: (i32, i32),
    last_mouse_flags: u32,
    /// Whether plotting is enabled (set to 1 by the constructor).
    plot_enabled: bool,
    plot_active: bool,
    /// How many times the manager is currently marked busy.
    busy: i32,
    /// The next instance ID to hand out (the constructor sets it to 1).
    next_instance_id: u32,
    modal_nest_count: u32,
    /// The static `s_size` of `ProcessPostedMessages`.
    posted_budget: i32,
    /// The static `nReentrancyCount` of `DestroyCondemnedWindows`.
    destroy_reentrancy: i32,
}

impl WinMgrState {
    /// Values a freshly constructed `WindowManager` starts with.
    fn new() -> Self {
        Self {
            inited: false,
            rz_service_id: ids::SERVICE_GZWIN_MGR,
            rz_service_running: false,
            last_cursor: (0, 0),
            last_mouse_flags: 0,
            plot_enabled: true,
            plot_active: false,
            busy: 0,
            next_instance_id: 1,
            modal_nest_count: 0,
            posted_budget: 0,
            destroy_reentrancy: 0,
        }
    }
}

impl WindowManager {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinMgrState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinMgrState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

impl WindowManager {
    /// Constructs the manager with default state.
    pub fn new() -> Rc<WindowManager> {
        let m = Rc::new(WindowManager {
            self_weak: RefCell::new(Weak::new()),
            posted: RefCell::new(VecDeque::new()),
            st: RefCell::new(WinMgrState::new()),
            capture: RefCell::new(None),
            focus: RefCell::new(None),
            modal: RefCell::new(None),
            current_mouse: RefCell::new(None),
            overlay: RefCell::new(None),
            gate: RefCell::new(None),
            main: RefCell::new(None),
            valid: RefCell::new(HashMap::default()),
            valid_order: RefCell::new(Vec::new()),
            framework: RefCell::new(Weak::new()),
            modal_loops: RefCell::new(Vec::new()),
            keyboard: Rc::new(Keyboard::new()),
            cursor_manager: RefCell::new(None),
            plot_strategy: RefCell::new(VecDeque::new()),
            condemned: RefCell::new(Vec::new()),
            deferred_end_modal: RefCell::new(BTreeMap::new()),
            key_filters: RefCell::new(Vec::new()),
            f270_capture_replaces: Cell::new(true),
            f271_hover_outside_modal: Cell::new(false),
            f272_modal_releases_capture: Cell::new(true),
            f273_modal_shows: Cell::new(true),
            f274_modal_to_front: Cell::new(true),
            f275_modal_always_removes: Cell::new(false),
            f276_modal_removes_added: Cell::new(true),
            canvas: RefCell::new(None),
        });
        *m.self_weak.borrow_mut() = Rc::downgrade(&m);
        m
    }

    fn this(&self) -> Rc<WindowManager> {
        self.self_weak.borrow().upgrade().expect("window manager alive")
    }

    pub fn service_id(&self) -> u32 {
        ids::SERVICE_GZWIN_MGR
    }

    /// Initialises the base state (main window, tick registration, cursor manager), then the canvas.
    pub fn init(&self) -> bool {
        if self.rd(|s| s.inited) {
            return true;
        }
        self.base_init();
        if self.canvas.borrow().is_none() {
            // The original asks the graphic system for its canvas and
            // registers the three message targets on the canvas's message
            // server. The canvas here is the event queue installed with
            // set_canvas; without one the manager still works headless.
        }
        self.upd(|s| s.inited = true);
        true
    }

    fn base_init(&self) {
        if self.rd(|s| s.inited) {
            return;
        }
        self.upd(|s| s.inited = true);
        if self.main.borrow().is_none() {
            let m = self.this();
            let w: WinRef = crate::win::finish_new(Window::new_with(Some(&m)));
            *self.main.borrow_mut() = Some(w.clone());
            w.init();
        }
        // if (fb0 == 0) fb0 = GetFramework(); fb0->AddToTick(this + 8).
        // (The original has no null check; a manager running without a
        // framework, as in the window tests, skips the registration.)
        if self.framework().is_none()
            && let Some(fw) = Framework::current()
        {
            *self.framework.borrow_mut() = Rc::downgrade(&fw);
        }
        if let Some(fw) = self.framework() {
            fw.add_to_tick(self.this());
        }
        if self.cursor_manager.borrow().is_none() {
            let cm = services::cursor_manager().unwrap_or_default();
            cm.init();
            *self.cursor_manager.borrow_mut() = Some(cm);
        }
    }

    pub fn shutdown(&self) -> bool {
        if !self.rd(|s| s.inited) {
            return true;
        }
        self.set_canvas(None);
        self.upd(|s| s.inited = false);
        let cap = self.capture.borrow_mut().take();
        let modal = self.modal.borrow_mut().take();
        let cur = self.current_mouse.borrow_mut().take();
        // The main window is shut down while the main slot still holds it; the slot is cleared afterwards.
        let main_now = self.main.borrow().clone();
        if let Some(m) = main_now.as_ref() {
            m.shutdown();
        }
        let main = self.main.borrow_mut().take();
        drop(main_now);
        if let Some(cm) = self.cursor_manager.borrow_mut().take() {
            cm.shutdown();
        }
        let focus = self.focus.borrow_mut().take();
        drop((cap, modal, cur, main, focus));
        true
    }

    /// fb0: the framework the manager ticks with and whose event pump and
    /// `OnIdle` the modal loop calls.
    pub fn framework(&self) -> Option<Rc<Framework>> {
        self.framework.borrow().upgrade()
    }

    /// The tail of Init for a manager that was initialised before the
    /// framework existed (the window tests build the manager first):
    /// `fb0 = framework; fb0->AddToTick(this)`.
    pub fn attach_framework(&self, fw: &Rc<Framework>) {
        *self.framework.borrow_mut() = Rc::downgrade(fw);
        fw.add_to_tick(self.this());
    }

    /// Installs the canvas (event queue) the manager reads input from and posts private events to, and registers the manager as the canvas's message target, registering its three targets on the canvas's message server.
    pub fn set_canvas(&self, canvas: Option<Rc<WinEventQueue>>) {
        if let Some(c) = canvas.as_ref() {
            c.register_targets(Rc::downgrade(&self.this()));
        }
        let old = std::mem::replace(&mut *self.canvas.borrow_mut(), canvas);
        if let Some(old) = old
            && !self.canvas.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &old))
        {
            old.register_targets(Weak::new());
        }
    }

    pub fn get_canvas(&self) -> Option<Rc<WinEventQueue>> {
        self.canvas.borrow().clone()
    }

    /// Processes posted messages on each tick. Timers are also polled here; see the `rz` module docs.
    pub fn on_tick(&self, _elapsed: u32) -> bool {
        crate::rz::poll_timers();
        self.process_posted_messages();
        true
    }

    pub fn get_main_window(&self) -> Option<WinRef> {
        self.main.borrow().clone()
    }

    pub fn set_main_win(&self, win: Option<&WinRef>) -> bool {
        let same = match (&*self.main.borrow(), win) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        if self.rd(|s| s.inited) {
            self.set_focus(None);
            let cap = self.get_capture();
            self.release_capture(cap.as_ref());
        }
        let old = std::mem::replace(&mut *self.main.borrow_mut(), win.cloned());
        drop(old);
        let main = self.main.borrow().clone();
        let Some(main) = main.filter(|_| self.rd(|s| s.inited)) else { return true };
        if let Some(r) = self.canvas.borrow().as_ref().map(|c| c.canvas_rect()) {
            main.set_area(0, 0, r.right - r.left, r.bottom - r.top);
        }
        main.init();
        self.set_focus(Some(&main));
        true
    }

    /// Returns the main window if it answers `iid`.
    pub fn get_main_win_as(&self, iid: u32) -> Option<WinRef> {
        self.main.borrow().clone().filter(|w| w.query_interface(iid))
    }

    /// Plot: appends the main window to the plot strategy and, if that succeeds, executes the strategy. Execution runs the main window's Plot (`PlotComposite`, `PlotPresent`, then any windows queued along the way). Returns the execute result, or false when the append failed.
    /// With a window gate installed only the windows it lets through are drawn ([`WindowManager::set_window_gate`]).
    pub fn plot(&self) -> bool {
        if !self.rd(|s| s.plot_enabled) {
            return false;
        }
        if let Some(gate) = self.window_gate() {
            return self.plot_gated(&*gate);
        }
        self.plot_strategy.borrow_mut().clear();
        self.upd(|s| s.plot_active = true);
        let main = self.main.borrow().clone();
        let r = main.is_some_and(|m| self.append_to_plot_strategy(&m)) && self.execute_plot_strategy();
        self.upd(|s| s.plot_active = false);
        r
    }

    pub fn set_plot_enabled(&self, on: bool) {
        self.upd(|s| s.plot_enabled = on);
    }

    /// Appends the window to the plot strategy, only while Plot is running.
    pub fn append_to_plot_strategy(&self, w: &WinRef) -> bool {
        if !self.rd(|s| s.plot_active) {
            return false;
        }
        self.plot_strategy.borrow_mut().push_back(w.clone());
        true
    }

    /// Calls `Plot()` on each queued window, in order.
    pub fn execute_plot_strategy(&self) -> bool {
        if !self.rd(|s| s.plot_active) {
            return false;
        }
        // This exists only in Avenue: a frame-log phase (framework::perf) for the manager's
        // per-frame UI paint. `execute_plot_strategy` is re-entrant for unbuffered child windows
        // (`win.rs:plot`), so only the outermost call opens a span instead of double-counting
        // nested work.
        thread_local! {
            static UI_PAINT_DEPTH: Cell<u32> = const { Cell::new(0) };
        }
        struct UiPaintDepthGuard;
        impl Drop for UiPaintDepthGuard {
            fn drop(&mut self) {
                UI_PAINT_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
            }
        }
        let outer = UI_PAINT_DEPTH.with(|d| {
            let n = d.get();
            d.set(n + 1);
            n == 0
        });
        let _depth_guard = UiPaintDepthGuard;
        let _perf = outer.then(|| framework::perf::span(framework::perf::Phase::UiPaint));
        // This exists only in Avenue, enabled by `AVENUE_FRAME_LOG=2`: the windows painted this
        // frame (id, absolute area), to find what repaints every frame with nothing changed
        // (fps-sim.md, task 3). Log only.
        let list = framework::perf::paint_list_enabled();
        let mut painted = String::new();
        loop {
            let next = self.plot_strategy.borrow_mut().pop_front();
            match next {
                Some(w) => {
                    if list {
                        let a = w.get_area_absolute();
                        let _ = write!(painted, " {:#x}@{:?}", w.get_id(), a);
                    }
                    w.plot();
                }
                None => break,
            }
        }
        if list {
            eprintln!("avenue: paint-list {painted}");
            if outer {
                // Each Paint's own time: the `ui-paint` phase is inclusive, so a window whose paint runs the 3D walk and the frame path's stage shows here as the big one.
                let mut line = String::new();
                for (id, a, t) in crate::win::base::take_paint_times() {
                    let _ = write!(line, " {id:#x}@{:?}={}us", a, t.as_micros());
                }
                eprintln!("avenue: paint-time{line}");
            }
        }
        true
    }

    /// Posts a message. Maps the type to a Win32-style message id (5→256, 6→257, 7→513, 8→516, 10→514, 11→517, 13→512, 14→522, 15→1792, 1128837393→28, anything else 0), remaps the mouse key flags for types 7..14, and hands `{msg, wparam, lparam}` to the canvas's system-message post.
    /// On macOS the post drops mouse (512..522), key (256/257) and activate (28) messages and posts everything else as an SDL user event; the modal loop is the only reader of those.
    pub fn win_msg_post(&self, msg_type: u32, wparam: u64, lparam: u64) -> bool {
        let mut wparam = wparam;
        if msg_type.wrapping_sub(7) <= 7 {
            let v = wparam.trunc::<u32>();
            let low_bits = v & 3;
            let shifted = (wparam >> 4).trunc::<u32>();
            let flag_a = shifted & 1;
            let packed = (low_bits * 4 + flag_a) | (shifted & 2);
            let mask_bit = ((wparam >> 2).trunc::<u32>()) & 0x10;
            wparam = u64::from(mask_bit | packed);
        }
        let win32 = win32_message(msg_type);
        let Some(canvas) = self.canvas.borrow().clone() else { return false };
        canvas.post_system_message(win32, wparam, lparam)
    }

    /// Posts a mouse message: `gz_win_msg_post(type, flags, y << 16 | (u16)x)`.
    pub fn win_msg_post_mouse(&self, msg_type: u32, x: i32, y: i32, flags: u32) -> bool {
        let lparam = u64::from((y.cast_unsigned()) << 16 | (x.cast_unsigned() & 0xFFFF));
        self.win_msg_post(msg_type, u64::from(flags), lparam)
    }

    pub fn win_msg_post_keyboard(&self, msg_type: u32, a: u32, b: u32) -> bool {
        self.win_msg_post(msg_type, u64::from(a), u64::from(b))
    }

    /// Sends the message to the target when it is valid, by calling `do_message`.
    pub fn send_message_to_target(&self, target: Option<&WinRef>, m: &mut Message) -> bool {
        match target {
            Some(t) if self.is_window_valid(Some(t)) => t.do_message(m),
            _ => false,
        }
    }

    /// Sends a message to a target. For a valid target it returns the target's result; otherwise false.
    pub fn send_message_to_target5(&self, target: Option<&WinRef>, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        if let Some(t) = target
            && self.is_window_valid(Some(t))
        {
            let mut m = Message::new(msg_type, p1, p2, p3);
            return t.do_message(&mut m);
        }
        false
    }

    /// Appends the message to the queue of posted messages.
    pub fn post_message_to_target(&self, target: Option<&WinRef>, m: Message) -> bool {
        self.posted.borrow_mut().push_back(Posted { target: handle_of(target), msg: m });
        true
    }

    /// `PostMessageToTarget` with a raw window pointer value (a handle that may
    /// belong to a window that has died; `ProcessPostedMessages` drops it).
    pub fn post_message_to_handle(&self, target: u64, m: Message) -> bool {
        self.posted.borrow_mut().push_back(Posted { target, msg: m });
        true
    }

    pub fn post_message_to_target5(&self, target: Option<&WinRef>, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        self.post_message_to_target(target, Message::new(msg_type, p1, p2, p3))
    }

    pub fn posted_count(&self) -> usize {
        self.posted.borrow().len()
    }

    /// Handles as many messages as were queued when the batch started (the `posted_budget` counter
    /// is shared with nested calls). Messages for windows that are no longer valid are dropped,
    /// except a null target, which goes to every valid window inside the increment and decrement
    /// of the busy count.
    pub fn process_posted_messages(&self) {
        if self.rd(|s| s.posted_budget) > 0 {
            {
                let v = self.rd(|s| s.posted_budget) - 1;
                self.upd(|s| s.posted_budget = v);
            };
        } else {
            {
                let v = self.posted.borrow().len().trunc::<i32>();
                self.upd(|s| s.posted_budget = v);
            };
            let v = self.rd(|s| s.posted_budget);
            self.upd(|s| s.posted_budget = v - 1);
            if v <= 0 {
                return;
            }
        }
        loop {
            let next = self.posted.borrow_mut().pop_front();
            let Some(Posted { target, msg: m }) = next else {
                // The original would read the list header here (UB); stop.
                break;
            };
            let mut m = m;
            match self.window_from_handle(target) {
                Some(w) => {
                    w.do_message(&mut m);
                }
                None => {
                    if target == 0 {
                        // Broadcast: walks the live valid set with one message, so a window sees changes the previous one made and windows removed on the way are skipped.
                        self.increment_busy_count();
                        let handles: Vec<u64> = self.valid_windows().iter().map(|w| w.win().handle()).collect();
                        for h in handles {
                            if let Some(w) = self.window_from_handle(h) {
                                w.do_message(&mut m);
                            }
                        }
                        self.decrement_busy_count();
                    }
                }
            }
            let v = self.rd(|s| s.posted_budget);
            self.upd(|s| s.posted_budget = v - 1);
            if v <= 0 {
                break;
            }
        }
    }

    /// Handles a mouse message: capture window, else modal
    /// window, else the main window's hit test. With a window gate installed, a capture or modal window the gate
    /// holds back gets nothing and the hit test skips every gated window.
    pub fn process_mouse_message(&self, m: &mut Message) -> bool {
        let t = m.msg_type;
        let x = m.p1.trunc::<i32>();
        let y = m.p2.trunc::<i32>();
        {
            let v = (x, y);
            self.upd(|s| s.last_cursor = v);
        };
        {
            let v = (m.p3 >> 16).trunc::<u32>();
            self.upd(|s| s.last_mouse_flags = v);
        };
        let gate = self.window_gate();
        let cap = self.capture.borrow().clone().filter(|c| gate.is_none() || self.lets_through(c));
        if let Some(cap) = cap {
            if t == msg::MOUSE_MOVE {
                let (mut px, mut py) = (x, y);
                cap.screen_to_window_coordinates(&mut px, &mut py);
                crate::win::base::set_low32(&mut m.p1, px);
                crate::win::base::set_low32(&mut m.p2, py);
                self.set_current_mouse_win(Some(&cap));
                return cap.do_message(m);
            }
            if !cap.is_enabled() {
                let main = self.main.borrow().clone();
                if let Some(main) = main {
                    let w = if gate.is_some() { self.window_at(x, y) } else { main.get_child_window_from_point(x, y) };
                    self.set_current_mouse_win(w.as_ref());
                }
                return false;
            }
            let (mut px, mut py) = (x, y);
            cap.screen_to_window_coordinates(&mut px, &mut py);
            crate::win::base::set_low32(&mut m.p1, px);
            crate::win::base::set_low32(&mut m.p2, py);
            if t.wrapping_sub(msg::MOUSE_DOWN_L) <= 1 {
                cap.pull_to_front();
                self.set_focus(Some(&cap));
            }
            self.set_current_mouse_win(Some(&cap));
            return cap.do_message(m);
        }
        let modal = self.modal.borrow().clone();
        if let Some(gate) = gate.as_ref()
            && modal.as_ref().is_none_or(|w| !self.lets_through(w))
        {
            return self.mouse_gated(&**gate, modal, m);
        }
        if let Some(modal) = modal {
            let inside = modal.is_point_in_window_screen_coordinates(x, y);
            let deliver = if t == msg::MOUSE_MOVE {
                if inside { Some(modal.is_visible()) } else { None }
            } else if inside && modal.is_visible() {
                Some(modal.is_enabled())
            } else {
                None
            };
            if deliver == Some(true) {
                return modal.process_cursor_message(m);
            }
            if deliver.is_none()
                && let Some(overlay) = self.get_overlay()
                && overlay.is_visible()
                && overlay.is_point_in_window_screen_coordinates(x, y)
            {
                return overlay.process_cursor_message(m);
            }
            if !self.f271_hover_outside_modal.get() {
                return false;
            }
            let main = self.main.borrow().clone();
            if let Some(main) = main {
                let w = main.get_child_window_from_point(x, y);
                self.set_current_mouse_win(w.as_ref());
            }
            return false;
        }
        let main = self.main.borrow().clone();
        match main {
            Some(main) => main.process_cursor_message(m),
            None => false,
        }
    }

    /// Handles a keyboard message: keyboard state, then the target (focus if enabled, else the main
    /// window if enabled): key filters with envelope 26, the target and its ancestors with the
    /// envelope, the target with the message, the target and its ancestors (stopping after the
    /// modal window) with envelope 27, key filters again.
    pub fn process_keyboard_message(&self, m: &mut Message) -> bool {
        if m.msg_type == msg::KEY_DOWN {
            self.keyboard.process_key_down(m.p1.trunc::<u32>());
        } else if m.msg_type == msg::KEY_UP {
            self.keyboard.process_key_up(m.p1.trunc::<u32>());
        }
        let focus = self.focus.borrow().clone();
        let target = match focus {
            Some(f) if f.is_enabled() => Some(f),
            _ => {
                let main = self.main.borrow().clone();
                match main {
                    Some(mw) if mw.is_enabled() => Some(mw),
                    _ => None,
                }
            }
        };
        let Some(target) = target else { return false };
        // With a window gate, a key for a gated window goes to its nearest ancestor let through; none while a modal
        // window is up, where only the key filters see it.
        let gated = self.window_gate().is_some();
        let target = if gated { self.key_target_gated(target) } else { Some(target) };
        let Some(target) = target else {
            let inner = Rc::new(RefCell::new(m.clone()));
            let mut env = Message::new(msg::KEY_FILTER_PRE, 0, u64::from(m.msg_type), 0)
                .with_payload(crate::message::WinPayload::Envelope(inner.clone()));
            let taken = self.run_key_filters(&mut env) || {
                env.msg_type = msg::KEY_FILTER_POST;
                self.run_key_filters(&mut env)
            };
            let i = inner.borrow();
            (m.msg_type, m.p1, m.p2, m.p3) = (i.msg_type, i.p1, i.p2, i.p3);
            return taken;
        };
        let inner = Rc::new(RefCell::new(m.clone()));
        let mut env = Message::new(msg::KEY_FILTER_PRE, target.win().handle(), u64::from(m.msg_type), 0)
            .with_payload(crate::message::WinPayload::Envelope(inner.clone()));
        let sync = |m: &mut Message, inner: &Rc<RefCell<Message>>| {
            let i = inner.borrow();
            m.msg_type = i.msg_type;
            m.p1 = i.p1;
            m.p2 = i.p2;
            m.p3 = i.p3;
        };
        if self.run_key_filters(&mut env) {
            sync(m, &inner);
            return true;
        }
        let mut w = Some(target.clone());
        while let Some(cur) = w {
            if cur.do_message(&mut env) {
                sync(m, &inner);
                return true;
            }
            w = cur.get_parent_win();
        }
        sync(m, &inner);
        if target.do_message(m) {
            return true;
        }
        *inner.borrow_mut() = m.clone();
        env.msg_type = msg::KEY_FILTER_POST;
        let mut w = Some(target.clone());
        while let Some(cur) = w {
            if cur.do_message(&mut env) {
                sync(m, &inner);
                return true;
            }
            // The modal window is re-read on every step.
            let modal_h = self.modal.borrow().as_ref().map(|w| w.win().handle());
            if Some(cur.win().handle()) == modal_h {
                break;
            }
            w = cur.get_parent_win();
        }
        let r = self.run_key_filters(&mut env);
        sync(m, &inner);
        r
    }

    /// Flushes the canvas's input message queue.
    pub fn flush_input_message_queue(&self) -> bool {
        self.canvas.borrow().as_ref().is_some_and(|c| c.flush_input_message_queue())
    }

    /// Adds the window to the valid list. It also hands out instance IDs (a window whose instance
    /// ID is 0 gets the next ID, starting at 1).
    pub fn add_window_to_valid_list(&self, w: &WinRef) -> bool {
        let h = w.win().handle();
        if self.valid.borrow().contains_key(&h) {
            return false;
        }
        if w.get_instance_id() == 0 {
            let id = self.rd(|s| s.next_instance_id);
            {
                let v = id.wrapping_add(1);
                self.upd(|s| s.next_instance_id = v);
            };
            w.set_instance_id(id);
        }
        self.valid.borrow_mut().insert(h, Rc::downgrade(w));
        self.valid_order.borrow_mut().push(h);
        true
    }

    pub fn remove_window_from_valid_list(&self, w: &WinRef) -> bool {
        self.remove_window_from_valid_list_handle(w.win().handle())
    }

    pub fn remove_window_from_valid_list_handle(&self, h: u64) -> bool {
        let removed = self.valid.borrow_mut().remove(&h).is_some();
        if removed {
            self.valid_order.borrow_mut().retain(|&x| x != h);
        }
        removed
    }

    /// Releases capture, moves the focus away and forgets the mouse window when they are the window
    /// or one of its descendants.
    pub fn clean_up_window_references(&self, w: &WinRef) {
        self.clean_up_window_references_handle(w.win().handle(), w.get_notification_target());
    }

    /// The same, by handle (also used while the window is being dropped).
    pub fn clean_up_window_references_handle(&self, h: u64, notification_target: Option<WinRef>) {
        let in_chain = |x: &WinRef| x.win().handle() == h || crate::win::base::is_win_in_parent_chain(x.as_win(), h);
        let cap = self.capture.borrow().clone();
        if self.is_window_valid(cap.as_ref())
            && let Some(c) = cap
            && in_chain(&c)
        {
            self.release_capture(Some(&c));
        }
        let focus = self.focus.borrow().clone();
        if !self.is_window_valid(focus.as_ref()) {
            let main = self.main.borrow().clone();
            self.set_focus(main.as_ref());
        } else if let Some(f) = focus
            && in_chain(&f)
        {
            if let Some(nt) = notification_target {
                self.set_focus(Some(&nt));
            } else {
                let main = self.main.borrow().clone();
                self.set_focus(main.as_ref());
            }
        }
        let cur = self.current_mouse.borrow().clone();
        if !self.is_window_valid(cur.as_ref()) {
            *self.current_mouse.borrow_mut() = None;
        } else if let Some(c) = cur
            && in_chain(&c)
        {
            *self.current_mouse.borrow_mut() = None;
        }
        // The original never clears the modal or main window here.
        let _ = MODAL;
    }

    /// Destroys the window now when the manager is not busy. Otherwise the window goes into the
    /// condemned list, unless it or an ancestor is already there.
    pub fn destroy_window(&self, w: &WinRef) -> bool {
        if self.rd(|s| s.busy) <= 0 {
            return self.destroy_window_absolute(w);
        }
        if self.is_window_or_parent_in_condemned_list(w) {
            return true;
        }
        self.condemned.borrow_mut().push(Rc::downgrade(w));
        true
    }

    /// Returns whether the window is valid.
    pub fn is_window_valid(&self, w: Option<&WinRef>) -> bool {
        match w {
            None => false,
            Some(w) => self.valid.borrow().get(&w.win().handle()).is_some_and(|x| x.strong_count() > 0),
        }
    }

    /// The window a handle names, if it is still valid.
    pub fn window_from_handle(&self, h: u64) -> Option<WinRef> {
        if h == 0 {
            return None;
        }
        self.valid.borrow().get(&h).and_then(std::rc::Weak::upgrade)
    }

    /// The valid windows in registration order (broadcast targets).
    pub fn valid_windows(&self) -> Vec<WinRef> {
        let order = self.valid_order.borrow().clone();
        let v = self.valid.borrow();
        order.iter().filter_map(|h| v.get(h).and_then(std::rc::Weak::upgrade)).collect()
    }

    /// Returns the child window at the given point, looked up from the main window.
    pub fn get_window_from_point(&self, x: i32, y: i32) -> Option<WinRef> {
        let main = self.main.borrow().clone();
        main.and_then(|m| m.get_child_window_from_point(x, y))
    }

    /// Sends an exit message (20, with the new window as parameter) to the old window, then an
    /// enter message (19, with the old window as parameter) to the new one.
    pub fn set_current_mouse_win(&self, w: Option<&WinRef>) -> bool {
        let same = match (&*self.current_mouse.borrow(), w) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        let keep = w.cloned();
        let old = self.current_mouse.borrow().clone();
        if !self.is_window_valid(old.as_ref()) {
            *self.current_mouse.borrow_mut() = None;
        }
        let new = if self.is_window_valid(w) { w.cloned() } else { None };
        let cur = self.current_mouse.borrow().clone();
        if let Some(c) = cur.as_ref() {
            let mut m = Message::new(msg::MOUSE_EXIT, handle_of(new.as_ref()), 0, 0);
            c.do_message(&mut m);
        }
        if let Some(n) = new.as_ref() {
            let prev = self.current_mouse.borrow().clone();
            let mut m = Message::new(msg::MOUSE_ENTER, handle_of(prev.as_ref()), 0, 0);
            n.do_message(&mut m);
        }
        let differs = match (&*self.current_mouse.borrow(), &new) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if differs {
            let old = std::mem::replace(&mut *self.current_mouse.borrow_mut(), new);
            drop(old);
        }
        drop(keep);
        true
    }

    pub fn get_current_mouse_win(&self) -> Option<WinRef> {
        self.current_mouse.borrow().clone()
    }

    /// Returns the current capture window.
    pub fn get_capture(&self) -> Option<WinRef> {
        self.capture.borrow().clone()
    }

    /// Ignored when the window is already the capture window, or when another window has capture
    /// and `f270_capture_replaces` is clear. Sends 18 `(old, new)` to the old and then to the new
    /// capture window.
    pub fn set_capture(&self, w: Option<&WinRef>) -> bool {
        let cur = self.capture.borrow().clone();
        let same = match (&cur, w) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same || (cur.is_some() && !self.f270_capture_replaces.get()) {
            return true;
        }
        let old = cur;
        *self.capture.borrow_mut() = w.cloned();
        let (ho, hn) = (handle_of(old.as_ref()), handle_of(w));
        if old.is_some() {
            self.send_message_to_target5(old.as_ref(), msg::CAPTURE_CHANGED, ho, hn, 0);
        }
        let now = self.capture.borrow().clone();
        if now.is_some() {
            self.send_message_to_target5(now.as_ref(), msg::CAPTURE_CHANGED, ho, hn, 0);
        }
        true
    }

    /// Only the owner can release capture. Then a mouse move with the last position and flags is
    /// posted (which the Mac canvas drops, see [`WindowManager::win_msg_post`]).
    pub fn release_capture(&self, w: Option<&WinRef>) -> bool {
        let is_owner = match (&*self.capture.borrow(), w) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !is_owner {
            return false;
        }
        self.set_capture(None);
        let (x, y) = self.rd(|s| s.last_cursor);
        self.win_msg_post_mouse(msg::MOUSE_MOVE, x, y, self.rd(|s| s.last_mouse_flags));
        true
    }

    /// Shows or hides the cursor via the graphics service.
    pub fn show_cursor(&self, show: bool) -> bool {
        services::gs().is_some_and(|g| g.show_cursor(show))
    }

    /// Returns the cursor manager.
    pub fn get_cursor_manager(&self) -> Option<Rc<CursorManager>> {
        self.cursor_manager.borrow().clone()
    }

    /// Returns the last mouse position.
    pub fn get_cursor_screen_position(&self) -> (i32, i32) {
        self.rd(|s| s.last_cursor)
    }

    /// Returns the mouse position relative to the given window.
    pub fn get_cursor_relative_position(&self, w: &WinRef) -> (i32, i32) {
        let (mut x, mut y) = self.get_cursor_screen_position();
        w.screen_to_window_coordinates(&mut x, &mut y);
        (x, y)
    }

    /// Stores the cursor position and warps the OS cursor there.
    pub fn set_cursor_position(&self, x: i32, y: i32) {
        {
            let v = (x, y);
            self.upd(|s| s.last_cursor = v);
        };
        if let Some(c) = self.canvas.borrow().as_ref() {
            c.set_cursor_position(x, y);
        }
    }

    /// Returns the current focus window.
    pub fn get_focus(&self) -> Option<WinRef> {
        self.focus.borrow().clone()
    }

    /// Does nothing when the focus is unchanged or when the window is not valid. A window without
    /// flag 0x8000 leaves the focus alone. Kill (16, with the new window as parameter) goes to the
    /// old focus, then set (17, with the old window as parameter) to the new one.
    pub fn set_focus(&self, w: Option<&WinRef>) -> Option<WinRef> {
        let cur = self.focus.borrow().clone();
        let same = match (&cur, w) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return cur;
        }
        if !self.is_window_valid(w) {
            return cur;
        }
        let w = w.expect("valid implies some");
        if !w.get_flag(ACCEPT_FOCUS) {
            return self.focus.borrow().clone();
        }
        let old = self.focus.borrow().clone();
        if let Some(o) = old.as_ref() {
            self.send_message_to_target5(Some(o), msg::KILL_FOCUS, w.win().handle(), 0, 0);
        }
        let now = self.focus.borrow().clone();
        let differs = match (&now, Some(w)) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            _ => true,
        };
        if differs {
            *self.focus.borrow_mut() = Some(w.clone());
        }
        let nf = self.focus.borrow().clone();
        if let Some(n) = nf.as_ref() {
            self.send_message_to_target5(Some(n), msg::SET_FOCUS, handle_of(old.as_ref()), 0, 0);
        }
        drop(old);
        self.focus.borrow().clone()
    }

    /// Returns the keyboard.
    pub fn get_keyboard(&self) -> Rc<Keyboard> {
        self.keyboard.clone()
    }

    /// Registers a key filter, once per filter, at the end of the list.
    pub fn register_key_filter(&self, f: Rc<dyn WinMessageFilter>) {
        if self.key_filters.borrow().iter().any(|x| Rc::ptr_eq(x, &f)) {
            return;
        }
        self.key_filters.borrow_mut().push(f);
    }

    /// Unregisters a key filter.
    pub fn unregister_key_filter(&self, f: &Rc<dyn WinMessageFilter>) {
        let mut v = self.key_filters.borrow_mut();
        if let Some(p) = v.iter().position(|x| Rc::ptr_eq(x, f)) {
            v.remove(p);
        }
    }

    /// RunKeyFilters(Message&): `filter->DoMessage(nullptr, msg)` until one returns true.
    pub fn run_key_filters(&self, m: &mut Message) -> bool {
        let filters = self.key_filters.borrow().clone();
        for f in &filters {
            if f.do_message(None, m) {
                return true;
            }
        }
        false
    }

    /// Runs the given window as a modal window.
    pub fn do_modal_win(&self, win: &WinRef) -> u32 {
        if !self.is_window_valid(Some(win)) {
            return ids::MODAL_FAILED;
        }
        let main = self.get_main_window();
        let parent = win.get_parent_win();
        if (parent.is_none() || !self.is_window_valid(parent.as_ref()))
            && (main.is_none() || !self.is_window_valid(main.as_ref()))
        {
            return ids::MODAL_FAILED;
        }
        let Some(ms) = services::ms() else { return ids::MODAL_FAILED };
        let prev_focus = self.get_focus();
        let prev_modal = self.modal.borrow().clone();
        // v10: true when the window had no (valid) parent, i.e. DoModalWin adds it.
        let added = match parent.as_ref() {
            None => true,
            Some(p) => !self.is_window_valid(Some(p)),
        };
        let _keep = win.clone();
        let mut begin = Message::new(
            ids::MSG_BEGIN_MODAL,
            u64::from(win.get_id()),
            win.win().handle(),
            u64::from(self.rd(|s| s.modal_nest_count)),
        );
        ms.message_send(&mut begin);
        let result: u32;
        let ok = if parent.is_none() {
            let main = main.clone().expect("checked above");
            if main.child_add(win) {
                self.set_focus(Some(win));
                true
            } else {
                false
            }
        } else {
            self.set_focus(Some(win));
            true
        };
        if ok {
            if self.f272_modal_releases_capture.get() {
                let cap = self.get_capture();
                if !cap.as_ref().is_some_and(|c| Rc::ptr_eq(c, win)) {
                    self.set_capture(None);
                }
            }
            if self.f273_modal_shows.get() {
                win.show_window();
            }
            if self.f274_modal_to_front.get() {
                win.pull_to_front();
            }
            let differs = !self.modal.borrow().as_ref().is_some_and(|m| Rc::ptr_eq(m, win));
            if differs {
                *self.modal.borrow_mut() = Some(win.clone());
            }
            win.set_flag(MODAL, true);
            {
                let v = self.rd(|s| s.modal_nest_count) + 1;
                self.upd(|s| s.modal_nest_count = v);
            };
            result = self.modal_message_loop(win, u64::from(ids::MODAL_FAILED)).trunc::<u32>();
            {
                let v = self.rd(|s| s.modal_nest_count) - 1;
                self.upd(|s| s.modal_nest_count = v);
            };
            win.set_flag(MODAL, false);
            // Restore the previous modal window.
            let cur = self.modal.borrow().clone();
            let differs = match (&cur, &prev_modal) {
                (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            };
            if differs {
                *self.modal.borrow_mut() = prev_modal.clone();
            }
            // A deferred EndModal for the restored modal window ends it now.
            let restored = self.modal.borrow().clone();
            if let Some(r) = restored {
                let h = r.win().handle();
                let code = self.deferred_end_modal.borrow_mut().remove(&h);
                if let Some(code) = code {
                    self.end_modal(&r, code);
                }
            }
            if (self.f275_modal_always_removes.get() || (self.f276_modal_removes_added.get() && added))
                && let Some(p) = win.get_parent_win()
            {
                p.child_remove(win);
            }
            // Focus restoration.
            if self.is_window_valid(prev_focus.as_ref()) {
                let pf = prev_focus.clone().expect("valid");
                if win.is_win_in_child_chain(&pf) {
                    self.restore_focus_to_modal_or_clear(win);
                } else {
                    self.set_focus(Some(&pf));
                }
            } else {
                self.restore_focus_to_modal_or_clear(win);
            }
            // Calls the framework's idle hook once after the loop.
            if let Some(fw) = self.framework() {
                fw.on_idle();
            }
        } else {
            result = ids::MODAL_FAILED;
        }
        let mut end = Message::new(
            ids::MSG_END_MODAL,
            u64::from(win.get_id()),
            win.win().handle(),
            u64::from(self.rd(|s| s.modal_nest_count)),
        );
        ms.message_send(&mut end);
        drop(prev_modal);
        drop(prev_focus);
        result
    }

    /// The tail of `DoModalWin`'s focus restore: focus the modal window that is
    /// active again (if valid and outside the closed window), else clear the
    /// focus when it is inside the closed window.
    fn restore_focus_to_modal_or_clear(&self, win: &WinRef) {
        let modal = self.modal.borrow().clone();
        if self.is_window_valid(modal.as_ref()) {
            let m = modal.expect("valid");
            if !win.is_win_in_child_chain(&m) {
                self.set_focus(Some(&m));
                return;
            }
        }
        let focus = self.focus.borrow().clone();
        if self.is_window_valid(focus.as_ref()) && win.is_win_in_child_chain(focus.as_ref().expect("valid")) {
            self.set_focus(None);
        }
    }

    /// Returns whether a modal window is running.
    pub fn is_modal(&self) -> bool {
        self.rd(|s| s.modal_nest_count) != 0
    }

    /// Returns the keyboard of the window manager (the key table the keyboard target feeds;
    /// `IsKeyDownNow` / `IsToggleKeySet` ask its key-state source).
    pub fn keyboard(&self) -> Rc<Keyboard> {
        self.keyboard.clone()
    }

    pub fn get_modal_nest_count(&self) -> u32 {
        self.rd(|s| s.modal_nest_count)
    }

    pub fn get_modal_win(&self) -> Option<WinRef> {
        self.modal.borrow().clone()
    }

    /// Sets (or clears) the overlay window: while a dialog is modal, a mouse event outside the dialog still reaches
    /// the overlay where it claims the point, so an overlay that stands in for the dialog can be clicked.
    pub fn set_overlay(&self, overlay: Option<&WinRef>) {
        *self.overlay.borrow_mut() = overlay.map(Rc::downgrade);
    }

    /// The overlay window, while it is alive.
    pub fn get_overlay(&self) -> Option<WinRef> {
        self.overlay.borrow().as_ref().and_then(Weak::upgrade)
    }

    /// Shows a message box with the given text, caption and style. Creates the message box dialog,
    /// with the first string as the message and the second as the caption, then runs it modally.
    /// Returns the button ID, or -1.
    ///
    /// While a front end hosts the questions ([`crate::question`]) no box is made: the same question is asked
    /// through [`Self::ask`] and answers with the same button IDs; a style the box cannot lay out fails as the box
    /// does.
    pub fn msg_box(&self, text: &str, caption: &str, style: u32) -> i32 {
        if crate::question::hosted() {
            return match crate::question::Question::message_box(text, caption, style) {
                Some(question) => self.ask(question).code.cast_signed(),
                None => ids::MODAL_FAILED.cast_signed(),
            };
        }
        let Some(mb) = crate::com::create_msg_box() else { return -1 };
        if !mb.create_dlg(text, caption, style) {
            return -1;
        }
        let Some(w) = mb.as_win_ref() else { return -1 };
        let r = self.do_modal_win(&w).cast_signed();
        w.shutdown();
        r
    }

    /// Stub that always returns 0.
    pub fn set_gz_msg_box_cmd_id(&self, _a: u32, _b: u32, _c: bool) -> bool {
        false
    }

    /// Stub that always returns 0.
    pub fn get_gz_msg_box_cmd_id(&self) -> bool {
        false
    }

    /// Ends the modal window with the given code, by posting the end-modal message.
    pub fn end_modal(&self, win: &WinRef, code: u64) -> bool {
        self.win_msg_post(msg::END_MODAL, win.win().handle(), code)
    }

    /// Invalidates every valid window.
    pub fn invalidate_all_windows(&self) {
        for w in self.valid_windows() {
            w.invalidate_self();
        }
    }

    /// Destroys the window immediately, cleaning up references to it first.
    pub fn destroy_window_absolute(&self, w: &WinRef) -> bool {
        let valid = self.is_window_valid(Some(w));
        self.clean_up_window_references(w);
        let parent = if valid { w.get_parent_win() } else { None };
        if self.is_window_valid(parent.as_ref()) {
            return parent.expect("valid").child_delete_absolute(w);
        }
        if !valid {
            return false;
        }
        let keep = w.clone();
        keep.shutdown();
        drop(keep);
        true
    }

    /// Destroys the condemned windows. Not re-entrant.
    pub fn destroy_condemned_windows(&self) -> bool {
        if self.rd(|s| s.destroy_reentrancy) > 0 {
            return false;
        }
        {
            let v = self.rd(|s| s.destroy_reentrancy) + 1;
            self.upd(|s| s.destroy_reentrancy = v);
        };
        if self.rd(|s| s.busy) <= 0 {
            let mut i = 0;
            loop {
                let next = self.condemned.borrow().get(i).cloned();
                let Some(wk) = next else { break };
                if let Some(w) = wk.upgrade() {
                    self.destroy_window_absolute(&w);
                }
                i += 1;
            }
            self.condemned.borrow_mut().clear();
        }
        {
            let v = self.rd(|s| s.destroy_reentrancy) - 1;
            self.upd(|s| s.destroy_reentrancy = v);
        };
        true
    }

    /// Returns whether the window or one of its parents is in the condemned list.
    pub fn is_window_or_parent_in_condemned_list(&self, w: &WinRef) -> bool {
        let list: Vec<u64> =
            self.condemned.borrow().iter().filter_map(|x| x.upgrade().map(|w| w.win().handle())).collect();
        for c in list {
            let mut cur = Some(w.clone());
            while let Some(x) = cur {
                if x.win().handle() == c {
                    return true;
                }
                cur = x.get_parent_win();
            }
        }
        false
    }

    /// Increments the busy count and returns the new value.
    pub fn increment_busy_count(&self) -> i32 {
        {
            let v = self.rd(|s| s.busy) + 1;
            self.upd(|s| s.busy = v);
        };
        self.rd(|s| s.busy)
    }

    /// Decrements the busy count. Reaching 0 destroys the condemned windows.
    pub fn decrement_busy_count(&self) -> i32 {
        if self.rd(|s| s.busy) <= 0 {
            self.upd(|s| s.busy = 0);
            return 0;
        }
        let v = self.rd(|s| s.busy) - 1;
        self.upd(|s| s.busy = v);
        if v == 0 {
            self.destroy_condemned_windows();
        }
        self.rd(|s| s.busy)
    }

    pub fn busy_count(&self) -> i32 {
        self.rd(|s| s.busy)
    }

    /// Records a deferred end-modal code for the window.
    pub fn add_deferred_end_modal(&self, win_handle: u64, code: u64) {
        self.deferred_end_modal.borrow_mut().insert(win_handle, code);
    }

    /// Runs a modal loop for `win`; the modal dialog entry point passes the framework.
    /// Each turn pumps the platform event queue, then handles every pending event. Private events (type 0x8000, see [`crate::platform::PRIVATE_EVENT_TYPE`]) are read by the loop itself: code 0x700 is `EndModal`, which for `win` ends the peek loop and gives the result, and for another window becomes a deferred `EndModal`; other codes are dropped. Everything else is dispatched to the framework's event handler.
    /// Then the framework's idle hook runs when there is a framework, and only then is the loop condition checked: the turn that receives the `EndModal` still idles.
    /// The pump is the framework's ([`Framework::pump_events`]), the same one `Run` uses. The platform pump ([`crate::platform::install_event_pump`]) hands private events to the innermost modal loop only when this loop is the one pumping; `Run`'s dispatch drops them, since its handler does not know the private type.
    /// Without a framework the loop pumps the canvas directly and does not idle.
    /// Without a canvas there is no event queue to deliver the `EndModal`, so the loop returns `default_result` at once instead of spinning forever.
    pub fn modal_message_loop(&self, win: &WinRef, default_result: u64) -> u64 {
        let Some(canvas) = self.canvas.borrow().clone() else {
            return default_result;
        };
        let fw = self.framework();
        self.modal_loops.borrow_mut().push(ModalFrame { win: win.win().handle(), pump_depth: 0, result: None });
        let result = loop {
            // The frame is read by the private events of the pump one level
            // down (this call's own peek loop), not by a pump nested in a
            // handler it dispatches.
            if let Some(f) = self.modal_loops.borrow_mut().last_mut() {
                f.pump_depth = canvas.pump_depth() + 1;
            }
            match fw.as_ref() {
                Some(fw) => {
                    // The modal loop ignores IsSystemLocked (Run's pump result).
                    fw.pump_events();
                }
                None => canvas.pump_turn(),
            }
            let ended = self.modal_loops.borrow_mut().last_mut().and_then(|f| f.result.take());
            if let Some(f) = self.modal_loops.borrow_mut().last_mut() {
                f.pump_depth = 0;
            }
            if let Some(fw) = fw.as_ref() {
                fw.on_idle();
            }
            if let Some(r) = ended {
                break r;
            }
        };
        self.modal_loops.borrow_mut().pop();
        result
    }

    /// A private event (type 0x8000) read by the peek loop of the platform
    /// pump at `pump_depth`. Inside the innermost modal loop's own peek loop
    /// it is the loop's (see [`Self::modal_message_loop`]); returns true when
    /// it ends that peek loop. Anywhere else it is what `SDLHandleEvent` does
    /// with it: nothing.
    pub fn on_private_event(&self, code: u32, win: u64, result: u64, pump_depth: u32) -> bool {
        let mut loops = self.modal_loops.borrow_mut();
        let Some(top) = loops.last_mut() else { return false };
        if top.pump_depth != pump_depth || top.result.is_some() {
            return false;
        }
        if code != WIN32_END_MODAL {
            return false;
        }
        if win == top.win {
            top.result = Some(result);
            return true;
        }
        drop(loops);
        self.add_deferred_end_modal(win, result);
        false
    }

    /// The canvas message target.
    pub fn on_canvas_event(&self, kind: u32) {
        match kind {
            canvas_kind::INIT | canvas_kind::RESIZED | canvas_kind::RESTORED => {
                let canvas = self.canvas.borrow().clone();
                if let (Some(c), Some(main)) = (canvas, self.get_main_window()) {
                    let r: Rect = c.canvas_rect();
                    main.set_area(0, 0, r.right - r.left, r.bottom - r.top);
                }
            }
            canvas_kind::ACTIVATE | canvas_kind::DEACTIVATE => {
                if kind == canvas_kind::DEACTIVATE {
                    self.set_capture(None);
                }
                self.post_message_to_target(
                    None,
                    Message::new(msg::ACTIVATE_APP, u64::from(kind == canvas_kind::ACTIVATE), 0, 0),
                );
            }
            canvas_kind::PAINT => {
                self.plot();
            }
            _ => {}
        }
    }
}

/// Win32 code of `EndModal` (`WM_USER`, 0x700) in the private event.
pub const WIN32_END_MODAL: u32 = 1792;

/// One running `ModalMessageLoop`.
struct ModalFrame {
    /// `a2`: the modal window.
    win: u64,
    /// The pump depth of this loop's own peek loop while it pumps, else 0.
    pump_depth: u32,
    /// `a4` once the `EndModal` for `win` was read (`v5` cleared).
    result: Option<u64>,
}

/// The manager as the framework's system service, registered with the identifiers set at construction (-1541979042, 1250000, 5000001). The game's startup adds it as a system service, and its Init adds it to the tick list.
impl Service for WindowManager {
    fn service_id(&self) -> u32 {
        self.rd(|s| s.rz_service_id)
    }
    fn set_service_id(&self, id: u32) {
        self.upd(|s| s.rz_service_id = id);
    }
    fn service_priority(&self) -> i32 {
        ids::PRIORITY_GZWIN_MGR
    }
    /// Tick priority reported to the framework for this service.
    fn service_tick_priority(&self) -> i32 {
        ids::TICK_PRIORITY_GZWIN_MGR
    }
    fn is_service_running(&self) -> bool {
        self.rd(|s| s.rz_service_running)
    }
    fn set_service_running(&self, running: bool) {
        self.upd(|s| s.rz_service_running = running);
    }
    fn init(&self) -> bool {
        WindowManager::init(self)
    }
    fn shutdown(&self) -> bool {
        WindowManager::shutdown(self)
    }
    fn on_tick(&self, n: u32) -> bool {
        WindowManager::on_tick(self, n)
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

/// Maps a message type to its Win32-style message id; used when posting messages.
pub fn win32_message(msg_type: u32) -> u32 {
    match msg_type {
        msg::MOUSE_MOVE => 512,
        msg::KEY_DOWN => 256,
        msg::ACTIVATE_APP => 28,
        msg::END_MODAL => 1792,
        msg::MOUSE_DOWN_R => 516,
        msg::MOUSE_UP_R => 517,
        msg::KEY_UP => 257,
        msg::MOUSE_DOWN_L => 513,
        msg::MOUSE_UP_L => 514,
        msg::MOUSE_WHEEL => 522,
        _ => 0,
    }
}

/// Creates the window manager the way Win32COMDirector does (CLSID
/// -2078849976), installs it as `WM()` and runs Init.
pub fn install() -> Rc<WindowManager> {
    let m = WindowManager::new();
    services::set_wm(Some(m.clone()));
    m.init();
    m
}

/// `new Window` for code that wants a bare window.
pub fn new_window() -> Rc<Window> {
    new_gzwin()
}

/// Object of the window manager. The interface lookup: 1444 → WinMgrInterface, then the
/// SystemService ones (SystemServiceInterface, 1). AddRef/Release: SystemService's, no
/// last-release action (the `Rc` is the count).
impl framework::Object for WindowManager {
    framework::interfaces! { WindowManager {
        dyn WinMgrInterface,
        // Answers the system-service interface id with no typed face: service slots are `av_base::Service`, which has no interface id type of its own.
        id crate::ids::IID_IGZSYSTEMSERVICE => |_o| None::<framework::DynObj>,
        dyn framework::Object,
    } }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinMgrState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinMgrState::new();
        assert_eq!(s.inited, false);
        assert_eq!(s.rz_service_running, false);
        assert_eq!(s.last_mouse_flags, 0);
        assert_eq!(s.plot_enabled, true);
        assert_eq!(s.plot_active, false);
        assert_eq!(s.busy, 0);
        assert_eq!(s.next_instance_id, 1);
        assert_eq!(s.modal_nest_count, 0);
        assert_eq!(s.posted_budget, 0);
        assert_eq!(s.destroy_reentrancy, 0);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinMgrState::new());
        {
            let v = cell.borrow().inited.clone();
            cell.borrow_mut().inited = v;
        }
        {
            let v = cell.borrow().rz_service_id.clone();
            cell.borrow_mut().rz_service_id = v;
        }
        {
            let v = cell.borrow().rz_service_running.clone();
            cell.borrow_mut().rz_service_running = v;
        }
        {
            let v = cell.borrow().last_cursor.clone();
            cell.borrow_mut().last_cursor = v;
        }
        {
            let v = cell.borrow().last_mouse_flags.clone();
            cell.borrow_mut().last_mouse_flags = v;
        }
        {
            let v = cell.borrow().plot_enabled.clone();
            cell.borrow_mut().plot_enabled = v;
        }
        {
            let v = cell.borrow().plot_active.clone();
            cell.borrow_mut().plot_active = v;
        }
        {
            let v = cell.borrow().busy.clone();
            cell.borrow_mut().busy = v;
        }
        {
            let v = cell.borrow().next_instance_id.clone();
            cell.borrow_mut().next_instance_id = v;
        }
        {
            let v = cell.borrow().modal_nest_count.clone();
            cell.borrow_mut().modal_nest_count = v;
        }
        {
            let v = cell.borrow().posted_budget.clone();
            cell.borrow_mut().posted_budget = v;
        }
        {
            let v = cell.borrow().destroy_reentrancy.clone();
            cell.borrow_mut().destroy_reentrancy = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
