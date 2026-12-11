//! The canvas: the game window, rebuilt on winit.
//! It owns nothing the rest of the module reads directly; the graphic system reaches it through [`CanvasInterface`] (paint requests and the last cursor position) and [`PlatformDisplay`] (the display queries).
//! Canvas messages (init, shutdown, paint, activation, ...) are delivered to listeners instead of the message server, which the framework crate does not have in a shareable form yet.
//! # Input
//! Mouse and key messages are produced by the `Window` crate (`av_win::winit_input`), which hands the window manager the messages' contents directly. That translation covers the scancode-to-VK mapping, modifiers, command-click as the right button, wheel scaling, coordinate clamping, and the keypad and Delete special cases. The canvas keeps only its own side of input:
//! * the input generation counters ([`WindowCanvas::set_input_generation_enabled`]), which the input handlers test before generating anything;
//! * [`WindowCanvas::do_message`], the canvas as a target of mouse messages: it is registered for them only while mouse input generation is off, and records the position of every mouse-move message it gets as LastCursorPositionX/Y, which cursor emulation draws at. Whoever delivers mouse messages hands them to the canvas while [`WindowCanvas::is_mouse_message_target`] is true;
//! * the window-level events: activation, resizing (the area), paint requests and the mouse position used by cursor queries ([`WindowCanvas::handle_window_event`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use framework::math::Rect;
use winit::event::WindowEvent;
use winit::window::Window;

use framework::message::Message2;

use framework::cast::*;

use crate::simgl::canvas_message::{MSG_TYPE_MOUSE, MouseMessageInterface};
use crate::simgl::graphic_system::{CanvasInterface, PlatformDisplay};

/// CanvasW32 ctor: SystemService(-1555690005, 1249999).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const SERVICE_GZCANVAS: u32 = -1555690005i32 as u32;
pub const PRIORITY_GZCANVAS: i32 = 1249999;
/// Interface queries this canvas answers.
pub const IID_IGZCANVAS: u32 = 1722947489;
pub const IID_GZCANVAS_B: u32 = 3831732187;
pub const IID_GZCANVAS_MESSAGES: u32 = 986161680;

/// Canvas message types: 0 (canvas initialised), 1 (shut down) and 7 (restored) are what the graphic system reacts to; 4 is the paint request the window manager draws on.
pub mod canvas_msg {
    pub const INIT: u32 = 0;
    pub const SHUTDOWN: u32 = 1;
    /// `OnActivate` posts `(active == 0) | 2`: 2 activated, 3 deactivated.
    pub const ACTIVATE: u32 = 2;
    pub const DEACTIVATE: u32 = 3;
    pub const PAINT: u32 = 4;
    pub const UNINITIALIZE: u32 = 6;
    pub const RESTORE: u32 = 7;
    /// `init_windows32_window(true)` once the window is set up for the
    /// display mode (before Init's 0 and Restore's 7).
    pub const WINDOW_CREATED: u32 = 8;
    /// `init_windows32_window(false)` when the window is let go (after
    /// Shutdown's 1 and Uninitialize's 6).
    pub const WINDOW_RELEASED: u32 = 9;
}

/// Event type of a mouse-move mouse message; [`WindowCanvas::do_message`] looks for it.
pub const MOUSE_EVENT_MOVE: i32 = 13;

/// `GetInputGenerationEnabled` / `SetInputGenerationEnabled` kinds.
pub mod input_kind {
    /// Keyboard messages (counter at 0x8C).
    pub const KEYS: u32 = 1;
    /// Mouse messages (counter at 0x90).
    pub const MOUSE: u32 = 2;
}

/// `MacDisplay::Initialize` keeps these four sizes in the mode list even if
/// the display does not report them (`InitDisplayInfo()::kScreenSizes`).
pub const K_SCREEN_SIZES: [(u32, u32); 4] = [(800, 600), (1024, 768), (1280, 1024), (1600, 1200)];

/// A display mode: width, height and colour depth.
type ScreenMode = (u32, u32, u32);

/// The resolution lists of `MacDisplay::Initialize`, built from the modes of
/// a display: 32-bit modes of at least 800×600 that fit the display, plus
/// [`K_SCREEN_SIZES`], sorted largest first (`MacResItem::byResolution`:
/// a before b when a.w >= b.w and a.h >= b.h); the native list keeps the
/// ones with the aspect ratio of the first, within 0.01.
pub fn mac_resolution_lists(modes: &[ScreenMode], display: (u32, u32)) -> (Vec<ScreenMode>, Vec<(u32, u32)>) {
    let mut res: Vec<ScreenMode> = Vec::new();
    for &(w, h, d) in modes {
        if w <= display.0 && h <= display.1 && w >= 800 && h >= 600 && d >= 32 && !res.contains(&(w, h, 32)) {
            res.push((w, h, 32));
        }
    }
    res.sort_by(|a, b| {
        let a_first = a.0 >= b.0 && a.1 >= b.1;
        let b_first = b.0 >= a.0 && b.1 >= a.1;
        match (a_first, b_first) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });
    for &(w, h) in &K_SCREEN_SIZES {
        if !res.contains(&(w, h, 32)) {
            res.push((w, h, 32));
        }
    }
    let mut native = Vec::new();
    if let Some(&(w0, h0, _)) = res.iter().find(|r| r.2 == 32) {
        let ratio = f64::from(w0) / f64::from(h0);
        for &(w, h, d) in &res {
            if d == 32 && ((f64::from(w) / f64::from(h)) - ratio).abs() < 0.009999999776482582 {
                native.push((w, h));
            }
        }
    }
    (res, native)
}

/// A canvas listener: what the graphic system's cCanvasMessageTarget and
/// the window manager subscribe to.
pub trait CanvasListener {
    fn on_canvas_message(&self, msg_type: u32);
}

/// CanvasW32 on winit.
pub struct WindowCanvas {
    window: RefCell<Option<Arc<Window>>>,
    initialized: Cell<bool>,
    area: Cell<Rect>,
    /// f60/f64: LastCursorPositionX/Y.
    last_cursor: Cell<(i32, i32)>,
    /// f8c: keyboard input generation disabled count.
    keys_disabled: Cell<i32>,
    /// f90: mouse input generation disabled count.
    mouse_disabled: Cell<i32>,
    /// The canvas's message target (f20) is registered for mouse messages.
    mouse_target: Cell<bool>,
    /// `SDL_GetMouseState`'s position (what `GetCursorPosition` returns).
    mouse: Cell<(i32, i32)>,
    listeners: RefCell<Vec<Rc<dyn CanvasListener>>>,
    /// Usable display area minus the window frame, as `MacMain` hands it to
    /// `NCT_SetWindowBorderSizes` (9999 × 9999 in fullscreen).
    window_max: Cell<(i32, i32)>,
}

impl WindowCanvas {
    pub fn new() -> Rc<WindowCanvas> {
        Rc::new(WindowCanvas {
            window: RefCell::new(None),
            initialized: Cell::new(false),
            area: Cell::new(Rect::new(0, 0, 0, 0)),
            last_cursor: Cell::new((0, 0)),
            keys_disabled: Cell::new(0),
            mouse_disabled: Cell::new(0),
            mouse_target: Cell::new(false),
            mouse: Cell::new((0, 0)),
            listeners: RefCell::new(Vec::new()),
            window_max: Cell::new((9999, 9999)),
        })
    }

    /// Subscribes a target to the canvas messages.
    pub fn add_listener(&self, l: Rc<dyn CanvasListener>) {
        self.listeners.borrow_mut().push(l);
    }

    /// Unsubscribes a target added with [`WindowCanvas::add_listener`].
    pub fn remove_listener(&self, l: &Rc<dyn CanvasListener>) {
        self.listeners.borrow_mut().retain(|x| !Rc::ptr_eq(x, l));
    }

    /// How many targets the canvas messages go to.
    pub fn listener_count(&self) -> usize {
        self.listeners.borrow().len()
    }

    fn post(&self, msg_type: u32) {
        let ls: Vec<_> = self.listeners.borrow().clone();
        for l in ls {
            l.on_canvas_message(msg_type);
        }
    }

    /// Takes the window the app created (the Mac creates it in `MacMain` and
    /// the canvas wraps it): records the client area and the window limits.
    pub fn attach_window(&self, window: Arc<Window>, full_screen: bool) {
        let size = window.inner_size();
        self.area.set(Rect::new(0, 0, size.width.cast_signed(), size.height.cast_signed()));
        if full_screen {
            self.window_max.set((9999, 9999));
        } else if let Some(m) = window.current_monitor() {
            // MacMain: usable bounds minus the frame, with 32 extra pixels
            // for the title bar.
            let s = m.size();
            self.window_max.set((s.width.cast_signed(), s.height.cast_signed() - 32));
        }
        *self.window.borrow_mut() = Some(window);
    }

    /// Announces that the canvas is up: message 8 is posted once the window is set up, then 0, on which the graphic system runs its canvas-init handler.
    /// Kept separate from `attach_window` so the graphic system can init between the two, since the display can be queried before the canvas exists.
    pub fn post_init(&self) {
        self.initialized.set(true);
        self.post(canvas_msg::WINDOW_CREATED);
        self.post(canvas_msg::INIT);
    }

    pub fn window(&self) -> Option<Arc<Window>> {
        self.window.borrow().clone()
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }

    pub fn get_area(&self) -> Rect {
        self.area.get()
    }

    /// Feeds a winit window event, for what the canvas itself keeps:
    /// cursor moves update the SDL mouse position (`GetCursorPosition`; the
    /// canvas's `LastCursorPosition` comes from mouse messages, see
    /// [`WindowCanvas::do_message`]), focus changes run `OnActivate`, resizes set
    /// the area (`SetArea`) and redraw requests a paint (`OnPaint`). Keyboard
    /// and mouse messages are generated by the `Window` crate's winit adapter.
    pub fn handle_window_event(&self, event: &WindowEvent) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse.set((position.x.trunc_sat::<i32>(), position.y.trunc_sat::<i32>()));
            }
            WindowEvent::Focused(active) => self.on_activate(*active),
            WindowEvent::Resized(size) => {
                self.area.set(Rect::new(0, 0, size.width.cast_signed(), size.height.cast_signed()));
            }
            WindowEvent::RedrawRequested => self.force_full_system_redraw(),
            _ => {}
        }
    }

    /// `OnActivate`: canvas message `(active == 0) | 2`.
    pub fn on_activate(&self, active: bool) {
        self.post(u32::from(!active) | canvas_msg::ACTIVATE);
    }

    /// `GetInputGenerationEnabled`: kind 1 (keys) or 2 (mouse) is enabled
    /// while its disable count is 0; any other kind answers false.
    pub fn get_input_generation_enabled(&self, kind: u32) -> bool {
        match kind {
            input_kind::KEYS => self.keys_disabled.get() == 0,
            input_kind::MOUSE => self.mouse_disabled.get() == 0,
            _ => false,
        }
    }

    /// SetInputGenerationEnabled(kinds, enable): bit 0 counts keyboard,
    /// bit 1 mouse disables. Enabling only decrements a positive count.
    /// When the mouse count goes from 0 to 1 the canvas adds its message
    /// target for mouse messages (`AddNotification`, type 0xFA0C6390); when
    /// it comes back to 0, it removes it (`RemoveNotification`).
    pub fn set_input_generation_enabled(&self, kinds: u32, enable: bool) {
        if enable {
            if kinds & input_kind::KEYS != 0 && self.keys_disabled.get() > 0 {
                self.keys_disabled.set(self.keys_disabled.get() - 1);
            }
            if kinds & input_kind::MOUSE == 0 || self.mouse_disabled.get() <= 0 {
                return;
            }
            let n = self.mouse_disabled.get() - 1;
            self.mouse_disabled.set(n);
            if n == 0 {
                self.mouse_target.set(false);
            }
        } else {
            if kinds & input_kind::KEYS != 0 {
                self.keys_disabled.set(self.keys_disabled.get() + 1);
            }
            if kinds & input_kind::MOUSE == 0 {
                return;
            }
            let n = self.mouse_disabled.get();
            self.mouse_disabled.set(n + 1);
            if n == 0 {
                self.mouse_target.set(true);
            }
        }
    }

    /// Whether the canvas's message target is registered for mouse
    /// messages (only while mouse input generation is disabled).
    pub fn is_mouse_message_target(&self) -> bool {
        self.mouse_target.get()
    }

    /// Handles a mouse message: the message is queried for the mouse-message interface, and for event type 13 (move) it sets LastCursorPositionX/Y to the message's position.
    /// The `Rc` handle dropped at the end releases the reference. Always handled.
    pub fn do_message(&self, msg: &std::rc::Rc<dyn Message2>) -> bool {
        if msg.get_type() != MSG_TYPE_MOUSE {
            return true;
        }
        if let Some(mouse) = framework::concrete_slot::role_of::<dyn MouseMessageInterface, _>(msg)
            && mouse.event_type() == MOUSE_EVENT_MOVE
        {
            self.last_cursor.set(mouse.position());
        }
        true
    }

    /// Shutdown: announces the canvas going away (1, then 9 from
    /// `init_windows32_window`).
    pub fn shutdown(&self) {
        if self.initialized.get() {
            self.post(canvas_msg::SHUTDOWN);
            self.post(canvas_msg::WINDOW_RELEASED);
            self.initialized.set(false);
        }
        *self.window.borrow_mut() = None;
    }
}

impl framework::Object for WindowCanvas {
    // Answers the canvas and unknown interfaces.
    // The system-service interface is hosted by the app (`avenue::app::services`), not by the canvas, so it is not answered here.
    framework::interfaces! { WindowCanvas {
        dyn CanvasInterface,
        dyn framework::Object,
    } }
}

impl CanvasInterface for WindowCanvas {
    fn uninitialize(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.post(canvas_msg::UNINITIALIZE);
        self.post(canvas_msg::WINDOW_RELEASED);
        self.initialized.set(false);
        true
    }
    fn restore(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if self.window.borrow().is_none() {
            return false;
        }
        self.initialized.set(true);
        self.post(canvas_msg::WINDOW_CREATED);
        self.post(canvas_msg::RESTORE);
        true
    }
    /// `OnPaint`: posts the paint message.
    fn force_full_system_redraw(&self) {
        self.post(canvas_msg::PAINT);
    }
    fn last_cursor_position_x(&self) -> i32 {
        self.last_cursor.get().0
    }
    fn last_cursor_position_y(&self) -> i32 {
        self.last_cursor.get().1
    }
    fn add_listener(&self, listener: Rc<dyn CanvasListener>) {
        WindowCanvas::add_listener(self, listener);
    }
    fn remove_listener(&self, listener: &Rc<dyn CanvasListener>) {
        WindowCanvas::remove_listener(self, listener);
    }
}

impl PlatformDisplay for WindowCanvas {
    fn current_mode(&self) -> (u32, u32, u32) {
        match self.window.borrow().as_ref() {
            Some(w) => {
                let s = w.inner_size();
                (s.width, s.height, 32)
            }
            None => (0, 0, 32),
        }
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        self.window_max.get()
    }
    fn nth_native_resolution(&self, n: usize) -> (u32, u32) {
        let Some(w) = self.window.borrow().clone() else { return (1024, 768) };
        let Some(m) = w.current_monitor() else { return (1024, 768) };
        let modes: Vec<(u32, u32, u32)> =
            m.video_modes().map(|v| (v.size().width, v.size().height, u32::from(v.bit_depth()))).collect();
        let (_, native) = mac_resolution_lists(&modes, (m.size().width, m.size().height));
        native.get(n).copied().or_else(|| native.first().copied()).unwrap_or((1024, 768))
    }
    fn cursor_position(&self) -> (i32, i32) {
        self.mouse.get()
    }
}

#[cfg(test)]
mod tests;
