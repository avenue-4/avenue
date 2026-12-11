//! The framework-side pieces `Window` depends on that the framework crate does not have yet: the keyboard, the callback timer, the v1 message server (which carries the message type) and the cursor manager.
//! They live here, not in `framework`, so this module does not collide with the agents working on other crates; they are small and can move later.
//! Where this differs, the cause is the platform swap:
//! Callbacks run on the main thread rather than on SDL's timer thread (`SDL_AddTimer`). Timers are polled ([`poll_timers`], called by the window manager's tick and by the modal loop), so a callback runs at the first poll after it is due. Every `Window` callback only posts a message or flips state read on the next tick, so the observable order is the same.
//! Two clocks: the fade code reads `clock()` (process CPU time; [`clock_ms`], through `framework::time::Time`, which is `clock() / 1000`), while timers run on SDL's wall clock (`SDL_AddTimer`, `SDL_GetTicks`; [`ticks_ms`]).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

use crate::message::Message;

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

thread_local! {
    static CLOCK: RefCell<Option<Rc<dyn Fn() -> u32>>> = const { RefCell::new(None) };
}

/// `clock()` in milliseconds: process CPU time, what the fade code reads (`clock() * 1000 / CLOCKS_PER_SEC`) and what the callback timer's current-time query returns.
pub fn clock_ms() -> u32 {
    let custom = CLOCK.try_with(|c| c.borrow().clone()).ok().flatten();
    match custom {
        Some(f) => f(),
        None => framework::time::Time::get_millisecond_system_time(),
    }
}

/// `SDL_GetTicks`: milliseconds of the platform clock since SDL's start (`framework::clock`: the real mach clock, or the virtual one in the test kernel). Timers fire on it (`SDL_AddTimer` callbacks, and the stopwatch Start/Stop read `SDL_GetTicks`). Tests replace it together with [`clock_ms`] through [`set_clock`].
pub fn ticks_ms() -> u32 {
    let custom = CLOCK.try_with(|c| c.borrow().clone()).ok().flatten();
    match custom {
        Some(f) => f(),
        None => framework::clock::sdl_get_ticks(),
    }
}

/// Replaces the clock (tests drive time by hand).
pub fn set_clock(f: Option<Rc<dyn Fn() -> u32>>) {
    let _ = CLOCK.try_with(|c| *c.borrow_mut() = f);
}

/// `Keyboard`: a 256-entry key-down table and the list of keys in
/// the order they went down.
pub struct Keyboard {
    /// The key-down table and the order the keys went down in.
    st: RefCell<KeyboardState>,
    /// The platform's `GetAsyncKeyState` / `GetKeyState` (here `winit_input::MacKeyState`).
    key_state: RefCell<Option<Rc<dyn KeyStateSource>>>,
}

/// Plain-data state of [`Keyboard`]: the key-down table and the press order, in one `Send + Sync` value.
struct KeyboardState {
    /// One entry per virtual key.
    down: [bool; 256],
    /// The keys currently down, in the order they went down.
    order: Vec<u32>,
}

impl KeyboardState {
    fn new() -> Self {
        Self { down: [false; 256], order: Vec::new() }
    }
}

/// The Win32 key-state calls `Keyboard` makes, as the platform layer
/// answers them.
pub trait KeyStateSource {
    /// GetAsyncKeyState(vk): bit 15 = down now.
    fn get_async_key_state(&self, vk: u32) -> u16;
    /// GetKeyState(vk): bit 15 = down, bit 0 = toggled.
    fn get_key_state(&self, vk: u32) -> u16;
}

impl Default for Keyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Keyboard {
    pub fn new() -> Self {
        Self { st: RefCell::new(KeyboardState::new()), key_state: RefCell::new(None) }
    }

    /// IsKeyDown(unsigned int): the table entry.
    pub fn is_key_down(&self, key: u32) -> bool {
        self.st.borrow().down.get(key as usize).copied().unwrap_or(false)
    }

    /// IsKeyDown(key, modifiers): down and `GetCurrentModifierState()` == modifiers.
    pub fn is_key_down_with(&self, key: u32, modifiers: u32) -> bool {
        self.is_key_down(key) && self.get_current_modifier_state() == modifiers
    }

    /// `IsKeyDownNow`: GetAsyncKeyState(key) & 0x8000. Without a platform
    /// source (tests) the message-driven table answers.
    pub fn is_key_down_now(&self, key: u32) -> bool {
        match self.key_state.borrow().as_ref() {
            Some(k) => k.get_async_key_state(key) & 0x8000 != 0,
            None => self.is_key_down(key),
        }
    }

    /// `is_toggle_key_set`: GetKeyState(key) & 1 (on the Mac only caps
    /// lock, 20, and num lock, 144, ever report a toggle).
    pub fn is_toggle_key_set(&self, key: u32) -> bool {
        match self.key_state.borrow().as_ref() {
            Some(k) => k.get_key_state(key) & 1 != 0,
            None => false,
        }
    }

    pub fn set_key_state_source(&self, k: Option<Rc<dyn KeyStateSource>>) {
        *self.key_state.borrow_mut() = k;
    }

    /// `ProcessKeyDown`: ignored when already down, else mark and `push_back`.
    pub fn process_key_down(&self, key: u32) {
        let k = (key & 0xFF) as usize;
        if key > 0xFF {
            return;
        }
        let mut st = self.st.borrow_mut();
        if st.down[k] {
            return;
        }
        st.down[k] = true;
        st.order.push(key);
    }

    /// `ProcessKeyUp`: ignored when not down, else clear and `list::remove`.
    pub fn process_key_up(&self, key: u32) {
        if key > 0xFF {
            return;
        }
        let mut st = self.st.borrow_mut();
        if !st.down[key as usize] {
            return;
        }
        st.down[key as usize] = false;
        st.order.retain(|&k| k != key);
    }

    /// `ClearKeyboard`
    pub fn clear_keyboard(&self) {
        *self.st.borrow_mut() = KeyboardState::new();
    }

    /// `CharIsModifier`: `key - 16 < 3` (Shift, Control, Menu).
    pub fn char_is_modifier(key: u32) -> bool {
        key.wrapping_sub(16) < 3
    }

    /// `GetCurrentModifierState`: Shift → 1, Control → 2, Menu → 4.
    pub fn get_current_modifier_state(&self) -> u32 {
        let mut s = 0;
        if self.is_key_down(16) {
            s |= 1;
        }
        if self.is_key_down(17) {
            s += 2;
        }
        if self.is_key_down(18) {
            s |= 4;
        }
        s
    }

    /// The keys currently down, in the order they went down.
    pub fn keys_down(&self) -> Vec<u32> {
        self.st.borrow().order.clone()
    }
}

// ---------------------------------------------------------------------------
// CallbackTimer
// ---------------------------------------------------------------------------

/// `CallbackTimer`. Field defaults from the ctor: shared-timer flag
/// (`inner`) = 1, resolution = 100 ms, period = 1000 ms.
///
/// Callbacks are `FnMut()` closures (the original stores a
/// `void (*)(void*)` plus the `void*`); they run from [`poll_timers`].
pub struct CallbackTimer {
    inner: Rc<TimerInner>,
}

/// A timer callback shared between the timer and its owner.
type TimerCallback = Rc<RefCell<dyn FnMut()>>;

struct TimerInner {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<TimerState>,
    callback: RefCell<Option<TimerCallback>>,
    /// The Object the Start* calls keep alive while running.
    keep_alive: RefCell<Option<KeepAlive>>,
}

/// Plain-data state of [`TimerInner`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct TimerState {
    shared: bool,
    resolution: u32,
    period: u32,
    running: bool,
    one_shot: bool,
    due: u32,
}

impl TimerState {
    fn new() -> Self {
        Self { shared: true, resolution: 100, period: 1000, running: false, one_shot: false, due: 0 }
    }
}

impl TimerInner {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&TimerState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut TimerState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

/// The timer's start calls keep the object they are given alive (`AddRef`) while the timer runs. A window or window procedure here is not a framework `Object` (its count is the `Rc`), so the object is one of the three kinds the callers hand in.
#[derive(Clone)]
pub enum KeepAlive {
    /// A window (WinTextEdit's caret timer, WinScrollbar2's repeat, the splash screen).
    Win(crate::win::WinRef),
    /// A window procedure (NewsTickerWinProc).
    WinProc(Rc<dyn crate::win::WinProcInterface>),
    /// A COM object (EffectsManager, the query tool).
    Object(Rc<dyn framework::Object>),
}

thread_local! {
    static TIMERS: RefCell<Vec<Weak<TimerInner>>> = const { RefCell::new(Vec::new()) };
}

impl Default for CallbackTimer {
    fn default() -> Self {
        Self::new()
    }
}

impl CallbackTimer {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(TimerInner {
                st: RefCell::new(TimerState::new()),
                callback: RefCell::new(None),
                keep_alive: RefCell::new(None),
            }),
        }
    }

    /// SetCallbackFunction(void (*)(void*), void*)
    pub fn set_callback_function(&self, f: Option<Box<dyn FnMut()>>) {
        *self.inner.callback.borrow_mut() = f.map(|b| {
            let rc: Rc<RefCell<dyn FnMut()>> = Rc::new(RefCell::new(b));
            rc
        });
    }

    /// SetResolution(unsigned int)
    pub fn set_resolution(&self, ms: u32) -> bool {
        self.inner.upd_with(ms, |s, v| s.resolution = v);
        true
    }

    pub fn get_resolution(&self) -> u32 {
        self.inner.rd(|s| s.resolution)
    }

    /// `set_period(ms)`: a running timer is restarted with the new period (`stop()`, then started again with a null object) and keeps its keep-alive object, so the next callback is `ms` after this call.
    pub fn set_period(&self, ms: u32) -> bool {
        let i = &self.inner;
        let keep = i.keep_alive.borrow().clone();
        i.upd_with(ms, |s, v| s.period = v);
        if i.rd(|s| s.running) {
            let one_shot = i.rd(|s| s.one_shot);
            self.stop();
            if one_shot {
                self.start_one_shot(0, None);
            } else {
                self.start_periodic(0, None);
            }
            if keep.is_some() {
                *i.keep_alive.borrow_mut() = keep;
            }
        }
        true
    }

    pub fn get_period(&self) -> u32 {
        self.inner.rd(|s| s.period)
    }

    pub fn enable_shared_timer_use(&self, on: bool) {
        self.inner.upd_with(on, |s, v| s.shared = v);
    }

    /// StartPeriodic(period, Object* keepAlive): fails when already
    /// running or when no callback is set; period 0 keeps the current one.
    pub fn start_periodic(&self, period: u32, keep_alive: Option<KeepAlive>) -> bool {
        self.start(period, keep_alive, false)
    }

    /// StartOneShot(period, Object*)
    pub fn start_one_shot(&self, period: u32, keep_alive: Option<KeepAlive>) -> bool {
        self.start(period, keep_alive, true)
    }

    fn start(&self, period: u32, keep_alive: Option<KeepAlive>, one_shot: bool) -> bool {
        let i = &self.inner;
        if i.rd(|s| s.running) || i.callback.borrow().is_none() {
            return false;
        }
        if period != 0 {
            i.upd_with(period, |s, v| s.period = v);
        }
        if keep_alive.is_some() {
            *i.keep_alive.borrow_mut() = keep_alive;
        }
        i.upd_with(true, |s, v| s.running = v);
        i.upd_with(one_shot, |s, v| s.one_shot = v);
        i.upd_with(ticks_ms().wrapping_add(i.rd(|s| s.period)), |s, v| s.due = v);
        let _ = TIMERS.try_with(|t| {
            let mut t = t.borrow_mut();
            t.retain(|w| w.strong_count() > 0);
            if !t.iter().any(|w| std::ptr::eq(w.as_ptr(), Rc::as_ptr(i))) {
                t.push(Rc::downgrade(i));
            }
        });
        true
    }

    /// `stop()`: always returns true.
    pub fn stop(&self) -> bool {
        let i = &self.inner;
        i.upd_with(false, |s, v| s.running = v);
        i.upd_with(false, |s, v| s.one_shot = v);
        *i.keep_alive.borrow_mut() = None;
        true
    }

    pub fn is_running(&self) -> bool {
        self.inner.rd(|s| s.running)
    }
}

impl Drop for CallbackTimer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs every due timer callback (InternalCallbackFunction): one-shot timers
/// stop before their callback; periodic ones are re-armed one period later.
pub fn poll_timers() {
    let now = ticks_ms();
    let timers: Vec<Rc<TimerInner>> = TIMERS
        .try_with(|t| {
            let mut t = t.borrow_mut();
            t.retain(|w| w.strong_count() > 0);
            t.iter().filter_map(std::rc::Weak::upgrade).collect()
        })
        .unwrap_or_default();
    for i in timers {
        if !i.rd(|s| s.running) || (now.wrapping_sub(i.rd(|s| s.due)).cast_signed()) < 0 {
            continue;
        }
        let keep = i.keep_alive.borrow().clone();
        if i.rd(|s| s.one_shot) {
            i.upd_with(false, |s, v| s.running = v);
            i.upd_with(false, |s, v| s.one_shot = v);
            *i.keep_alive.borrow_mut() = None;
        } else {
            i.upd_with(now.wrapping_add(i.rd(|s| s.period).max(1)), |s, v| s.due = v);
        }
        let cb = i.callback.borrow().clone();
        if let Some(cb) = cb
            && let Ok(mut f) = cb.try_borrow_mut()
        {
            f();
        }
        drop(keep);
    }
}

// ---------------------------------------------------------------------------
// MessageServer (v1, MS(): service 1678128007)
// ---------------------------------------------------------------------------

/// MessageTarget: receives Message from the v1 message server.
pub trait MessageTarget {
    fn do_message(&self, msg: &mut Message) -> bool;
    /// Exists only in Avenue, read-only: the Rust type behind this target, for the registry census
    /// of crates/av-test/src/census.rs (sc4kit registry-census). Never overridden.
    fn census_type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
}
framework::interface_id!(dyn MessageTarget = crate::controls::ime::IID_IGZMESSAGETARGET);

/// One message type with its live targets, in list order.
pub type NotificationCensus = (u32, Vec<Rc<dyn MessageTarget>>);

/// The v1 message server `Window` uses for the modal begin/end broadcast, the
/// key accelerators and the tooltip manager: synchronous `MessageSend` to the
/// targets registered for the type, `MessagePost` queued for the next tick.
#[derive(Default)]
pub struct MessageServer {
    targets: RefCell<BTreeMap<u32, Vec<Weak<dyn MessageTarget>>>>,
    queue: RefCell<VecDeque<Message>>,
}

impl MessageServer {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// Exists only in Avenue, read-only: (type, live targets in list order), for the registry
    /// census of crates/av-test/src/census.rs (sc4kit registry-census). None while the map is
    /// borrowed.
    pub fn census_notifications(&self) -> Option<Vec<NotificationCensus>> {
        let t = self.targets.try_borrow().ok()?;
        Some(t.iter().map(|(k, v)| (*k, v.iter().filter_map(Weak::upgrade).collect())).collect())
    }

    /// AddNotification(target, type)
    pub fn add_notification(&self, target: &Rc<dyn MessageTarget>, msg_type: u32) -> bool {
        let mut t = self.targets.borrow_mut();
        let list = t.entry(msg_type).or_default();
        if list.iter().any(|w| w.upgrade().is_some_and(|x| Rc::ptr_eq(&x, target))) {
            return false;
        }
        list.push(Rc::downgrade(target));
        true
    }

    /// RemoveNotification(target, type)
    pub fn remove_notification(&self, target: &Rc<dyn MessageTarget>, msg_type: u32) -> bool {
        let mut t = self.targets.borrow_mut();
        if let Some(list) = t.get_mut(&msg_type) {
            let before = list.len();
            list.retain(|w| w.upgrade().is_some_and(|x| !Rc::ptr_eq(&x, target)));
            return list.len() != before;
        }
        false
    }

    /// MessageSend(Message&): every target registered for the type.
    pub fn message_send(&self, msg: &mut Message) -> bool {
        let list: Vec<Rc<dyn MessageTarget>> = self
            .targets
            .borrow()
            .get(&msg.msg_type)
            .map(|l| l.iter().filter_map(std::rc::Weak::upgrade).collect())
            .unwrap_or_default();
        for t in list {
            t.do_message(msg);
        }
        true
    }

    /// MessagePost(Message&)
    pub fn message_post(&self, msg: Message) -> bool {
        self.queue.borrow_mut().push_back(msg);
        true
    }

    /// `OnTick`: delivers the messages posted before this call.
    pub fn on_tick(&self) {
        let n = self.queue.borrow().len();
        for _ in 0..n {
            let m = self.queue.borrow_mut().pop_front();
            match m {
                Some(mut m) => {
                    self.message_send(&mut m);
                }
                None => break,
            }
        }
    }

    pub fn pending(&self) -> usize {
        self.queue.borrow().len()
    }
}

// ---------------------------------------------------------------------------
// CursorManager
// ---------------------------------------------------------------------------

/// CursorInterface: the engine identifies cursors by the ID they were added with.
#[derive(Default)]
pub struct Cursor {
    pub id: u32,
    /// The system cursor handle (0 = none); the platform cursor is `handle - 1` (the system cursor index). The cursor manager's init writes it.
    pub handle: Cell<u32>,
    /// The cursor object stored under the ID (the map's value, `AddRef`'d), e.g. a cursor the app's loader created. This crate sits below the crate that declares `CursorInterface`, so the object is kept as its `Object`; readers ask it for `CursorInterface` (`role::<dyn CursorInterface>()`), the same as the map's `CursorInterface` pointer.
    pub object: Option<Rc<dyn framework::Object>>,
}

impl std::fmt::Debug for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RZCursor")
            .field("id", &self.id)
            .field("handle", &self.handle)
            .field("object", &self.object.is_some())
            .finish()
    }
}

impl Cursor {
    pub fn new(id: u32) -> Self {
        Self { id, handle: Cell::new(0), object: None }
    }
}

/// The platform half of the cursor manager: the Mac functions the cursor manager and cursors call. This crate sits below the crate that ports them (`av_lib::mac_cursor`, `av_lib::sl_cursor::Cursor`), which installs this at boot ([`set_cursor_platform`]). Without one (window tests) the calls do nothing.
pub trait CursorPlatform {
    /// Platform `ShowCursor()`.
    fn show_cursor(&self);
    /// Platform `HideCursor()`.
    fn hide_cursor(&self);
    /// The cursor's own `CursorInterface::SetCursor(bool)` method.
    fn set_cursor(&self, cursor: &Rc<Cursor>, on: bool);
}

thread_local! {
    static CURSOR_PLATFORM: RefCell<Option<Rc<dyn CursorPlatform>>> = const { RefCell::new(None) };
}

/// Installs (or clears) the [`CursorPlatform`].
pub fn set_cursor_platform(p: Option<Rc<dyn CursorPlatform>>) {
    CURSOR_PLATFORM.with(|c| *c.borrow_mut() = p);
}

fn cursor_platform() -> Option<Rc<dyn CursorPlatform>> {
    CURSOR_PLATFORM.try_with(|c| c.borrow().clone()).ok().flatten()
}

/// Plain-data state of [`CursorManager`]: its two flags in one `Send + Sync` value.
#[derive(Default)]
struct CursorMgrState {
    /// Whether Init has run; Shutdown clears it.
    initialized: bool,
    /// Whether the cursor is shown.
    shown: bool,
}

/// Callback notified with the new cursor ID (`None` when the cursor is cleared).
pub type CursorChangeFn = Rc<dyn Fn(Option<u32>)>;

/// Cursor manager methods: Init, Shutdown, `AddCursor`, `RemoveCursor`, GetCursor(id), `GetCursor()`, SetCursor(id), SetCursor(cursor), and so on. The window's cursor update asks GetCursor(1) for the default cursor and SetCursor(cursor).
#[derive(Default)]
pub struct CursorManager {
    /// Plain flags, behind one short-lived borrow.
    st: RefCell<CursorMgrState>,
    cursors: RefCell<BTreeMap<u32, Rc<Cursor>>>,
    current: RefCell<Option<Rc<Cursor>>>,
    /// Notified with the new cursor ID when `SetCursor` changes it (the winit
    /// adapter maps IDs to OS cursors).
    on_change: RefCell<Option<CursorChangeFn>>,
    /// The auto cursor stack, pushed by `PushAutoCursor` and popped by `PopAutoCursor` (back = top).
    auto_cursors: RefCell<Vec<Option<Rc<Cursor>>>>,
}

/// The stock cursors `init` adds, as (cursor ID, system cursor handle), in the order they are added. The first is also made current.
pub const INIT_CURSORS: [(u32, u32); 5] = [(1, 1), (3, 5), (15, 8), (16, 1), (17, 11)];

/// CursorManager (IID -1555281526) is the concrete class in the port (no trait of its own): the
/// face a cursor-manager class registered with COM hands out ([`crate::services::cursor_manager`]).
impl framework::object::InterfaceId for CursorManager {
    const IID: u32 = crate::ids::IID_IGZCURSORMANAGER;
}
framework::role_slot!(CursorManager);

impl CursorManager {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&CursorMgrState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut CursorMgrState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }

    pub fn new() -> Rc<Self> {
        let m = Rc::new(Self::default());
        m.upd_with(true, |s, v| s.shown = v);
        m
    }

    /// `init()`: runs once (guarded by a flag). Adds five new cursors with their system cursor handles ([`INIT_CURSORS`]: 1 the arrow, 3 the I-beam, 15, 16, 17 the pointing hand) and makes the first, the arrow, current, right after adding it.
    /// Unlike the original game, `add_cursor` keeps a cursor already under that ID (callers hold it) rather than replacing it; init then writes the handle into the one kept.
    pub fn init(&self) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        for (i, (id, handle)) in INIT_CURSORS.into_iter().enumerate() {
            let c = self.add_cursor(id);
            c.handle.set(handle);
            if i == 0 {
                self.set_cursor(Some(c));
            }
        }
        self.upd_with(true, |s, v| s.initialized = v);
        true
    }

    /// `shutdown()`: if not initialized, returns true. Otherwise releases the current cursor, `release_all_cursors` (every cursor released and the map emptied), and clears the initialized flag.
    pub fn shutdown(&self) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        *self.current.borrow_mut() = None;
        self.cursors.borrow_mut().clear();
        self.upd_with(false, |s, v| s.initialized = v);
        true
    }

    pub fn add_cursor(&self, id: u32) -> Rc<Cursor> {
        self.cursors.borrow_mut().entry(id).or_insert_with(|| Rc::new(Cursor::new(id))).clone()
    }

    /// `add_cursor_object(id, object)`: `AddRef`s the new cursor (when not null), then releases and erases any cursor already under `id`, and stores a non-null cursor under `id`. Returns true.
    pub fn add_cursor_object(&self, id: u32, object: Option<Rc<dyn framework::Object>>) -> bool {
        let old = self.cursors.borrow_mut().remove(&id);
        drop(old);
        if let Some(object) = object {
            let c = Rc::new(Cursor { id, handle: Cell::new(0), object: Some(object) });
            self.cursors.borrow_mut().insert(id, c);
        }
        true
    }

    pub fn remove_cursor(&self, id: u32) -> bool {
        self.cursors.borrow_mut().remove(&id).is_some()
    }

    /// GetCursor(id)
    pub fn get_cursor(&self, id: u32) -> Option<Rc<Cursor>> {
        self.cursors.borrow().get(&id).cloned()
    }

    /// `GetCursor()`
    pub fn current_cursor(&self) -> Option<Rc<Cursor>> {
        self.current.borrow().clone()
    }

    /// `set_cursor(cursor)`: a different cursor is `AddRef`'d, the old one released and the new one stored as current; then, changed or not, the cursor's own `set_cursor(true)` ([`CursorPlatform`]) is called. Returns true.
    /// A null cursor skips that call, since it would otherwise fail.
    pub fn set_cursor(&self, cursor: Option<Rc<Cursor>>) -> bool {
        let changed = match (&*self.current.borrow(), &cursor) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        *self.current.borrow_mut() = cursor.clone();
        if let (Some(c), Some(p)) = (cursor.as_ref(), cursor_platform()) {
            p.set_cursor(c, true);
        }
        if changed {
            let cb = self.on_change.borrow().clone();
            if let Some(cb) = cb {
                cb(cursor.map(|c| c.id));
            }
        }
        true
    }

    /// `show_cursor()`: forwards to the platform `ShowCursor()`. `shown` is this module's own record of that.
    pub fn show_cursor(&self) {
        self.upd_with(true, |s, v| s.shown = v);
        if let Some(p) = cursor_platform() {
            p.show_cursor();
        }
    }

    /// `hide_cursor()`: forwards to the platform `HideCursor()`.
    pub fn hide_cursor(&self) {
        self.upd_with(false, |s, v| s.shown = v);
        if let Some(p) = cursor_platform() {
            p.hide_cursor();
        }
    }

    pub fn is_shown(&self) -> bool {
        self.rd(|s| s.shown)
    }

    pub fn set_on_change(&self, f: Option<CursorChangeFn>) {
        *self.on_change.borrow_mut() = f;
    }

    /// `set_cursor_id(id)`: looks up the cursor for `id`; if none, returns false. Otherwise that cursor becomes the current one (its `set_cursor(true)` is the `on_change` notification here) and returns true.
    pub fn set_cursor_id(&self, id: u32) -> bool {
        let Some(c) = self.get_cursor(id) else { return false };
        self.set_cursor(Some(c))
    }

    /// `push_auto_cursor(id)`: keeps the current cursor (`AddRef`), then sets cursor `id`; on failure releases it and returns false, else pushes it at the back of the auto-cursor stack and returns true. A null current cursor is kept as `None`.
    pub fn push_auto_cursor(&self, id: u32) -> bool {
        let prev = self.current.borrow().clone();
        if !self.set_cursor_id(id) {
            return false;
        }
        self.auto_cursors.borrow_mut().push(prev);
        true
    }

    /// `pop_auto_cursor()`: if the auto-cursor stack is empty, returns false; otherwise pops the back, sets it as current, releases it and returns true.
    pub fn pop_auto_cursor(&self) -> bool {
        let Some(c) = self.auto_cursors.borrow_mut().pop() else { return false };
        self.set_cursor(c);
        true
    }
}

// ---------------------------------------------------------------------------
// VariantInterface as Window stores it (window params are AddRef'd, shared and
// mutated in place: fade_advance zeroes the duration variant).
// ---------------------------------------------------------------------------

/// A refcounted, mutable VariantValue.
pub type SharedVariant = Rc<RefCell<framework::variant::VariantValue>>;

pub fn variant(v: framework::variant::VariantValue) -> SharedVariant {
    Rc::new(RefCell::new(v))
}

#[cfg(test)]
mod cursor_manager_tests;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn states_are_send_sync() {
        assert_send_sync::<KeyboardState>();
        assert_send_sync::<TimerState>();
        assert_send_sync::<CursorMgrState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let k = KeyboardState::new();
        assert!(k.down.iter().all(|d| !d));
        assert!(k.order.is_empty());
        let t = TimerState::new();
        assert!(t.shared && !t.running && !t.one_shot);
        assert_eq!((t.resolution, t.period, t.due), (100, 1000, 0));
        let c = CursorMgrState::default();
        assert!(!c.initialized && !c.shown);
        assert!(CursorManager::new().rd(|s| s.shown));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let kb = Keyboard::new();
        kb.process_key_down(65);
        kb.process_key_down(66);
        kb.process_key_up(65);
        assert_eq!(kb.keys_down(), vec![66]);
        assert!(kb.is_key_down(66));
        kb.clear_keyboard();
        assert!(kb.keys_down().is_empty());
        let t = CallbackTimer::new();
        t.set_period(250);
        assert_eq!(t.get_period(), 250);
        let m = CursorManager::default();
        m.upd_with(true, |s, v| s.initialized = v);
        assert!(m.rd(|s| s.initialized));
    }
}
