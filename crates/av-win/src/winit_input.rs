//! Translates winit events into canvas messages, ending in the [`CanvasEvent`]s that the
//! message targets read.
//! Keys map through a 240-entry scancode → Windows virtual-key table, terminated by scancode
//! 284 → VK 0. winit `KeyCode`s are USB HID usages, the same numbering SDL scancodes use.
//! Modifiers map to a Mac modifier word (shift 0x200, control 0x1000, option 0x800, command 0x100).
//! Pseudo key events for VK 16/17/18/20 are posted when that word changes. The canvas maps the
//! word to key flags (bit 9 → 0x1, bit 12 → 0x2, bit 11 → 0x4, mouse buttons 0x10/0x20/0x40).
//! Key down: VK 229 (`VK_PROCESSKEY`) is ignored; keypad digits become '0'..'9'; keypad - . / become
//! VK 189/190/191; Delete without control sends a type-4 message (key 46) before the key down.
//! Text input: one character message per UTF-8 byte, only where the canvas code page matches.
//! Mouse: coordinates are clamped to the canvas; command + left button acts as a right button;
//! wheel delta is `lines * 100`, capped to 100 when `lines * 12000 > 119999`.
//! Window close requests quit; activation posts canvas kinds 2/3; losing focus releases every key
//! still down. Window events post no resize or paint kinds.
//! Key state queries are answered from [`MacKeyState`], the key-state source for `Keyboard`.
//! Unlike the original game, activation follows window focus rather than app foreground/background;
//! coordinates are divided by the UI scale factor (the HD UI keeps its layout in logical pixels);
//! trackpad gestures (precise pixel scrolling, pinch, rotation) become [`Gesture`] events that pan,
//! zoom and rotate the city view. Elsewhere, scrolling falls back to wheel notches; see
//! [`crate::platform::Gesture`].

pub use winit::event::MouseButton;
use winit::event::{ElementState, MouseScrollDelta, TouchPhase, WindowEvent};

pub use crate::platform::TRACKPAD_POINTS_PER_NOTCH;
use crate::platform::{Gesture, GesturePhase, StepAccumulator};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::message::msg;
use crate::platform::{CanvasEvent, CanvasEventSender, canvas_kind};
use framework::cast::*;

/// `_sKeys`: (SDL scancode, Win32 VK), in table order; the lookup is a
/// linear search that stops at scancode 284, whose VK (0) is used for keys
/// that are not in the table.
pub const SKEYS: [(u32, u32); 240] = [
    (4, 65),
    (5, 66),
    (6, 67),
    (7, 68),
    (8, 69),
    (9, 70),
    (10, 71),
    (11, 72),
    (12, 73),
    (13, 74),
    (14, 75),
    (15, 76),
    (16, 77),
    (17, 78),
    (18, 79),
    (19, 80),
    (20, 81),
    (21, 82),
    (22, 83),
    (23, 84),
    (24, 85),
    (25, 86),
    (26, 87),
    (27, 88),
    (28, 89),
    (29, 90),
    (39, 48),
    (30, 49),
    (31, 50),
    (32, 51),
    (33, 52),
    (34, 53),
    (35, 54),
    (36, 55),
    (37, 56),
    (38, 57),
    (40, 13),
    (41, 27),
    (42, 8),
    (43, 9),
    (44, 32),
    (45, 189),
    (46, 187),
    (47, 219),
    (48, 221),
    (49, 220),
    (50, 0),
    (51, 186),
    (52, 222),
    (53, 192),
    (54, 188),
    (55, 190),
    (56, 191),
    (57, 20),
    (58, 112),
    (59, 113),
    (60, 114),
    (61, 115),
    (62, 116),
    (63, 117),
    (64, 118),
    (65, 119),
    (66, 120),
    (67, 121),
    (68, 122),
    (69, 123),
    (70, 44),
    (71, 145),
    (72, 19),
    (73, 45),
    (74, 36),
    (75, 33),
    (76, 46),
    (77, 35),
    (78, 34),
    (79, 39),
    (80, 37),
    (81, 40),
    (82, 38),
    (83, 144),
    (84, 111),
    (85, 106),
    (86, 109),
    (87, 107),
    (88, 32781),
    (89, 97),
    (90, 98),
    (91, 99),
    (92, 100),
    (93, 101),
    (94, 102),
    (95, 103),
    (96, 104),
    (97, 105),
    (98, 96),
    (99, 110),
    (100, 0),
    (101, 93),
    (102, 0),
    (103, 0),
    (104, 124),
    (105, 125),
    (106, 126),
    (107, 127),
    (108, 128),
    (109, 129),
    (110, 130),
    (111, 131),
    (112, 132),
    (113, 133),
    (114, 134),
    (115, 135),
    (116, 43),
    (117, 47),
    (118, 18),
    (119, 41),
    (120, 0),
    (121, 0),
    (122, 0),
    (123, 0),
    (124, 0),
    (125, 0),
    (126, 0),
    (127, 0),
    (128, 0),
    (129, 0),
    (133, 108),
    (134, 0),
    (135, 0),
    (136, 0),
    (137, 0),
    (138, 0),
    (139, 0),
    (140, 0),
    (141, 0),
    (142, 0),
    (143, 0),
    (144, 0),
    (145, 0),
    (146, 0),
    (147, 0),
    (148, 0),
    (149, 0),
    (150, 0),
    (151, 0),
    (152, 0),
    (153, 0),
    (154, 0),
    (155, 3),
    (156, 12),
    (157, 0),
    (158, 0),
    (159, 0),
    (160, 0),
    (161, 0),
    (162, 0),
    (163, 247),
    (164, 248),
    (176, 0),
    (177, 0),
    (178, 0),
    (179, 0),
    (180, 0),
    (181, 0),
    (182, 0),
    (183, 0),
    (184, 0),
    (185, 0),
    (186, 0),
    (187, 0),
    (188, 0),
    (189, 0),
    (190, 0),
    (191, 0),
    (192, 0),
    (193, 0),
    (194, 0),
    (195, 0),
    (196, 0),
    (197, 0),
    (198, 0),
    (199, 0),
    (200, 0),
    (201, 0),
    (202, 0),
    (203, 0),
    (204, 0),
    (205, 0),
    (206, 0),
    (207, 0),
    (208, 0),
    (209, 0),
    (210, 0),
    (211, 0),
    (212, 0),
    (213, 0),
    (214, 0),
    (215, 0),
    (216, 0),
    (217, 0),
    (218, 0),
    (219, 0),
    (220, 0),
    (221, 0),
    (224, 162),
    (225, 160),
    (226, 164),
    (227, 91),
    (228, 163),
    (229, 161),
    (230, 165),
    (231, 92),
    (257, 0),
    (258, 0),
    (259, 0),
    (260, 0),
    (261, 0),
    (262, 0),
    (263, 0),
    (264, 0),
    (265, 0),
    (266, 0),
    (267, 0),
    (268, 0),
    (269, 0),
    (270, 0),
    (271, 0),
    (272, 0),
    (273, 0),
    (274, 0),
    (275, 0),
    (276, 0),
    (277, 0),
    (278, 0),
    (279, 0),
    (280, 0),
    (281, 0),
    (282, 95),
    (283, 0),
    (284, 0),
];

/// The VK `SDLHandleEvent` finds for a scancode.
pub fn vk_for_scancode(scancode: u32) -> u32 {
    for &(sc, vk) in &SKEYS {
        if sc == scancode || sc == 284 {
            return vk;
        }
    }
    0
}

/// Mac modifier bits `SDLHandleEvent` builds from `SDL_GetModState`.
pub mod mac_mod {
    pub const CMD: u32 = 0x100;
    pub const SHIFT: u32 = 0x200;
    pub const ALPHA_LOCK: u32 = 0x400;
    pub const OPTION: u32 = 0x800;
    pub const CONTROL: u32 = 0x1000;
}

/// Whether the text of a key press is delivered as characters. Command or control text never is (it is a
/// shortcut), except that where `altgr_is_ctrl_alt` (Windows reports AltGr as Control + Alt) a printable symbol
/// typed that way (`@ { [ \\ €` on international layouts) is; plain letters and digits with Control + Alt stay
/// shortcuts.
fn text_reaches_game(mods: u32, text: &str, altgr_is_ctrl_alt: bool) -> bool {
    if mods & mac_mod::CMD != 0 {
        return false;
    }
    if mods & mac_mod::CONTROL == 0 {
        return true;
    }
    altgr_is_ctrl_alt
        && mods & mac_mod::OPTION != 0
        && !text.chars().any(char::is_control)
        && text.chars().any(|c| !c.is_ascii_alphanumeric())
}

/// winit `KeyCode` → USB HID usage (= SDL scancode).
pub fn scancode(code: KeyCode) -> u32 {
    use KeyCode::{
        AltLeft, AltRight, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, AudioVolumeDown, AudioVolumeMute, AudioVolumeUp,
        Backquote, Backslash, Backspace, BracketLeft, BracketRight, CapsLock, Comma, ContextMenu, ControlLeft,
        ControlRight, Convert, Copy, Cut, Delete, Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7,
        Digit8, Digit9, End, Enter, Equal, Escape, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15,
        F16, F17, F18, F19, F20, F21, F22, F23, F24, Find, Help, Home, Insert, IntlBackslash, IntlRo, IntlYen,
        KanaMode, KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ,
        KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Lang1, Lang2, Minus, NonConvert, NumLock, Numpad0,
        Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9, NumpadAdd, NumpadComma,
        NumpadDecimal, NumpadDivide, NumpadEnter, NumpadEqual, NumpadMultiply, NumpadSubtract, PageDown, PageUp, Paste,
        Pause, Period, Power, PrintScreen, Quote, ScrollLock, Semicolon, ShiftLeft, ShiftRight, Slash, Space,
        SuperLeft, SuperRight, Tab, Undo,
    };
    match code {
        KeyA => 4,
        KeyB => 5,
        KeyC => 6,
        KeyD => 7,
        KeyE => 8,
        KeyF => 9,
        KeyG => 10,
        KeyH => 11,
        KeyI => 12,
        KeyJ => 13,
        KeyK => 14,
        KeyL => 15,
        KeyM => 16,
        KeyN => 17,
        KeyO => 18,
        KeyP => 19,
        KeyQ => 20,
        KeyR => 21,
        KeyS => 22,
        KeyT => 23,
        KeyU => 24,
        KeyV => 25,
        KeyW => 26,
        KeyX => 27,
        KeyY => 28,
        KeyZ => 29,
        Digit1 => 30,
        Digit2 => 31,
        Digit3 => 32,
        Digit4 => 33,
        Digit5 => 34,
        Digit6 => 35,
        Digit7 => 36,
        Digit8 => 37,
        Digit9 => 38,
        Digit0 => 39,
        Enter => 40,
        Escape => 41,
        Backspace => 42,
        Tab => 43,
        Space => 44,
        Minus => 45,
        Equal => 46,
        BracketLeft => 47,
        BracketRight => 48,
        Backslash => 49,
        Semicolon => 51,
        Quote => 52,
        Backquote => 53,
        Comma => 54,
        Period => 55,
        Slash => 56,
        CapsLock => 57,
        F1 => 58,
        F2 => 59,
        F3 => 60,
        F4 => 61,
        F5 => 62,
        F6 => 63,
        F7 => 64,
        F8 => 65,
        F9 => 66,
        F10 => 67,
        F11 => 68,
        F12 => 69,
        PrintScreen => 70,
        ScrollLock => 71,
        Pause => 72,
        Insert => 73,
        Home => 74,
        PageUp => 75,
        Delete => 76,
        End => 77,
        PageDown => 78,
        ArrowRight => 79,
        ArrowLeft => 80,
        ArrowDown => 81,
        ArrowUp => 82,
        NumLock => 83,
        NumpadDivide => 84,
        NumpadMultiply => 85,
        NumpadSubtract => 86,
        NumpadAdd => 87,
        NumpadEnter => 88,
        Numpad1 => 89,
        Numpad2 => 90,
        Numpad3 => 91,
        Numpad4 => 92,
        Numpad5 => 93,
        Numpad6 => 94,
        Numpad7 => 95,
        Numpad8 => 96,
        Numpad9 => 97,
        Numpad0 => 98,
        NumpadDecimal => 99,
        IntlBackslash => 100,
        ContextMenu => 101,
        Power => 102,
        NumpadEqual => 103,
        F13 => 104,
        F14 => 105,
        F15 => 106,
        F16 => 107,
        F17 => 108,
        F18 => 109,
        F19 => 110,
        F20 => 111,
        F21 => 112,
        F22 => 113,
        F23 => 114,
        F24 => 115,
        Help => 117,
        Undo => 122,
        Cut => 123,
        Copy => 124,
        Paste => 125,
        Find => 126,
        AudioVolumeMute => 127,
        AudioVolumeUp => 128,
        AudioVolumeDown => 129,
        NumpadComma => 133,
        IntlRo => 135,
        KanaMode => 136,
        IntlYen => 137,
        Convert => 138,
        NonConvert => 139,
        Lang1 => 144,
        Lang2 => 145,
        ControlLeft => 224,
        ShiftLeft => 225,
        AltLeft => 226,
        SuperLeft => 227,
        ControlRight => 228,
        ShiftRight => 229,
        AltRight => 230,
        SuperRight => 231,
        _ => 0,
    }
}

/// `SDL_GetModState` bits (SDL 2.0.10 `SDL_Keymod`).
pub mod kmod {
    pub const LSHIFT: u16 = 0x0001;
    pub const RSHIFT: u16 = 0x0002;
    pub const LCTRL: u16 = 0x0040;
    pub const RCTRL: u16 = 0x0080;
    pub const LALT: u16 = 0x0100;
    pub const RALT: u16 = 0x0200;
    pub const LGUI: u16 = 0x0400;
    pub const RGUI: u16 = 0x0800;
    pub const NUM: u16 = 0x1000;
    pub const CAPS: u16 = 0x2000;
    pub const SHIFT: u16 = LSHIFT | RSHIFT;
    pub const CTRL: u16 = LCTRL | RCTRL;
    pub const ALT: u16 = LALT | RALT;
    pub const GUI: u16 = LGUI | RGUI;
}

/// `SDL_GetMouseState` bits: `SDL_BUTTON(1)` left, (2) middle, (3) right.
pub mod mouse_mask {
    pub const LEFT: u32 = 1;
    pub const MIDDLE: u32 = 2;
    pub const RIGHT: u32 = 4;
}

/// The button part of the canvas key flags (see `WinitInput::key_flags`): the buttons set in the mouse mask `mouse` map to left → 0x10, right → 0x20, and middle (middle and right together) → 0x40.
/// Public so synthetic input (the avenue `AVENUE_CITY_INPUT` hook) sends the flags a real button gives. A tool's mouse-move handler reads its drag from 0x10; without it, the tool ends input.
pub fn button_key_flags(mouse: u32) -> u32 {
    let mut f = 0;
    if mouse & mouse_mask::LEFT != 0 {
        f |= 0x10;
    }
    if mouse & mouse_mask::RIGHT != 0 {
        f |= 0x20;
    }
    if mouse & (mouse_mask::MIDDLE | mouse_mask::RIGHT) == mouse_mask::MIDDLE | mouse_mask::RIGHT {
        f |= 0x40;
    }
    f
}

/// The Mac modifier word `SDLHandleEvent` builds from `SDL_GetModState`.
pub fn mac_word(m: u16) -> u32 {
    let mut v = 0;
    if m & kmod::SHIFT != 0 {
        v |= mac_mod::SHIFT;
    }
    if m & kmod::CTRL != 0 {
        v |= mac_mod::CONTROL;
    }
    if m & kmod::ALT != 0 {
        v |= mac_mod::OPTION;
    }
    if m & kmod::GUI != 0 {
        v |= mac_mod::CMD;
    }
    if m & kmod::CAPS != 0 {
        v |= mac_mod::ALPHA_LOCK;
    }
    v
}

/// The keyboard and mouse state read by the key-state queries, shared between the OS thread (which updates it) and the game thread (`Keyboard`'s key-state source). Low 16 bits: modifier state; bits 16 and up: mouse button state.
#[derive(Clone, Default)]
pub struct MacKeyState(std::sync::Arc<std::sync::atomic::AtomicU32>);

impl MacKeyState {
    fn store(&self, mods: u16, mouse: u32) {
        self.0.store(u32::from(mods) | mouse << 16, std::sync::atomic::Ordering::Relaxed);
    }
    /// The button bits only (`SDL_GetMouseState`'s mask), the modifiers kept: for input that does
    /// not come through the OS pump (avenue's `AVENUE_CITY_INPUT` hook), so `GetAsyncKeyState` sees
    /// the button as SDL would after the event. Not part of the original.
    pub fn set_mouse_buttons(&self, mask: u32) {
        let (m, _) = self.load();
        self.store(m, mask);
    }
    /// `SDL_GetModState()`: the modifier word.
    pub fn sdl_mod_state(&self) -> u32 {
        u32::from(self.load().0)
    }
    /// `SDL_GetMouseState()`: the button mask (1 left, 2 middle, 4 right).
    pub fn sdl_mouse_state(&self) -> u32 {
        self.load().1
    }
    fn load(&self) -> (u16, u32) {
        let v = self.0.load(std::sync::atomic::Ordering::Relaxed);
        (v.trunc::<u16>(), v >> 16)
    }
}

impl crate::rz::KeyStateSource for MacKeyState {
    /// Async key state: 1/2/4 are the left/right/middle button, 16 shift, 17 control, 18 option, 20 caps lock and 144 num lock, each as bit 0 only (never "down now"). Anything else is 0.
    fn get_async_key_state(&self, vk: u32) -> u16 {
        let (m, b) = self.load();
        let down = |on: bool| if on { 0x8000 } else { 0 };
        match vk {
            1 => down(b & mouse_mask::LEFT != 0),
            2 => down(b & mouse_mask::RIGHT != 0),
            4 => down(b & mouse_mask::MIDDLE != 0),
            16 => down(m & kmod::SHIFT != 0),
            17 => down(m & kmod::CTRL != 0),
            18 => down(m & kmod::ALT != 0),
            20 => u16::from(m & kmod::CAPS != 0),
            144 => u16::from(m & kmod::NUM != 0),
            _ => 0,
        }
    }
    /// Key state: as the async query, except 4 is middle and right together, and 18 is command (high byte & 0xC).
    fn get_key_state(&self, vk: u32) -> u16 {
        let (m, b) = self.load();
        let down = |on: bool| if on { 0x8000 } else { 0 };
        match vk {
            1 => down(b & mouse_mask::LEFT != 0),
            2 => down(b & mouse_mask::RIGHT != 0),
            4 => down(b & (mouse_mask::MIDDLE | mouse_mask::RIGHT) == mouse_mask::MIDDLE | mouse_mask::RIGHT),
            16 => down(m & kmod::SHIFT != 0),
            17 => down(m & kmod::CTRL != 0),
            18 => down(m & kmod::GUI != 0),
            20 => u16::from(m & kmod::CAPS != 0),
            144 => u16::from(m & kmod::NUM != 0),
            _ => 0,
        }
    }
}

/// The SDL keyboard modifier bit a scancode drives (`SDL_SendKeyboardKey`).
fn modifier_bit(sc: u32) -> Option<u16> {
    Some(match sc {
        224 => kmod::LCTRL,
        225 => kmod::LSHIFT,
        226 => kmod::LALT,
        227 => kmod::LGUI,
        228 => kmod::RCTRL,
        229 => kmod::RSHIFT,
        230 => kmod::RALT,
        231 => kmod::RGUI,
        _ => return None,
    })
}

/// The SDL + canvas state `SDLHandleEvent` keeps between events.
pub struct WinitInput {
    sender: CanvasEventSender,
    /// `SDL_GetModState`, kept from the key events as SDL keeps it.
    sdl_mods: u16,
    /// `SDL_GetMouseState` (physical buttons).
    mouse: u32,
    /// `sLastModifierSet`: the Mac modifier word of the last key event.
    last_mods: u32,
    /// `sMouseButtonState` bits: 1 left path, 2 right path.
    buttons: u32,
    /// `sFakeRightButtonDown`
    fake_right: bool,
    /// Scancodes down (SDL's keyboard state; released on focus loss).
    pressed: std::collections::BTreeSet<u32>,
    /// What `GetKeyState` / `GetAsyncKeyState` read.
    key_state: MacKeyState,
    /// Last cursor position in canvas (logical) pixels.
    cursor: (i32, i32),
    /// Canvas size in logical pixels (the game's screen: the mode the canvas set).
    size: (i32, i32),
    /// The window's client size in points, when it differs from the canvas (a full-screen window, or a window before the canvas has set its mode). Positions are scaled from it to the canvas. None means the same size.
    window: Option<(f64, f64)>,
    /// Physical pixels per logical UI pixel.
    scale: f64,
    /// Input generation disabled counters.
    pub keys_disabled: bool,
    pub mouse_disabled: bool,
    /// Pinch and rotation not yet a whole zoom level / quarter turn. Platform plumbing.
    pinch: StepAccumulator,
    rotation: StepAccumulator,
    /// True between `Started`/`Moved` and `Ended`/`Cancelled` of a pinch or rotation gesture:
    /// macOS often emits spurious `PixelDelta` scroll events while two fingers pinch/twist, which
    /// must not pan or trigger wheel fallback.
    pinch_active: bool,
    /// The fractional part of a precision touchpad's line scroll not yet sent as whole notches.
    scroll_residue: f64,
    rotation_active: bool,
}

/// Pinch magnification (the fraction the pinch scaled by) per zoom level. Platform plumbing: the game itself has no magnify handler. A deliberate pinch adds up to about 0.5..1.0, so it moves one or two zoom levels (each zoom in or out moves one level).
pub const PINCH_PER_ZOOM_STEP: f64 = 0.25;

/// Degrees of two-finger rotation (winit `RotationGesture`) per 90-degree turn of the view. Platform plumbing: the game itself has no rotate handler.
pub const ROTATION_DEGREES_PER_STEP: f64 = 30.0;

fn gesture_phase(p: TouchPhase) -> GesturePhase {
    match p {
        TouchPhase::Started => GesturePhase::Started,
        TouchPhase::Moved => GesturePhase::Moved,
        TouchPhase::Ended | TouchPhase::Cancelled => GesturePhase::Ended,
    }
}

impl WinitInput {
    pub fn new(sender: CanvasEventSender, logical_size: (u32, u32), scale: f64) -> Self {
        sender.set_canvas_rect(framework::math::Rect::new(
            0,
            0,
            logical_size.0.cast_signed(),
            logical_size.1.cast_signed(),
        ));
        Self {
            sender,
            sdl_mods: 0,
            mouse: 0,
            last_mods: 0,
            buttons: 0,
            fake_right: false,
            pressed: std::collections::BTreeSet::new(),
            key_state: MacKeyState::default(),
            cursor: (0, 0),
            size: (logical_size.0.cast_signed(), logical_size.1.cast_signed()),
            window: None,
            scale: if scale > 0.0 { scale } else { 1.0 },
            keys_disabled: false,
            mouse_disabled: false,
            pinch: StepAccumulator::new(PINCH_PER_ZOOM_STEP),
            rotation: StepAccumulator::new(ROTATION_DEGREES_PER_STEP),
            pinch_active: false,
            scroll_residue: 0.0,
            rotation_active: false,
        }
    }

    /// The state `Keyboard`'s `IsKeyDownNow` / `IsToggleKeySet` read (install it
    /// with `Keyboard::set_key_state_source` on the game thread).
    pub fn key_state(&self) -> MacKeyState {
        self.key_state.clone()
    }

    /// The canvas took a `w × h` mode (`avenue::canvas_mode`, B0395): the canvas rect and the
    /// clamp follow it; the window keeps its size until a Resized says otherwise.
    pub fn set_canvas_size(&mut self, w: u32, h: u32, window_points: (f64, f64)) {
        self.size = (w.cast_signed(), h.cast_signed());
        self.sender.set_canvas_rect(framework::math::Rect::new(0, 0, w.cast_signed(), h.cast_signed()));
        self.set_window_points(window_points);
    }

    fn set_window_points(&mut self, (ww, wh): (f64, f64)) {
        let same = (ww.round().trunc_sat::<i32>(), wh.round().trunc_sat::<i32>()) == self.size;
        self.window = if same || ww <= 0.0 || wh <= 0.0 { None } else { Some((ww, wh)) };
    }

    pub fn set_scale(&mut self, scale: f64) {
        if scale > 0.0 {
            self.scale = scale;
        }
    }

    fn publish(&self) {
        self.key_state.store(self.sdl_mods, self.mouse);
    }

    fn mods(&self) -> u32 {
        mac_word(self.sdl_mods)
    }

    /// The key flags every canvas handler computes: the Mac modifier word
    /// (bit 9 → 0x1, bit 12 → 0x2, bit 11 → 0x4) and `GetKeyState` of the
    /// buttons (`VK_LBUTTON` → 0x10, `VK_RBUTTON` → 0x20, `VK_MBUTTON` — middle
    /// and right together — → 0x40).
    fn key_flags(&self, mac: u32) -> u32 {
        let v = mac >> 9;
        ((v & 1) | ((mac >> 11) & 2) | (v & 4)) | button_key_flags(self.mouse)
    }

    /// Mouse move also ORs the tracked button state in: bit 1 → 0x10, bit 2 → 0x20.
    fn move_flags(&self, mac: u32) -> u32 {
        let mut f = self.key_flags(mac);
        if self.buttons & 1 != 0 {
            f |= 0x10;
        }
        if self.buttons & 2 != 0 {
            f |= 0x20;
        }
        f
    }

    fn clamp(&self, x: i32, y: i32) -> (i32, i32) {
        let mut cx = x.max(0);
        let mut cy = y.max(0);
        let max_x = (self.size.0 - 1).max(0);
        let max_y = (self.size.1 - 1).max(0);
        cx = cx.min(max_x);
        cy = cy.min(max_y);
        (cx, cy)
    }

    fn mouse(&self, kind: u32, x: i32, y: i32, key_flags: u32, wheel: i32) {
        if self.mouse_disabled {
            return;
        }
        let (x, y) = self.clamp(x, y);
        self.sender.send(CanvasEvent::Mouse { kind, x, y, key_flags, wheel });
    }

    /// Handles a key press: `vk` is the virtual key, `repeat` the repeat count, `mac` the modifier word.
    fn on_key_down(&self, vk: u32, repeat: u32, mac: u32) {
        if vk == 229 || self.keys_disabled {
            return;
        }
        // Non-printable keys up to VK 46 other than Delete send a key down;
        // Delete (46) sends a type-4 message first.
        let (extra, kind) = if vk.wrapping_sub(112) >= 15 && vk <= 46 {
            if (0x4000_0000_0000u64 >> vk) & 1 == 0 { (true, msg::KEY_DOWN) } else { (false, msg::CHARACTER) }
        } else {
            (true, msg::KEY_DOWN)
        };
        let key = match vk {
            96..=105 => vk - 48,
            109 => 189,
            110 => 190,
            111 => 191,
            _ => vk,
        };
        let flags = self.key_flags(mac);
        let first_kind = if (mac >> 8) & 0x10 == 0 { kind } else { msg::KEY_DOWN };
        self.sender.send(CanvasEvent::Key { kind: first_kind, key, key_flags: flags, repeat });
        let send_second = extra || (mac & 0x1000) >> 12 != 0;
        if !send_second {
            self.sender.send(CanvasEvent::Key { kind: msg::KEY_DOWN, key, key_flags: flags, repeat });
        }
    }

    /// Handles a key release: `vk` is passed through unchanged.
    fn on_key_up(&self, vk: u32, repeat: u32, mac: u32) {
        if vk == 229 || self.keys_disabled {
            return;
        }
        self.sender.send(CanvasEvent::Key { kind: msg::KEY_UP, key: vk, key_flags: self.key_flags(mac), repeat });
    }

    /// PostPseudoKeyEvent(old, new, mask, canvas, vk)
    fn pseudo_key(&self, old: u32, new: u32, mask: u32, vk: u32) {
        if (mask & old != 0) == (mask & new != 0) {
            return;
        }
        if mask & old != 0 {
            self.on_key_up(vk, 0, new);
        } else if mask & new != 0 {
            self.on_key_down(vk, 0, new);
        }
    }

    /// The pseudo key events for the change of the Mac modifier word since
    /// the last key event (VK 16/17/18/20), before the key's own message.
    fn sync_modifiers(&mut self) {
        let m = self.mods();
        if m != self.last_mods {
            let old = self.last_mods;
            self.pseudo_key(old, m, mac_mod::SHIFT, 16);
            self.pseudo_key(old, m, mac_mod::CONTROL, 17);
            self.pseudo_key(old, m, mac_mod::OPTION, 18);
            self.pseudo_key(old, m, mac_mod::ALPHA_LOCK, 20);
            self.last_mods = m;
        }
    }

    /// `SDL_SendKeyboardKey`'s modifier update for a scancode going down/up
    /// (caps and num lock follow the state macOS reports).
    fn update_mods_for_key(&mut self, sc: u32, down: bool) {
        if let Some(bit) = modifier_bit(sc) {
            if down {
                self.sdl_mods |= bit;
            } else {
                self.sdl_mods &= !bit;
            }
        } else if sc == 57 {
            if down {
                self.sdl_mods |= kmod::CAPS;
            } else {
                self.sdl_mods &= !kmod::CAPS;
            }
        } else if sc == 83 && down {
            self.sdl_mods ^= kmod::NUM;
        }
        self.publish();
    }

    /// One `SDL_KEYDOWN` / `SDL_KEYUP` through `SDLHandleEvent`: the modifier
    /// state already includes this key, the pseudo keys go first, then
    /// `OnKeyDown` / `OnKeyUp`.
    fn key_event(&mut self, sc: u32, down: bool) {
        if down {
            self.pressed.insert(sc);
        } else {
            self.pressed.remove(&sc);
        }
        self.update_mods_for_key(sc, down);
        let vk = vk_for_scancode(sc);
        self.sync_modifiers();
        let mods = self.mods();
        if down {
            self.on_key_down(vk, 0, mods);
        } else {
            self.on_key_up(vk, 0, mods);
        }
    }

    /// `ModifiersChanged`: winit reports it after the modifier key's own
    /// event; used only to resynchronise (a modifier changed while the
    /// window had no focus).
    fn resync_mods(&mut self, shift: bool, ctrl: bool, alt: bool, gui: bool) {
        let mut m = self.sdl_mods;
        for (on, mask, left) in [
            (shift, kmod::SHIFT, kmod::LSHIFT),
            (ctrl, kmod::CTRL, kmod::LCTRL),
            (alt, kmod::ALT, kmod::LALT),
            (gui, kmod::GUI, kmod::LGUI),
        ] {
            if !on {
                m &= !mask;
            } else if m & mask == 0 {
                m |= left;
            }
        }
        if m != self.sdl_mods {
            self.sdl_mods = m;
            self.publish();
            self.sync_modifiers();
        }
    }

    fn logical(&self, x: f64, y: f64) -> (i32, i32) {
        let (mut x, mut y) = (x / self.scale, y / self.scale);
        if let Some((ww, wh)) = self.window {
            x = x * f64::from(self.size.0) / ww;
            y = y * f64::from(self.size.1) / wh;
        }
        (i32::from((x.trunc_sat::<i32>()).trunc::<i16>()), i32::from((y.trunc_sat::<i32>()).trunc::<i16>()))
    }

    /// Translates one window event; returns true when the window should close.
    pub fn handle(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CloseRequested => {
                // SDL_QUIT → MacRequestQuit (the canvas queue's quit handler).
                self.sender.send(CanvasEvent::Quit);
                return true;
            }
            WindowEvent::Resized(sz) => {
                // The Mac canvas never posts a resize (kind 5) and its area is the mode's
                // (B0395): the window's size only scales the positions.
                self.set_window_points((f64::from(sz.width) / self.scale, f64::from(sz.height) / self.scale));
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.set_scale(*scale_factor);
            }
            WindowEvent::Focused(on) => {
                if !*on {
                    // Losing focus releases every key still down, in scancode order.
                    let keys: Vec<u32> = self.pressed.iter().copied().collect();
                    for sc in keys {
                        self.key_event(sc, false);
                    }
                    self.pinch_active = false;
                    self.rotation_active = false;
                    self.pinch.feed(0.0, GesturePhase::Ended);
                    self.rotation.feed(0.0, GesturePhase::Ended);
                }
                // OnActivate(active): kind = (active == 0) | 2
                self.sender.send(CanvasEvent::Canvas {
                    kind: if *on { canvas_kind::ACTIVATE } else { canvas_kind::DEACTIVATE },
                });
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.resync_mods(s.shift_key(), s.control_key(), s.alt_key(), s.super_key());
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let sc = match event.physical_key {
                    PhysicalKey::Code(c) => scancode(c),
                    PhysicalKey::Unidentified(_) => 0,
                };
                self.keyboard_input(sc, event.state == ElementState::Pressed, event.text.as_deref());
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = self.logical(position.x, position.y);
                self.cursor_moved_logical(x, y);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_input(*button, *state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => self.mouse_wheel_lines(f64::from(*x), f64::from(*y)),
                // winit's PixelDelta is scrollingDelta in physical pixels; scale to canvas points
                // when the window size differs from the canvas mode (full screen / scaled window).
                MouseScrollDelta::PixelDelta(p) => {
                    let (mut dx, mut dy) = (p.x / self.scale, p.y / self.scale);
                    if let Some((ww, wh)) = self.window {
                        dx = dx * f64::from(self.size.0) / ww;
                        dy = dy * f64::from(self.size.1) / wh;
                    }
                    self.trackpad_scroll(dx, dy, gesture_phase(*phase));
                }
            },
            WindowEvent::PinchGesture { delta, phase, .. } => self.trackpad_pinch(*delta, gesture_phase(*phase)),
            WindowEvent::RotationGesture { delta, phase, .. } => {
                self.trackpad_rotation(f64::from(*delta), gesture_phase(*phase));
            }
            _ => {}
        }
        false
    }

    // The steps of [`WinitInput::handle`], public so input that does not come from winit (the
    // test kernel's UI crawler, crates/av-test/src/ui.rs) takes the same translation into canvas
    // events as a real window event. Not part of the original (they are SDL's own
    // SDL_SendKeyboardKey / SDL_SendMouseMotion / SDL_SendMouseButton entry points there).

    /// One key going down or up (`sc`: SDL scancode / USB HID usage), then, when down, its
    /// text (`SDL_TEXTINPUT`).
    pub fn keyboard_input(&mut self, sc: u32, down: bool, text: Option<&str>) {
        self.key_event(sc, down);
        // SDL_TEXTINPUT: OnChar per byte of the UTF-8 text. Cocoa
        // inserts no text for command-key equivalents, and SDL drops
        // control characters, so neither command nor control text
        // reaches the game.
        if down
            && !self.keys_disabled
            && let Some(text) = text
            && text_reaches_game(self.mods(), text, cfg!(windows))
        {
            let flags = self.key_flags(self.mods());
            for b in text.as_bytes() {
                if *b >= 0x20 && *b != 0x7F {
                    self.sender.send(CanvasEvent::Key {
                        kind: msg::CHARACTER,
                        key: i32::from((*b).cast_signed()).cast_unsigned(),
                        key_flags: flags,
                        repeat: 0,
                    });
                }
            }
        }
    }

    /// The cursor moved to (x, y) in logical canvas pixels.
    pub fn cursor_moved_logical(&mut self, x: i32, y: i32) {
        self.cursor = (x, y);
        let f = self.move_flags(self.mods());
        self.mouse(msg::MOUSE_MOVE, x, y, f, 0);
    }

    /// A mouse button pressed or released at the last cursor position.
    pub fn mouse_input(&mut self, button: MouseButton, pressed: bool) {
        let (x, y) = self.cursor;
        let bit = match button {
            MouseButton::Left => mouse_mask::LEFT,
            MouseButton::Middle => mouse_mask::MIDDLE,
            MouseButton::Right => mouse_mask::RIGHT,
            _ => 0,
        };
        // Every button other than the right one takes the left path. Command + left is the fake right button.
        if pressed {
            self.mouse |= bit;
            self.publish();
            let mut right = button == MouseButton::Right;
            if button == MouseButton::Left && self.mods() & mac_mod::CMD != 0 {
                self.fake_right = true;
                right = true;
            }
            let f = self.key_flags(self.mods());
            if right {
                self.buttons |= 2;
                self.mouse(msg::MOUSE_DOWN_R, x, y, f, 0);
            } else {
                self.buttons |= 1;
                self.mouse(msg::MOUSE_DOWN_L, x, y, f, 0);
            }
        } else {
            self.mouse &= !bit;
            self.publish();
            let mut right = button == MouseButton::Right;
            if button == MouseButton::Left && self.fake_right {
                self.fake_right = false;
                right = true;
            }
            let f = self.key_flags(self.mods());
            if right {
                self.buttons &= !2;
                self.mouse(msg::MOUSE_UP_R, x, y, f, 0);
            } else {
                self.buttons &= !1;
                self.mouse(msg::MOUSE_UP_L, x, y, f, 0);
            }
        }
    }

    /// A wheel turn of (dx, dy) lines.
    pub fn mouse_wheel_lines(&mut self, dx: f64, dy: f64) {
        // Cocoa_HandleMouseWheel rounds away from zero and still posts
        // when only x moved (the game then sees delta 0).
        let away = |v: f64| if v > 0.0 { v.ceil() } else { v.floor() };
        // A NaN or infinite delta would stay in the residue for good, so it is dropped.
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        // A whole-notch turn (a mouse wheel click) stays 1:1; the fractional turns of a precision
        // touchpad add up until they make a whole line.
        let lines = if dy.fract() == 0.0 {
            self.scroll_residue = 0.0;
            away(dy).trunc_sat::<i32>()
        } else {
            if self.scroll_residue * dy < 0.0 {
                self.scroll_residue = 0.0;
            }
            self.scroll_residue += dy;
            let whole = self.scroll_residue.trunc();
            self.scroll_residue -= whole;
            if whole == 0.0 && dx == 0.0 {
                return;
            }
            whole.trunc_sat::<i32>()
        };
        let scaled = lines.saturating_mul(120 * 100);
        let delta = if scaled > 119_999 { 100 } else { scaled / 120 };
        let (x, y) = self.cursor;
        let f = self.key_flags(self.mods());
        self.mouse(msg::MOUSE_WHEEL, x, y, f, delta);
    }

    /// A trackpad two-finger scroll of (dx, dy) logical points (precise `PixelDelta` only; mouse
    /// wheels take [`Self::mouse_wheel_lines`]): one [`Gesture::Scroll`] at the cursor. Platform
    /// plumbing (see [`crate::platform::Gesture`]).
    pub fn trackpad_scroll(&mut self, dx: f64, dy: f64, phase: GesturePhase) {
        if self.mouse_disabled || self.pinch_active || self.rotation_active {
            return;
        }
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0 && phase == GesturePhase::Moved) {
            return;
        }
        let (x, y) = self.clamp(self.cursor.0, self.cursor.1);
        let key_flags = self.key_flags(self.mods());
        self.sender.send(CanvasEvent::Gesture(Gesture::Scroll { x, y, key_flags, dx, dy, phase }));
    }

    /// A trackpad pinch of `delta` (`NSEvent` magnification): every [`PINCH_PER_ZOOM_STEP`] is one
    /// zoom level ([`Gesture::Zoom`], spreading apart zooms in). Platform plumbing.
    pub fn trackpad_pinch(&mut self, delta: f64, phase: GesturePhase) {
        self.pinch_active = phase != GesturePhase::Ended;
        let steps = self.pinch.feed(delta, phase);
        if steps != 0 && !self.mouse_disabled {
            let (x, y) = self.clamp(self.cursor.0, self.cursor.1);
            self.sender.send(CanvasEvent::Gesture(Gesture::Zoom { x, y, steps }));
        }
    }

    /// A trackpad rotation of `degrees` (counter-clockwise > 0): every
    /// [`ROTATION_DEGREES_PER_STEP`] is one quarter turn ([`Gesture::Rotate`]). Platform plumbing.
    pub fn trackpad_rotation(&mut self, degrees: f64, phase: GesturePhase) {
        self.rotation_active = phase != GesturePhase::Ended;
        let steps = self.rotation.feed(degrees, phase);
        if steps != 0 && !self.mouse_disabled {
            let (x, y) = self.clamp(self.cursor.0, self.cursor.1);
            self.sender.send(CanvasEvent::Gesture(Gesture::Rotate { x, y, steps }));
        }
    }

    /// The last cursor position (logical canvas pixels).
    pub fn cursor(&self) -> (i32, i32) {
        self.cursor
    }
}

#[cfg(test)]
mod tests;
