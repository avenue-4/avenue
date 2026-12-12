//! This module connects mods to mouse and keyboard input for the city view, before the game receives them (the
//! `MouseInput` / `Key` hooks, and a registered key binding's `UiAction`), and handles cursor capture on the window.
//! It exists only in Avenue; the original game has no mods, so nothing in the original matches this layer.
//!
//! The window thread turns each winit input event into the game's canvas events (`av_win::winit_input`); the mods run
//! on the game thread. So that a mod can consume an event (`EventAction::Consume`, `Flow::Cancel`: a camera mod
//! taking the middle drag, the wheel or WASD) without the game also acting on it, the window thread wraps the canvas
//! events of one winit event in two private markers ([`MainThreadInput::begin`] / [`MainThreadInput::end`]), the
//! first carrying what the mod sees (the real button, points, deltas, modifiers). The game thread's event pump
//! ([`install_event_pump`]) asks the mods about each marked group and drops the whole group when one consumes it;
//! everything else, and every group with no mod listening, reaches the game unchanged and in order. Unknown private
//! codes are dropped by `WindowManager::on_private_event`, so a marker a modal loop pumps does nothing.
//!
//! A button or key whose press a mod consumed has its release consumed too; one whose press the game saw has its
//! release always reach the game, so neither side is left with a stuck button.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use av_iface::prelude::ctx;
use av_mods::site;
use av_win::WinRef;
use av_win::message::msg;
use av_win::platform::{CanvasEvent, CanvasEventSender, Gesture, WinEventQueue};
use avenue_mod_api::{EventAction, Flow, KeyEvent, MouseAction, MouseButton, MouseInputEvent};
use framework::cast::FloatCast;

/// The private event code of a marker: `MARK | kind | fields` (far from the Win32 codes `WindowManager` reads).
const MARK: u32 = 0x5C4D_0000;
const MARK_MASK: u32 = 0xFFFF_0000;
const KIND_END: u32 = 0;
const KIND_MOUSE: u32 = 1;
const KIND_KEY: u32 = 2;

/// Set by the game thread when a running mod holds the cursor captured on the open city view; read by the window
/// thread ([`MainThreadInput::apply_capture`]).
static CURSOR_CAPTURED: AtomicBool = AtomicBool::new(false);

/// The window's client size in points, as two `f32` ([`pair`]); 0 before the first resize. Written by the window
/// thread, read by [`to_canvas`].
static WINDOW_POINTS: AtomicU64 = AtomicU64::new(0);

/// A window point (a mouse event's `x`, `y`) as the canvas pixel the game's own input gets for it: unchanged while
/// the window's size in points is the canvas size, else scaled from one to the other
/// (`av_win::winit_input::WinitInput`).
fn canvas_of((x, y): (f32, f32), window: (f32, f32), canvas: (i32, i32)) -> (i32, i32) {
    let (mut x, mut y) = (f64::from(x), f64::from(y));
    let (width, height) = (f64::from(window.0), f64::from(window.1));
    let same = (width.round().trunc_sat::<i32>(), height.round().trunc_sat::<i32>()) == canvas;
    if !same && width > 0.0 && height > 0.0 {
        x = x * f64::from(canvas.0) / width;
        y = y * f64::from(canvas.1) / height;
    }
    (x.trunc_sat(), y.trunc_sat())
}

/// [`canvas_of`] for the live window and canvas.
pub(super) fn to_canvas(x: f32, y: f32) -> (i32, i32) {
    let window = unpair(WINDOW_POINTS.load(Ordering::Relaxed));
    let canvas =
        av_win::services::wm().and_then(|wm| wm.get_main_window()).map_or((0, 0), |main| (main.get_w(), main.get_h()));
    if canvas.0 <= 0 || canvas.1 <= 0 {
        return canvas_of((x, y), (0.0, 0.0), canvas);
    }
    canvas_of((x, y), window, canvas)
}

/// What the window thread knows of one input event, packed in a marker's code and data.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Mouse { action: MouseAction, button: Option<MouseButton>, modifiers: u8, x: f32, y: f32, dx: f32, dy: f32 },
    Key { pressed: bool, repeat: bool, modifiers: u8 },
}

fn action_bits(a: MouseAction) -> u32 {
    match a {
        MouseAction::Down => 0,
        MouseAction::Up => 1,
        MouseAction::Move => 2,
        MouseAction::Wheel => 3,
    }
}

fn button_bits(b: Option<MouseButton>) -> u32 {
    match b {
        None => 0,
        Some(MouseButton::Left) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::Middle) => 3,
        Some(MouseButton::X1) => 4,
        Some(MouseButton::X2) => 5,
    }
}

fn button_of(bits: u32) -> Option<MouseButton> {
    match bits {
        1 => Some(MouseButton::Left),
        2 => Some(MouseButton::Right),
        3 => Some(MouseButton::Middle),
        4 => Some(MouseButton::X1),
        5 => Some(MouseButton::X2),
        _ => None,
    }
}

fn pair(a: f32, b: f32) -> u64 {
    u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32)
}

#[allow(clippy::cast_possible_truncation)]
fn unpair(v: u64) -> (f32, f32) {
    (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32))
}

impl Mark {
    /// Code bits: 0-1 kind, 2-3 mouse action, 4-6 button, 7-10 modifiers, 11 key repeat, 12 key pressed.
    fn encode(self) -> CanvasEvent {
        match self {
            Mark::Mouse { action, button, modifiers, x, y, dx, dy } => CanvasEvent::Private {
                code: MARK
                    | KIND_MOUSE
                    | action_bits(action) << 2
                    | button_bits(button) << 4
                    | u32::from(modifiers & 0xF) << 7,
                data1: pair(x, y),
                data2: pair(dx, dy),
            },
            Mark::Key { pressed, repeat, modifiers } => CanvasEvent::Private {
                code: MARK
                    | KIND_KEY
                    | u32::from(modifiers & 0xF) << 7
                    | u32::from(repeat) << 11
                    | u32::from(pressed) << 12,
                data1: 0,
                data2: 0,
            },
        }
    }

    /// `Some(Some(mark))` for a begin marker, `Some(None)` for an end marker, `None` for any other event.
    // The two `Some` levels are the answer: marker or not, and begin or end.
    #[allow(clippy::option_option)]
    fn decode(ev: &CanvasEvent) -> Option<Option<Mark>> {
        let CanvasEvent::Private { code, data1, data2 } = *ev else { return None };
        if code & MARK_MASK != MARK {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let modifiers = ((code >> 7) & 0xF) as u8;
        Some(match code & 3 {
            KIND_MOUSE => {
                let action = match (code >> 2) & 3 {
                    0 => MouseAction::Down,
                    1 => MouseAction::Up,
                    2 => MouseAction::Move,
                    _ => MouseAction::Wheel,
                };
                let ((x, y), (dx, dy)) = (unpair(data1), unpair(data2));
                Some(Mark::Mouse { action, button: button_of((code >> 4) & 7), modifiers, x, y, dx, dy })
            }
            KIND_KEY => Some(Mark::Key { pressed: code & (1 << 12) != 0, repeat: code & (1 << 11) != 0, modifiers }),
            _ => None,
        })
    }
}

fn end_marker() -> CanvasEvent {
    CanvasEvent::Private { code: MARK | KIND_END, data1: 0, data2: 0 }
}

/// The window thread's half: marks the input events while a mod runs, and puts the mods' cursor capture on the
/// window.
#[derive(Debug, Default)]
pub struct MainThreadInput {
    /// The last cursor position, in window points.
    cursor: Option<(f64, f64)>,
    /// Bit 0 shift, bit 1 control, bit 2 alt, bit 3 command (`KeyEvent::modifiers`).
    modifiers: u8,
    /// The capture applied to the window.
    captured: bool,
    /// A begin marker went out and its end marker is due.
    open: bool,
}

/// Pinch magnification per zoom step, matching `av_win::winit_input::PINCH_PER_ZOOM_STEP`.
const PINCH_PER_ZOOM_STEP: f64 = av_win::winit_input::PINCH_PER_ZOOM_STEP;

impl MainThreadInput {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the mods' cursor capture is on the window.
    #[must_use]
    pub fn captured(&self) -> bool {
        self.captured
    }

    /// Translates one winit window event into the mod marker (updating local cursor/modifier state).
    #[allow(clippy::cast_possible_truncation)]
    fn mark_for_event(&mut self, event: &winit::event::WindowEvent, scale_factor: f64) -> Option<Mark> {
        use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
        let scale = if scale_factor > 0.0 { scale_factor } else { 1.0 };
        let modifiers = self.modifiers;
        let mouse = move |action, button, x: f64, y: f64, dx: f64, dy: f64| Mark::Mouse {
            action,
            button,
            modifiers,
            x: x as f32,
            y: y as f32,
            dx: dx as f32,
            dy: dy as f32,
        };
        let (cx, cy) = self.cursor.unwrap_or((0.0, 0.0));
        match event {
            WindowEvent::Resized(size) => {
                let (width, height) = (f64::from(size.width) / scale, f64::from(size.height) / scale);
                WINDOW_POINTS.store(pair(width as f32, height as f32), Ordering::Relaxed);
                None
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.modifiers = u8::from(s.shift_key())
                    | u8::from(s.control_key()) << 1
                    | u8::from(s.alt_key()) << 2
                    | u8::from(s.super_key()) << 3;
                None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x / scale, position.y / scale);
                let (dx, dy) = self.cursor.map_or((0.0, 0.0), |(px, py)| (x - px, y - py));
                self.cursor = Some((x, y));
                // While captured the motion comes from the raw device deltas (`raw_motion`).
                let (dx, dy) = if self.captured { (0.0, 0.0) } else { (dx, dy) };
                Some(mouse(MouseAction::Move, None, x, y, dx, dy))
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    winit::event::MouseButton::Left => MouseButton::Left,
                    winit::event::MouseButton::Right => MouseButton::Right,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    winit::event::MouseButton::Back => MouseButton::X1,
                    winit::event::MouseButton::Forward => MouseButton::X2,
                    winit::event::MouseButton::Other(_) => return None,
                };
                let action = if *state == ElementState::Pressed { MouseAction::Down } else { MouseAction::Up };
                Some(mouse(action, Some(button), cx, cy, 0.0, 0.0))
            }
            // Physical mouse wheel notches go in `dx` of the marker. Trackpad `PixelDelta` is a
            // two-finger pan gesture (handled by `crate::trackpad`), never a wheel zoom; trackpad
            // `PinchGesture` maps to `MouseAction::Wheel` so camera mods can zoom smoothly without
            // hijacking two-finger panning.
            WindowEvent::MouseWheel { delta: MouseScrollDelta::LineDelta(_, y), .. } => {
                Some(mouse(MouseAction::Wheel, None, cx, cy, f64::from(*y), 0.0))
            }
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() && *delta != 0.0 => {
                Some(mouse(MouseAction::Wheel, None, cx, cy, *delta / PINCH_PER_ZOOM_STEP, 0.0))
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => Some(Mark::Key {
                pressed: event.state == ElementState::Pressed,
                repeat: event.repeat,
                modifiers: self.modifiers,
            }),
            _ => None,
        }
    }

    /// Before the event goes to `WinitInput::handle`: sends the begin marker of a mouse or key event while a mod runs
    /// (`av_mods::site::active`). Every call must be followed by [`MainThreadInput::end`] after the handling.
    pub fn begin(&mut self, sender: &CanvasEventSender, event: &winit::event::WindowEvent, scale_factor: f64) {
        if let Some(mark) = self.mark_for_event(event, scale_factor)
            && site::active()
        {
            sender.send(mark.encode());
            self.open = true;
        }
    }

    /// After `WinitInput::handle`: the end marker of the group [`MainThreadInput::begin`] opened, if any.
    pub fn end(&mut self, sender: &CanvasEventSender) {
        if std::mem::take(&mut self.open) {
            sender.send(end_marker());
        }
    }

    /// A raw device motion (`DeviceEvent::MouseMotion`) while the cursor is captured: a `Move` with the deltas and no
    /// canvas event (the captured cursor does not move).
    #[allow(clippy::cast_possible_truncation)]
    pub fn raw_motion(&mut self, sender: &CanvasEventSender, dx: f64, dy: f64) {
        if !self.captured || !site::active() {
            return;
        }
        let (x, y) = self.cursor.unwrap_or((0.0, 0.0));
        let mark = Mark::Mouse {
            action: MouseAction::Move,
            button: None,
            modifiers: self.modifiers,
            x: x as f32,
            y: y as f32,
            dx: dx as f32,
            dy: dy as f32,
        };
        sender.send(mark.encode());
        sender.send(end_marker());
    }

    /// Puts the mods' capture ([`cursor_capture_wanted`]) on the window when it changed: hidden and locked (confined
    /// where the platform cannot lock) while captured; free and shown again when released. True when it changed.
    pub fn apply_capture(&mut self, window: &winit::window::Window) -> bool {
        use winit::window::CursorGrabMode;
        let want = cursor_capture_wanted();
        if want == self.captured {
            return false;
        }
        self.captured = want;
        if want {
            window.set_cursor_visible(false);
            if window.set_cursor_grab(CursorGrabMode::Locked).is_err()
                && let Err(error) = window.set_cursor_grab(CursorGrabMode::Confined)
            {
                crate::log_line!("[mods] the cursor could not be captured: {error}");
            }
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            window.set_cursor_visible(true);
        }
        true
    }
}

/// Whether a running mod holds the cursor captured on the open city view (any thread).
#[must_use]
pub fn cursor_capture_wanted() -> bool {
    CURSOR_CAPTURED.load(Ordering::Relaxed)
}

/// The game thread's half: what the marked groups left behind.
#[derive(Default)]
struct GameInput {
    /// A group whose end marker has not come yet, and how many pumps it has waited.
    pending: Option<(Mark, Vec<CanvasEvent>, u8)>,
    /// Buttons whose press a mod consumed / the game saw (bits of [`button_bits`]).
    consumed_buttons: u8,
    passed_buttons: u8,
    /// Keys (the canvas key codes) whose press a mod consumed.
    consumed_keys: BTreeSet<u32>,
    /// Keys down that the mods saw pressed, with their modifiers: sent again each frame as `held`.
    held_keys: BTreeMap<u32, u8>,
}

thread_local! {
    static GAME: RefCell<GameInput> = RefCell::new(GameInput::default());
}

/// Makes the framework's event pump the game's own (`av_win::platform::install_event_pump`: one
/// `WinEventQueue::pump_turn` per turn), with the marked groups decided by the mods first.
pub fn install_event_pump(fw: &av_base::Framework, queue: &Rc<WinEventQueue>) {
    let q = Rc::downgrade(queue);
    fw.set_event_pump(move |_fw| {
        if let Some(q) = q.upgrade() {
            pump_turn(&q);
        }
        true
    });
}

/// One turn: what the window thread queued is pulled (with the loop's pacing wait), the marked groups the mods
/// consume are taken out, the rest goes back in order, then the game's own turn dispatches it (without a second wait).
fn pump_turn(queue: &WinEventQueue) {
    queue.pump_os();
    let mut batch = Vec::new();
    while let Some(ev) = queue.pop() {
        batch.push(ev);
    }
    for ev in filter(batch) {
        queue.push(ev);
    }
    let wait = queue.wait.replace(Duration::ZERO);
    queue.pump_turn();
    queue.wait.set(wait);
}

/// The events of `batch` the game gets: markers removed, consumed groups dropped. A group cut by the end of the batch
/// waits for the next pump once; still open then, it goes to the game.
fn filter(batch: Vec<CanvasEvent>) -> Vec<CanvasEvent> {
    let mut out = Vec::with_capacity(batch.len());
    let mut group = GAME.with(|g| g.borrow_mut().pending.take());
    for ev in batch {
        match Mark::decode(&ev) {
            Some(Some(mark)) => {
                if let Some((_, events, _)) = group.replace((mark, Vec::new(), 0)) {
                    out.extend(events);
                }
            }
            Some(None) => {
                if let Some((mark, events, _)) = group.take()
                    && !decide(mark, &events)
                {
                    out.extend(events);
                }
            }
            None => {
                if let Some((_, events, _)) = &mut group {
                    events.push(ev);
                } else {
                    observe(&ev);
                    out.push(ev);
                }
            }
        }
    }
    if let Some((mark, events, age)) = group {
        if age > 0 {
            out.extend(events);
        } else {
            GAME.with(|g| g.borrow_mut().pending = Some((mark, events, age + 1)));
        }
    }
    out
}

/// An unmarked event still ends what it ends: a key release (the focus loss's pseudo keys) or a button release.
fn observe(ev: &CanvasEvent) {
    match *ev {
        CanvasEvent::Key { kind: msg::KEY_UP, key, .. } => GAME.with(|g| {
            let mut g = g.borrow_mut();
            let key = key_down_code(key);
            g.held_keys.remove(&key);
            g.consumed_keys.remove(&key);
        }),
        CanvasEvent::Mouse { kind: msg::MOUSE_UP_L | msg::MOUSE_UP_R, .. } => GAME.with(|g| {
            let mut g = g.borrow_mut();
            g.consumed_buttons = 0;
            g.passed_buttons = 0;
        }),
        _ => {}
    }
}

/// The code a key's release carries is the code its press carried: keypad keys are remapped on press only, not on release.
fn key_down_code(vk: u32) -> u32 {
    match vk {
        96..=105 => vk - 48,
        109 => 189,
        110 => 190,
        111 => 191,
        _ => vk,
    }
}

/// Whether a modal window is open (the Play Options dialog, the Mods dialog and its settings pages, or a message box). While one is open it owns all input, and the city view receives none.
fn modal_up() -> bool {
    av_win::services::wm().is_some_and(|wm| wm.get_modal_win().is_some())
}

/// Whether the mods see a mouse event (port-only, the original has no mods): never while a modal window is up, not
/// even with the cursor captured (the dialog's wheel and clicks are the dialog's); else when a mod holds the capture
/// or the city view takes the point (`view`).
fn mods_see_mouse(modal: bool, captured: bool, view: impl FnOnce() -> bool) -> bool {
    !modal && (captured || view())
}

/// Whether the mods see a key press: never while the player types into a text box (`hud_typing`, what
/// [`crate::platform::text_input::wanted`] says: a field of the HTML HUD or a game text edit has the keyboard), else
/// while the city view takes the keys (`view`, not asked while typing).
fn mods_see_keys(hud_typing: bool, view: impl FnOnce() -> bool) -> bool {
    !hud_typing && view()
}

/// The open city view takes input: it exists, no modal window is up, and (for the mouse) it is the window under the
/// canvas point, as the trackpad gestures check it (`crate::trackpad::handle`). The keys are the mods' wherever the
/// keyboard is (a window takes it when it is made or clicked: a mod's panel, a button), except in a text field,
/// where what is typed is text ([`typing_into`]).
pub(super) fn city_view_takes(point: Option<(i32, i32)>) -> bool {
    let Some(vw) = ctx().try_view3d_win() else { return false };
    let Some(wm) = av_win::services::wm() else { return false };
    if wm.get_modal_win().is_some() {
        return false;
    }
    let Some(main) = wm.get_main_window() else { return false };
    match point {
        Some((x, y)) => {
            main.get_child_window_from_cursor_point(x, y).is_some_and(|hit| hit.win().handle() == vw.win().handle())
        }
        None => !typing_into(wm.get_focus().as_ref()),
    }
}

/// Whether the keyboard is in a text field (a line input or a text editor): what is typed there is text.
fn typing_into(focus: Option<&WinRef>) -> bool {
    use av_win::controls::{line_input, text_edit};
    focus.is_some_and(|w| line_input::as_line_input(&**w).is_some() || text_edit::as_text_edit(&**w).is_some())
}

thread_local! {
    /// The canvas point of the last mouse event the mods were asked about; only kept while a mod session is active.
    static CURSOR_POINT: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// The cursor's last canvas point (for `avenue_mod_api::SimView::hovered_cell`); `None` before any mouse event reached the
/// mods.
pub(super) fn cursor_point() -> Option<(i32, i32)> {
    CURSOR_POINT.get()
}

/// The canvas point of a group: its first mouse event or gesture.
fn canvas_point(events: &[CanvasEvent]) -> Option<(i32, i32)> {
    events.iter().find_map(|ev| match ev {
        CanvasEvent::Mouse { x, y, .. }
        | CanvasEvent::Gesture(
            Gesture::Scroll { x, y, .. } | Gesture::Zoom { x, y, .. } | Gesture::Rotate { x, y, .. },
        ) => Some((*x, *y)),
        _ => None,
    })
}

/// Whether the mods consume the group (the game then never sees it).
fn decide(mark: Mark, events: &[CanvasEvent]) -> bool {
    if !site::active() {
        return false;
    }
    match mark {
        Mark::Mouse { action, button, modifiers, x, y, dx, dy } => {
            let (dx, dy, wheel_delta) = if action == MouseAction::Wheel { (0.0, 0.0, dx) } else { (dx, dy, 0.0) };
            let mut event =
                MouseInputEvent { button, action, x, y, dx, dy, wheel_delta, modifiers, scope: super::current_scope() };
            let point = canvas_point(events);
            if point.is_some() {
                CURSOR_POINT.set(point);
            }
            decide_mouse(&mut event, point)
        }
        Mark::Key { pressed, repeat, modifiers } => {
            let code = events.iter().find_map(|ev| match *ev {
                CanvasEvent::Key { kind: msg::KEY_DOWN | msg::KEY_UP, key, .. } => Some(key_down_code(key)),
                _ => None,
            });
            let Some(code) = code.or_else(|| {
                events.iter().find_map(|ev| match *ev {
                    CanvasEvent::Key { key, .. } => Some(key),
                    _ => None,
                })
            }) else {
                return false;
            };
            decide_key(KeyEvent {
                code,
                modifiers: u32::from(modifiers),
                pressed,
                held: false,
                repeat,
                scope: super::current_scope(),
            })
        }
    }
}

fn send_mouse(event: &mut MouseInputEvent) -> bool {
    site::with_session(|mods, world, out| mods.mouse_input(world, event, out) == EventAction::Consume).unwrap_or(false)
}

fn send_key(event: &mut KeyEvent) -> bool {
    site::with_session(|mods, world, out| mods.key(world, event, out) == Flow::Cancel).unwrap_or(false)
}

fn send_keybinding(code: u32, modifiers: u32) -> bool {
    site::with_session(|mods, world, out| mods.keybinding_pressed(world, code, modifiers, out)).unwrap_or(false)
}

fn decide_mouse(event: &mut MouseInputEvent, point: Option<(i32, i32)>) -> bool {
    let bit = 1u8 << button_bits(event.button);
    let (consumed, passed) = GAME.with(|g| {
        let g = g.borrow();
        (g.consumed_buttons, g.passed_buttons)
    });
    let captured = cursor_capture_wanted();
    let modal = modal_up();
    let over = || mods_see_mouse(modal, captured, || city_view_takes(point));
    let set = |f: &dyn Fn(&mut GameInput)| GAME.with(|g| f(&mut g.borrow_mut()));
    match event.action {
        MouseAction::Up if event.button.is_some() => {
            if consumed & bit != 0 {
                set(&|g| g.consumed_buttons &= !bit);
                send_mouse(event);
                true
            } else {
                set(&|g| g.passed_buttons &= !bit);
                if passed & bit != 0 || over() {
                    send_mouse(event);
                }
                false
            }
        }
        MouseAction::Down if event.button.is_some() => {
            if !over() {
                return false;
            }
            let taken = send_mouse(event);
            if taken {
                set(&|g| g.consumed_buttons |= bit);
            } else {
                set(&|g| g.passed_buttons |= bit);
            }
            taken
        }
        // A drag a mod took goes on to it outside the view too, but not into a modal window opened meanwhile (its
        // release still reaches the mod, above).
        _ => ((consumed != 0 && !modal) || over()) && send_mouse(event),
    }
}

/// Whether the mods take a key press or release (a `Key` hook, else a registered key binding). `pub(super)` so the
/// mod command evidence (`tests_live_commands`) presses a key on the path the event pump takes.
pub(super) fn decide_key(mut event: KeyEvent) -> bool {
    let code = event.code;
    if !event.pressed {
        let (consumed, seen) = GAME.with(|g| {
            let mut g = g.borrow_mut();
            (g.consumed_keys.remove(&code), g.held_keys.remove(&code).is_some())
        });
        if consumed || seen {
            send_key(&mut event);
        }
        return consumed;
    }
    if !mods_see_keys(crate::platform::text_input::wanted(), || city_view_takes(None)) {
        return false;
    }
    let modifiers = u8::try_from(event.modifiers & 0xF).unwrap_or(0);
    GAME.with(|g| g.borrow_mut().held_keys.insert(code, modifiers));
    // A key no `Key` hook took may be a registered key binding: its press fires the binding's `UiAction` once and is
    // consumed, and so are the platform's repeats of that press.
    let taken = send_key(&mut event)
        || if event.repeat {
            GAME.with(|g| g.borrow().consumed_keys.contains(&code))
        } else {
            send_keybinding(code, event.modifiers)
        };
    if taken {
        GAME.with(|g| g.borrow_mut().consumed_keys.insert(code));
    }
    taken
}

/// Once per drawn frame, after `site::frame`, on the game thread: the keys the mods saw pressed go again as `held`
/// (dropped when the city view stops taking keys), and the capture a mod holds is published for the window thread.
pub fn frame() {
    let active = site::active();
    let takes_keys = active && mods_see_keys(crate::platform::text_input::wanted(), || city_view_takes(None));
    let held: Vec<(u32, u8)> = GAME.with(|g| {
        let mut g = g.borrow_mut();
        if !takes_keys {
            g.held_keys.clear();
        }
        g.held_keys.iter().map(|(k, m)| (*k, *m)).collect()
    });
    for (code, modifiers) in held {
        send_key(&mut KeyEvent {
            code,
            modifiers: u32::from(modifiers),
            pressed: true,
            held: true,
            repeat: false,
            scope: super::current_scope(),
        });
    }
    // A modal window releases the capture: the dialog needs the cursor (the mod gets it back when it closes).
    let captured = active
        && ctx().try_view3d().is_some()
        && !modal_up()
        && site::with_mods(|mods| mods.cursor_captured()).unwrap_or(false);
    CURSOR_CAPTURED.store(captured, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: a mouse event's window point is the canvas pixel itself while the window has the canvas size, and is
    /// scaled when it does not (full screen, a scaled window).
    #[test]
    fn a_window_point_maps_to_its_canvas_pixel() {
        assert_eq!(canvas_of((100.7, 50.2), (800.0, 600.0), (800, 600)), (100, 50));
        assert_eq!(canvas_of((100.0, 50.0), (0.0, 0.0), (800, 600)), (100, 50));
        assert_eq!(canvas_of((800.0, 450.0), (1600.0, 900.0), (800, 600)), (400, 300));
    }

    /// Behaviour: a marker carries the mouse event (action, real button, modifiers, points, deltas) and the key event
    /// fields through the canvas queue's private event unchanged; an end marker and other private codes decode as
    /// such. Why: port-only; the window thread's winit event reaches the game thread's mods only through the queue.
    #[test]
    fn markers_round_trip_through_the_private_event() {
        let mouse = Mark::Mouse {
            action: MouseAction::Down,
            button: Some(MouseButton::Middle),
            modifiers: 0b1010,
            x: 12.5,
            y: -3.25,
            dx: 1.5,
            dy: -0.5,
        };
        assert_eq!(Mark::decode(&mouse.encode()), Some(Some(mouse)));
        let key = Mark::Key { pressed: true, repeat: true, modifiers: 0b0101 };
        assert_eq!(Mark::decode(&key.encode()), Some(Some(key)));
        assert_eq!(Mark::decode(&end_marker()), Some(None));
        let end_modal = CanvasEvent::Private { code: av_win::mgr::WIN32_END_MODAL, data1: 1, data2: 2 };
        assert_eq!(Mark::decode(&end_modal), None);
        assert_eq!(Mark::decode(&CanvasEvent::Quit), None);
    }

    /// Behaviour: with no mod session every marked group reaches the game, markers removed and order kept; a group
    /// cut by the end of a batch waits one pump, then goes to the game even without its end marker.
    /// Why: port-only; the vanilla game must see exactly the events `WinitInput` sent.
    #[test]
    fn without_mods_every_event_reaches_the_game_in_order() {
        let down = CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x: 1, y: 2, key_flags: 0, wheel: 0 };
        let up = CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x: 1, y: 2, key_flags: 0, wheel: 0 };
        let begin = Mark::Mouse {
            action: MouseAction::Down,
            button: Some(MouseButton::Left),
            modifiers: 0,
            x: 1.0,
            y: 2.0,
            dx: 0.0,
            dy: 0.0,
        }
        .encode();
        let out = filter(vec![CanvasEvent::Canvas { kind: 1 }, begin.clone(), down.clone(), end_marker(), up.clone()]);
        assert_eq!(out, [CanvasEvent::Canvas { kind: 1 }, down.clone(), up.clone()]);
        assert!(filter(vec![begin, down.clone()]).is_empty());
        assert_eq!(filter(vec![]), [down]);
        assert_eq!(filter(vec![up.clone()]), [up]);
        assert!(GAME.with(|g| g.borrow().pending.is_none()));
    }

    /// Behaviour: the mods hear the keys wherever the keyboard is (nowhere, the city view, a panel or a button the
    /// player last clicked), except in a text field.
    /// Why: a window takes the keyboard when it is made or clicked (a mod's panel or toolbar strip, a classic
    /// panel); when the mods heard keys only with the keyboard on the city view itself, a mod's shortcut went to the
    /// game's own key instead. Text typed into a field (the city's name, a cheat) must never fire a shortcut.
    #[test]
    fn the_mods_hear_keys_unless_a_text_field_has_the_keyboard() {
        let (_wm, _gs) = av_win::testing::setup(800, 600);
        let made = |script: &str| av_ui::mods_screen::windows_from_script(script, None).remove(0);
        let panel = made(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x00c17e03 area=(0,0,200,100) winflag_visible=yes winflag_enabled=yes>",
        );
        let field = made(
            "<LEGACY clsid=GZWinLineInput iid=IGZWinLineInput id=0x00c17e04 area=(0,0,200,20) winflag_visible=yes winflag_enabled=yes>",
        );
        assert!(!typing_into(None), "the keyboard is nowhere");
        assert!(!typing_into(Some(&panel)), "a panel has it");
        assert!(typing_into(Some(&field)), "a text field has it");
    }

    /// Behaviour: while a field of the HTML HUD has the keyboard (the region's name, a mod setting's text, the
    /// search box) no key press reaches the mods, so neither a `Key` hook nor a mod's key binding fires; the city
    /// view is not even asked. With the HUD field let go, the city view decides as before.
    /// Why: Avenue-only. The HUD's fields are not windows of the classic UI, so `typing_into` cannot see them, and the
    /// mods are asked before the HUD filters the keys it types: a mod's hotkey letter typed into a HUD field fired.
    #[test]
    fn a_hud_text_field_keeps_the_keys_from_the_mods() {
        assert!(!mods_see_keys(true, || panic!("the view is not asked while a HUD field types")));
        assert!(!mods_see_keys(true, || true), "typing in the HUD: no mod hears the key");
        assert!(mods_see_keys(false, || true), "no HUD field: the city view takes the key");
        assert!(!mods_see_keys(false, || false), "no HUD field, the city view does not take keys");
    }

    /// The release of a keypad key carries the code its press carried, because keypad keys (virtual keys 96..105 and 109..111) are remapped on press only.
    /// Mods: a modal window (Options -> Mods -> a mod's settings page over the city) keeps the mouse, wheel included, even while a mod holds the cursor captured.
    /// Without a modal, the capture or the city view under the point decides. The city view is not even asked while a modal is up.
    #[test]
    fn a_modal_window_keeps_the_mouse_from_the_mods() {
        assert!(!mods_see_mouse(true, true, || true), "captured: the modal still wins");
        assert!(!mods_see_mouse(true, false, || panic!("the view is not asked under a modal")));
        assert!(mods_see_mouse(false, true, || false), "captured, no modal: the mod");
        assert!(mods_see_mouse(false, false, || true), "the view under the point");
        assert!(!mods_see_mouse(false, false, || false), "another window under the point");
    }

    #[test]
    fn keypad_releases_match_their_presses() {
        assert_eq!(key_down_code(96), 48);
        assert_eq!(key_down_code(105), 57);
        assert_eq!(key_down_code(109), 189);
        assert_eq!(key_down_code(65), 65);
    }

    /// Behaviour: trackpad `PixelDelta` two-finger scrolling is a pan gesture, NOT a mouse wheel,
    /// so `MainThreadInput` must never convert it into `MouseAction::Wheel` for camera mods (which
    /// would turn two-finger pan into zoom and break trackpad navigation). Physical mouse wheel
    /// `LineDelta` and trackpad `PinchGesture` map to `MouseAction::Wheel` so mods can zoom smoothly.
    #[test]
    fn trackpad_pixel_delta_is_not_sent_as_mod_wheel_while_line_delta_and_pinch_are() {
        use winit::event::{MouseScrollDelta, TouchPhase, WindowEvent};
        let mut mt = MainThreadInput::new();
        let dev = winit::event::DeviceId::dummy();
        let pixel = WindowEvent::MouseWheel {
            device_id: dev,
            delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(10.0, 50.0)),
            phase: TouchPhase::Moved,
        };
        assert_eq!(mt.mark_for_event(&pixel, 2.0), None, "PixelDelta must stay a trackpad pan");
        let line = WindowEvent::MouseWheel {
            device_id: dev,
            delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: TouchPhase::Moved,
        };
        assert_eq!(
            mt.mark_for_event(&line, 2.0),
            Some(Mark::Mouse {
                action: MouseAction::Wheel,
                button: None,
                modifiers: 0,
                x: 0.0,
                y: 0.0,
                dx: 1.0,
                dy: 0.0,
            })
        );
        let pinch = WindowEvent::PinchGesture { device_id: dev, delta: 0.25, phase: TouchPhase::Moved };
        assert_eq!(
            mt.mark_for_event(&pinch, 2.0),
            Some(Mark::Mouse {
                action: MouseAction::Wheel,
                button: None,
                modifiers: 0,
                x: 0.0,
                y: 0.0,
                dx: 1.0,
                dy: 0.0,
            })
        );
    }
}
