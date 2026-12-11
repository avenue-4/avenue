//! Multi-line text edit control. Text is stored as bytes in the framework code page (8 = UTF-8 on the Mac), and a line-start table is rebuilt by word-wrapping against the font's fit-to-width calculation.
//! It tracks an insertion position with a selection, a blinking caret driven by a callback timer that posts a message to the window, mouse selection with drag scrolling, clipboard access, undo/redo records, optional scrollbars, password and single-line modes, and notifications to the notification target.
//! The state lives in [`WinTextEditData`]. Its behaviour takes `this: &dyn WinTextEditInterface` (the most derived object) wherever a virtual call is needed, because the IME composition control derives from this one.
//! [`WinTextEditInterface`] is the text edit interface, in slot order, followed by the extra methods only the base control adds: scrolling left and right, advancing by a composed character, playing a sound, and member initialisation.
//! [`WinTextEdit`] is the concrete class. A derived class embeds `Window` and [`WinTextEditData`], forwards the window methods it does not override to the data methods, implements [`WinTextEditInterface`], and registers itself with [`register_text_edit_class`].
//! Modifier keys are read through [`set_sdl_mod_state_hook`]: Ctrl drives clipboard, undo and Home/End/word moves, and caps lock is read on the Mac key-state path. The clipboard service is set with [`set_clipboard_manager_service`]. Scrollbars are reached through [`WinScrollbarOps`].

mod editing;
mod input;
mod layout;
mod paint;
pub mod props;
pub mod string_helpers;
pub mod timer;

pub use props::{interpret_properties, prop};

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::ids;
use crate::message::Message;
use crate::rz::CallbackTimer;
use crate::script_props;
use crate::services;
use crate::types::Color;
use crate::win::{self, WinInterface, WinRef, Window, base};

use framework::cast::*;
pub use timer::Timer;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(588913752, `CreateWinTextEdit`).
pub const CLSID_GZWIN_TEXT_EDIT: u32 = ids::CLSID_GZWIN_TEXT_EDIT;
/// Queries for the text edit interface ID, which resolves to [`WinTextEditInterface`].
pub const IID_IGZWINTEXTEDIT: u32 = ids::IID_IGZWINTEXTEDIT;
/// Interface ID of the scrollbar control. Scrollbar creation asks the component manager for this interface ID, paired with class ID 1630689838.
pub const IID_IGZWINSCROLLBAR: u32 = ids::IID_IGZWINSCROLLBAR;

/// `CreateWinTextEdit`: `new WinTextEdit(4607)`.
pub const DIRECTOR_CTOR_FLAGS: u32 = 4607;

/// Bits of the edit flag word. Names match the UI script vocabulary for text edit controls.
pub mod flag {
    /// Keys and mouse edit the text; otherwise clicks only notify.
    pub const EDITABLE: u32 = 0x1;
    /// Word wrap at the visible width (clears HSCROLLBAR).
    pub const WRAPPED: u32 = 0x2;
    /// Horizontal scrollbar when the longest line is wider than the view.
    pub const HSCROLLBAR: u32 = 0x4;
    /// Vertical scrollbar when there are more lines than visible.
    pub const VSCROLLBAR: u32 = 0x8;
    /// Outline drawn while focused (outline colour, index 8).
    pub const OUTLINE: u32 = 0x10;
    /// Background filled (or the background image drawn).
    pub const OPAQUE: u32 = 0x20;
    /// The caret blinks while visible and editable.
    pub const CARET_VISIBLE: u32 = 0x40;
    /// The Insert key toggles OVERWRITE.
    pub const ALLOW_INSERT: u32 = 0x80;
    /// Undo/redo records are kept.
    pub const ALLOW_UNDO: u32 = 0x100;
    /// One line: newlines are removed, Return is not inserted, the view
    /// scrolls by characters.
    pub const SINGLE_LINE: u32 = 0x200;
    /// Return sends [`super::notify::KEY`] (p2 = 13).
    pub const NOTIFY_ON_RETURN: u32 = 0x400;
    /// Text changes send [`super::notify::CHANGED`]; Up/Down on a
    /// non-multi-line edit send [`super::notify::KEY`].
    pub const NOTIFY_ON_CHANGE: u32 = 0x800;
    /// Ctrl+C/X/V use the clipboard.
    pub const ENABLE_CLIPBOARD: u32 = 0x1000;
    /// The text is shown as password characters (forces `SINGLE_LINE`).
    pub const PASSWORD_MODE: u32 = 0x2000;
    /// Typing replaces the character after the caret (SetInsertMode(false),
    /// the Insert key).
    pub const OVERWRITE: u32 = 0x4000;
    /// Losing the focus sends [`super::notify::KILL_FOCUS`].
    pub const NOTIFY_ON_LOST_FOCUS: u32 = 0x8000;
    /// The selection is painted even without the focus.
    pub const SHOW_SELECTION_UNFOCUSED: u32 = 0x1_0000;
    /// Getting the focus sends [`super::notify::SET_FOCUS`].
    pub const NOTIFY_ON_SET_FOCUS: u32 = 0x20000;
}

/// WinTextEdit ctor flags 4607 after `SetFlags`' adjustments: WRAPPED
/// clears HSCROLLBAR, so the stored word is 4603.
pub const DEFAULT_FLAGS: u32 = 4603;

/// Message types the text edit sends to its notification target with
/// SendMsg(target, code, WinTextEditInterface*, p2, p3); p1 is the edit (its
/// window handle here).
pub mod notify {
    /// 0x9B1552D5: a key: Return (p2 = 13) with `NOTIFY_ON_RETURN`, Up (38) and
    /// Down (40) on a single-line or read-only edit with `NOTIFY_ON_CHANGE`.
    pub const KEY: u32 = 0x9B15_52D5;
    /// 0x9B1552D6: left button down on a read-only edit (p2 = x, p3 = y).
    pub const MOUSE_DOWN_L: u32 = 0x9B15_52D6;
    /// 0x9B1552D7: right button down on a read-only edit (p2 = x, p3 = y).
    pub const MOUSE_DOWN_R: u32 = 0x9B15_52D7;
    /// 0x9B1552D8: the text changed (typing/deleting with
    /// `NOTIFY_ON_CHANGE`, `SetText` with notify).
    pub const CHANGED: u32 = 0x9B15_52D8;
    /// 0x9B1552D9: focus lost (`NOTIFY_ON_LOST_FOCUS`).
    pub const KILL_FOCUS: u32 = 0x9B15_52D9;
    /// 0x9B1552DA: focus gained (`NOTIFY_ON_SET_FOCUS`).
    pub const SET_FOCUS: u32 = 0x9B15_52DA;
}

/// `CaretTimerCallback` posts this to the edit (0x631B56CC); `DoMessage`
/// toggles the caret while the edit has the focus.
pub const MSG_CARET_BLINK: u32 = 0x631B_56CC;
/// `ScrollTimerCallback` posts this to the edit (0x631B56CD); `DoMessage` runs
/// `DoCursorScroll`.
pub const MSG_CURSOR_SCROLL: u32 = 0x631B_56CD;
/// `DoMessage`: a type-3 message whose p1 is this code comes from a
/// scrollbar; p2 = 0 vertical, 1 horizontal (the IDs `AddScrollBar` gives).
pub const SCROLLBAR_NOTIFICATION: u64 = 0x8871_13A3;
/// `AddScrollBar`: CreateScrollbar(0, 2, 0, 100, 0) for the vertical bar.
pub const VSCROLLBAR_ID: u32 = 0;
/// `AddScrollBar`: CreateScrollbar(1, 1, 0, 100, 0) for the horizontal bar.
pub const HSCROLLBAR_ID: u32 = 1;
/// Orientation argument of `CreateScrollbar` for the vertical bar.
pub const VSCROLLBAR_ORIENTATION: i32 = 2;
/// Orientation argument of `CreateScrollbar` for the horizontal bar.
pub const HSCROLLBAR_ORIENTATION: i32 = 1;
/// The scroll timer period while dragging (StartPeriodic(100, null)).
pub const SCROLL_TIMER_PERIOD: u32 = 100;
/// Init / `SetFlags`: SetCursor(GetCursorManager()->GetCursor(3), false)
/// for an editable edit.
pub const EDIT_CURSOR_ID: u32 = 3;
/// Init / `SetFontStyle`: the system font asked for when the style is 0.
pub const FONT_DEFAULT: i32 = 1754676300;
/// Initialized to 42.
pub const DEFAULT_PASSWORD_CHAR: u8 = b'*';
/// Initialized to 5, with the field after it set to 0.
pub const DEFAULT_TEXT_GUTTER_X: u32 = 5;
/// Initialized to 0x4000.
pub const DEFAULT_MAX_UNDO_LEVELS: u32 = 16384;
/// Initialized to 500.
pub const DEFAULT_DOUBLE_CLICK_MS: u32 = 500;
/// Initialized to 1000 (the caret toggles every half).
pub const DEFAULT_CARET_PERIOD: u32 = 1000;
/// `SetCaretPeriod` clamps to 250..=10000.
pub const CARET_PERIOD_MIN: u32 = 250;
pub const CARET_PERIOD_MAX: u32 = 10000;
/// `RecalculateAll`: the line height without a font.
pub const NO_FONT_LINE_HEIGHT: u32 = 16;
/// The ctor's `memset_pattern16` of 0xFF000000 into the nine colours.
pub const COLOR_UNSET: u32 = 0xFF00_0000;
/// `ClearFontColor`'s value for the background indices (1, 3, 5, …).
pub const COLOR_CLEAR_BACKGROUND: u32 = 0x4000_0000;
/// ClearFontColor(4).
pub const COLOR_CLEAR_HIGHLIGHT_TEXT: u32 = 0xFFFF_FFFF;
/// `PlaySoundA`: EventCreate(5, 1532115876, &event, soundID, 0, 0, 0).
pub const SND_EVENT_CLASS: u32 = 5;
/// `PlaySoundA`: the IID argument of `EventCreate` (0x5B523BA4).
pub const IID_SND_EVENT: u32 = 1532115876;
/// The string in `string_0x210` is initialized here (nothing in the text edit reads it).
pub const STRING_0X210: &[u8] = b"-";

/// Indices of the nine colours the text edit stores.
pub mod color_idx {
    pub const TEXT: u32 = 0;
    pub const BACKGROUND: u32 = 1;
    pub const DISABLED_TEXT: u32 = 2;
    pub const DISABLED_BACKGROUND: u32 = 3;
    /// Selected text.
    pub const HIGHLIGHT_TEXT: u32 = 4;
    /// Selected text background (`DrawTextLine`'s second colour).
    pub const HIGHLIGHT_BACKGROUND: u32 = 5;
    pub const CARET: u32 = 6;
    /// Sets the highlight fill color: the selection rectangle.
    pub const HIGHLIGHT_FILL: u32 = 7;
    pub const OUTLINE: u32 = 8;
    pub const COUNT: usize = 9;
}

/// `PlaySoundA` slots (SetSoundID(slot, id), slot <= 3).
pub mod sound {
    /// Text changed by `RemoveBadCharacters` / `FixBadCharacterComposition`.
    pub const BAD_CHARACTERS: i32 = 0;
    /// An edit failed or was truncated (maximum text, nothing to delete).
    pub const EDIT_FAILED: i32 = 1;
    /// The caret hit a boundary.
    pub const BOUNDARY: i32 = 2;
    /// Undo/redo with nothing to undo/redo.
    pub const NOTHING_TO_UNDO: i32 = 3;
    pub const COUNT: usize = 4;
}

// ---------------------------------------------------------------------------
// Platform hooks: SDL modifier state, Mac GetKeyState
// ---------------------------------------------------------------------------

/// SDL2 `SDL_Keymod` bits the text edit tests (`SDL_GetModState() & 0xC0`).
pub mod kmod {
    pub const LSHIFT: u32 = 0x1;
    pub const RSHIFT: u32 = 0x2;
    pub const LCTRL: u32 = 0x40;
    pub const RCTRL: u32 = 0x80;
    pub const CTRL: u32 = 0xC0;
    pub const LALT: u32 = 0x100;
    pub const RALT: u32 = 0x200;
    pub const LGUI: u32 = 0x400;
    pub const RGUI: u32 = 0x800;
    pub const NUM: u32 = 0x1000;
    pub const CAPS: u32 = 0x2000;
}

thread_local! {
    static SDL_MOD_STATE: RefCell<Option<Rc<dyn Fn() -> u32>>> = const { RefCell::new(None) };
    static SDL_MOUSE_STATE: RefCell<Option<Rc<dyn Fn() -> u32>>> = const { RefCell::new(None) };
    static CLIPBOARD: RefCell<Option<Rc<dyn ClipboardManagerInterface>>> = const { RefCell::new(None) };
}

/// Installs the `SDL_GetModState` equivalent (the SDL2 modifier word, see
/// [`kmod`]). Without one the modifiers read as none.
pub fn set_sdl_mod_state_hook(f: Option<Rc<dyn Fn() -> u32>>) {
    let old = SDL_MOD_STATE.try_with(|s| std::mem::replace(&mut *s.borrow_mut(), f)).ok();
    drop(old);
}

/// Installs the `SDL_GetMouseState` equivalent (SDL button mask: 1 left,
/// 2 middle, 4 right), used by the Mac `GetKeyState` for VK 1/2/4.
pub fn set_sdl_mouse_state_hook(f: Option<Rc<dyn Fn() -> u32>>) {
    let old = SDL_MOUSE_STATE.try_with(|s| std::mem::replace(&mut *s.borrow_mut(), f)).ok();
    drop(old);
}

/// `SDL_GetModState()`
pub fn sdl_get_mod_state() -> u32 {
    let f = SDL_MOD_STATE.try_with(|s| s.borrow().clone()).ok().flatten();
    f.map_or(0, |f| f())
}

fn sdl_get_mouse_state() -> u32 {
    let f = SDL_MOUSE_STATE.try_with(|s| s.borrow().clone()).ok().flatten();
    f.map_or(0, |f| f())
}

/// Emulates the Mac `GetKeyState` call over SDL state. Virtual key codes 16, 17 and 18 (shift, control, option) are reported as pressed (0x8000, sign-extended) from SDL's shift, control and GUI modifier bits. Caps lock (20) and num lock (0x90) report the toggle bit (1). Codes 1, 2 and 4 come from SDL's mouse state. Any other key reports 0.
pub fn get_key_state(vk: i32) -> i16 {
    let down = |b: bool| if b { 0x8000u16.cast_signed() } else { 0 };
    match vk {
        1 => (((sdl_get_mouse_state() & 1) << 15).trunc::<u16>()).cast_signed(),
        2 => (((sdl_get_mouse_state() & 4) << 13).trunc::<u16>()).cast_signed(),
        4 => down(sdl_get_mouse_state() & 6 == 6),
        16 => down(sdl_get_mod_state() & 0x3 != 0),
        17 => down(sdl_get_mod_state() & 0xC0 != 0),
        18 => down(sdl_get_mod_state() & 0xC00 != 0),
        20 => ((sdl_get_mod_state() >> 13) & 1) as i16,
        0x90 => ((sdl_get_mod_state() >> 12) & 1) as i16,
        _ => 0,
    }
}

// ---------------------------------------------------------------------------
// ClipboardManagerInterface (service 669777917, IID 132907024)
// ---------------------------------------------------------------------------

/// The slots of ClipboardManagerInterface the text edit calls.
pub trait ClipboardManagerInterface {
    fn get_clipboard_text(&self, out: &mut Vec<u8>, clipboard: u32) -> bool;
    fn set_clipboard_text(&self, text: &[u8], replace: u8, clipboard: u32) -> bool;
}
framework::interface_id!(dyn ClipboardManagerInterface = IID_IGZCLIPBOARDMANAGER);

/// Service ID / IID Init asks GetFramework()->GetSystemService for.
pub const SERVICE_CLIPBOARD_MANAGER: u32 = 669777917;
pub const IID_IGZCLIPBOARDMANAGER: u32 = 132907024;

/// Installs GetSystemService(669777917, 132907024).
pub fn set_clipboard_manager_service(m: Option<Rc<dyn ClipboardManagerInterface>>) {
    let old = CLIPBOARD.try_with(|c| std::mem::replace(&mut *c.borrow_mut(), m)).ok();
    drop(old);
}

fn clipboard_manager_service() -> Option<Rc<dyn ClipboardManagerInterface>> {
    CLIPBOARD.try_with(|c| c.borrow().clone()).ok().flatten()
}

/// ClipboardManagerInterface over the framework's ClipboardManager port.
pub struct FrameworkClipboardManager(pub RefCell<framework::clipboard::ClipboardManager>);

/// Shared handle to the clipboard manager that the framework hosts as its system service. The single reference is kept for both the service's init and shutdown and for the text edits.
pub struct SharedClipboardManager(pub Rc<RefCell<framework::clipboard::ClipboardManager>>);

impl ClipboardManagerInterface for SharedClipboardManager {
    fn get_clipboard_text(&self, out: &mut Vec<u8>, clipboard: u32) -> bool {
        clipboard_get_text(&self.0, out, clipboard)
    }
    fn set_clipboard_text(&self, text: &[u8], replace: u8, clipboard: u32) -> bool {
        clipboard_set_text(&self.0, text, replace, clipboard)
    }
}

impl ClipboardManagerInterface for FrameworkClipboardManager {
    fn get_clipboard_text(&self, out: &mut Vec<u8>, clipboard: u32) -> bool {
        clipboard_get_text(&self.0, out, clipboard)
    }
    fn set_clipboard_text(&self, text: &[u8], replace: u8, clipboard: u32) -> bool {
        clipboard_set_text(&self.0, text, replace, clipboard)
    }
}

/// Reads the stored bytes of clipboard `id`. For id 0xFFFFFFFE, it reads the first clipboard that holds text.
fn clipboard_get_text(
    cell: &RefCell<framework::clipboard::ClipboardManager>,
    out: &mut Vec<u8>,
    clipboard: u32,
) -> bool {
    use framework::clipboard::CLIPBOARD_TEXT_TYPE;
    let m = cell.borrow();
    let bytes = |id: u32| m.get_clipboard(id).and_then(|c| c.get_data(CLIPBOARD_TEXT_TYPE)).map(|d| d.data().to_vec());
    let text =
        if clipboard == u32::MAX - 1 { m.get_clipboard_ids().into_iter().find_map(bytes) } else { bytes(clipboard) };
    match text {
        Some(t) => {
            *out = t;
            true
        }
        None => false,
    }
}

/// Stores the raw bytes as a text entry (type 0x67EC001D) in clipboard `id`. For 0xFFFFFFFF it writes to all clipboards, and in that case returns false.
fn clipboard_set_text(
    cell: &RefCell<framework::clipboard::ClipboardManager>,
    text: &[u8],
    replace: u8,
    clipboard: u32,
) -> bool {
    use framework::clipboard::{CLIPBOARD_TEXT_TYPE, ClipboardData};
    let mut m = cell.borrow_mut();
    let data = || ClipboardData::new(CLIPBOARD_TEXT_TYPE, text.to_vec());
    if clipboard == u32::MAX {
        for id in m.get_clipboard_ids() {
            if let Some(c) = m.get_clipboard_mut(id) {
                c.set_data(data(), replace != 0);
            }
        }
        return false;
    }
    match m.get_clipboard_mut(clipboard) {
        Some(c) => c.set_data(data(), replace != 0),
        None => false,
    }
}

// ---------------------------------------------------------------------------
// WinScrollbarInterface bridge
// ---------------------------------------------------------------------------

/// The scrollbar operations the text edit calls.
/// The window view of the scrollbar is the scrollbar window itself: the edit keeps the window
/// returned when the scrollbar was created and calls the window's size and area
/// operations on it directly.
pub trait WinScrollbarOps {
    fn set_value(&self, value: i32);
    fn get_value(&self) -> i32;
    fn set_min_max(&self, min: i32, max: i32);
    fn set_line_and_page_count(&self, lines: u32, pages: u32);
    fn image_setup(&self, rect: &Rect, image: Option<Rc<dyn BufferInterface>>, flags: i32);
}

/// The scrollbar operations of a window, when it is a scrollbar
/// ([`WinInterface::scrollbar_ops_face`]).
pub fn query_scrollbar(w: &dyn WinInterface) -> Option<&dyn WinScrollbarOps> {
    w.scrollbar_ops_face()
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

/// The caret's line, column and byte index, plus the selection: the anchor and the moving end. The selection query returns them in that order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InsertionPosition {
    pub line: u32,
    pub column: u32,
    pub index: u32,
    pub sel_start: u32,
    pub sel_end: u32,
}

/// Record of one undoable edit: the text it inserted (`insert_index`, `insert_len`), the text it removed (`text` at `remove_index`), and the insertion position before the edit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoRedoAction {
    pub inserted: bool,
    pub insert_index: u32,
    pub insert_len: u32,
    pub removed: bool,
    pub remove_index: u32,
    /// A string.
    pub text: Vec<u8>,
    pub pos: InsertionPosition,
}

// ---------------------------------------------------------------------------
// The data
// ---------------------------------------------------------------------------

thread_local! {
    /// RecalculateAll's function-static `nAlreadyHere`.
    static RECALCULATE_NESTING: Cell<i32> = const { Cell::new(0) };
}

/// The text edit fields after the window part.
pub struct WinTextEditData {
    st: RefCell<WinTextEditDataState>,
    /// The window handle (the `this` the timer callbacks post to).
    handle: u64,
    /// A string, which is also the caption.
    text: RefCell<Vec<u8>>,
    /// A string with one password character per glyph.
    password_text: RefCell<Vec<u8>>,
    /// A list of unsigned integers: the byte index each line starts at.
    lines: RefCell<Vec<u32>>,
    /// The bytes of a multi-byte character being typed.
    composing: RefCell<Vec<u8>>,
    /// A string ("-").
    string_0x210: RefCell<Vec<u8>>,
    background_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    undo: RefCell<Vec<UndoRedoAction>>,
    redo: RefCell<Vec<UndoRedoAction>>,
    /// Holds a counted reference to the font.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The scrollbar windows.
    v_scrollbar: RefCell<Option<WinRef>>,
    h_scrollbar: RefCell<Option<WinRef>>,
    v_scroll_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    h_scroll_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A timer (in milliseconds).
    click_timer: Timer,
    caret_timer: CallbackTimer,
    /// The drag-scroll timer and its running flag.
    scroll_timer: CallbackTimer,
    /// The clipboard manager, held with an added reference.
    clipboard: RefCell<Option<Rc<dyn ClipboardManagerInterface>>>,
}

/// Plain-data state of [`WinTextEditData`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinTextEditDataState {
    password_char: u8,
    /// The line, column, index, selection anchor and selection end.
    line: u32,
    column: u32,
    index: u32,
    sel_start: u32,
    sel_end: u32,
    flags: u32,
    /// The framework's current code page.
    code_page: i32,
    text_gutter_x: u32,
    text_gutter_y: u32,
    visible_width: u32,
    visible_height: u32,
    visible_lines: i32,
    first_visible_line: i32,
    /// The caret x kept across Up and Down (-1 means none).
    remembered_x: i32,
    /// Single-line horizontal scroll, in bytes.
    first_visible_char: i32,
    /// Multi-line horizontal scroll, in pixels.
    h_scroll_pixels: i32,
    /// True: draw the top-left third of the background as an edge; false: draw it tiled.
    background_edge: bool,
    max_undo_levels: u32,
    font_style: u32,
    /// Colors, packed as 0xAARRGGBB.
    colors: [u32; color_idx::COUNT],
    line_height: u32,
    max_text: u32,
    v_scroll_image_rect: Rect,
    h_scroll_image_rect: Rect,
    double_click_ms: u32,
    caret_period: u32,
    caret_on: bool,
    /// The sound IDs. The original constructor never initialised them; here they are 0.
    sound_ids: [u32; sound::COUNT],
}

impl WinTextEditDataState {
    /// Values a freshly constructed `WinTextEditData` starts with.
    fn new() -> Self {
        Self {
            password_char: 0,
            line: 0,
            column: 0,
            index: 0,
            sel_start: 0,
            sel_end: 0,
            flags: 0,
            code_page: 0,
            text_gutter_x: 0,
            text_gutter_y: 0,
            visible_width: 0,
            visible_height: 0,
            visible_lines: 0,
            first_visible_line: 0,
            remembered_x: 0,
            first_visible_char: 0,
            h_scroll_pixels: 0,
            background_edge: false,
            max_undo_levels: 0,
            font_style: 0,
            colors: [COLOR_UNSET; color_idx::COUNT],
            line_height: 0,
            max_text: 0,
            v_scroll_image_rect: Rect::new(0, 0, 0, 0),
            h_scroll_image_rect: Rect::new(0, 0, 0, 0),
            double_click_ms: 0,
            caret_period: 0,
            caret_on: false,
            sound_ids: [0; sound::COUNT],
        }
    }
}

impl WinTextEditData {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinTextEditDataState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinTextEditDataState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

impl WinTextEditData {
    /// Sets up the text edit part of a new control, run after the window base is constructed. It zeroes the members, sets the nine colours to 0xFF000000, creates the two callback timers, clears the flags, then initialises the member variables with `flags`. That call dispatches to this control's own version.
    pub fn new(win: &Window, flags: u32) -> WinTextEditData {
        let d = WinTextEditData {
            handle: win.handle(),
            text: RefCell::new(Vec::new()),
            password_text: RefCell::new(Vec::new()),
            st: RefCell::new(WinTextEditDataState::new()),
            lines: RefCell::new(Vec::new()),
            composing: RefCell::new(Vec::new()),
            string_0x210: RefCell::new(Vec::new()),
            background_image: RefCell::new(None),
            undo: RefCell::new(Vec::new()),
            redo: RefCell::new(Vec::new()),
            font: RefCell::new(None),
            v_scrollbar: RefCell::new(None),
            h_scrollbar: RefCell::new(None),
            v_scroll_image: RefCell::new(None),
            h_scroll_image: RefCell::new(None),
            click_timer: Timer::new(timer::units::MILLISECONDS),
            caret_timer: CallbackTimer::new(),
            scroll_timer: CallbackTimer::new(),
            clipboard: RefCell::new(None),
        };
        d.initialize_members(win, flags);
        d
    }

    /// Applies the field defaults. Sets the window fill colour to white (255, 255, 255) and clears font colours 0 through 5. Sets the timer unit to milliseconds, and sets 500 and 1000 for the double-click time and caret period. Installs the two timer callbacks and leaves the clipboard unset. Stores the flags only: the window is not yet initialised, so setting flags just stores the adjusted word.
    fn initialize_members(&self, win: &Window, flags: u32) {
        self.reset_members();
        win.set_fill_color_rgb3(255, 255, 255);
        for i in 0..=5 {
            self.clear_font_color(i);
        }
        self.finish_members();
        {
            let v = Self::adjusted_flags(flags);
            self.upd(|s| s.flags = v);
        };
    }

    /// Writes the default values of the text edit's own fields, in the order before the fill colour is set.
    fn reset_members(&self) {
        self.upd(|s| s.password_char = DEFAULT_PASSWORD_CHAR);
        {
            let v = string_helpers::get_current_framework_code_page();
            self.upd(|s| s.code_page = v);
        };
        *self.string_0x210.borrow_mut() = STRING_0X210.to_vec();
        self.upd(|s| s.text_gutter_x = DEFAULT_TEXT_GUTTER_X);
        self.upd(|s| s.text_gutter_y = 0);
        self.upd(|s| s.max_text = u32::MAX);
        self.upd(|s| s.visible_lines = 0);
        self.upd(|s| s.first_visible_line = 0);
        self.upd(|s| s.visible_width = 0);
        self.upd(|s| s.visible_height = 0);
        self.upd(|s| s.remembered_x = -1);
        self.upd(|s| s.first_visible_char = 0);
        self.upd(|s| s.h_scroll_pixels = 0);
        *self.background_image.borrow_mut() = None;
        self.upd(|s| s.background_edge = true);
        self.upd(|s| s.max_undo_levels = DEFAULT_MAX_UNDO_LEVELS);
        self.upd(|s| s.caret_on = false);
        let mut c = self.rd(|s| s.colors);
        c[color_idx::CARET as usize] = COLOR_UNSET;
        c[color_idx::OUTLINE as usize] = COLOR_UNSET;
        self.upd(|s| s.colors = c);
        self.upd(|s| s.line_height = 1);
        let old = self.font.borrow_mut().take();
        drop(old);
        self.upd(|s| s.font_style = 0);
        self.set_pos(InsertionPosition::default());
        *self.v_scrollbar.borrow_mut() = None;
        *self.h_scrollbar.borrow_mut() = None;
        *self.v_scroll_image.borrow_mut() = None;
        *self.h_scroll_image.borrow_mut() = None;
        {
            let v = Rect::new(0, 0, 0, 0);
            self.upd(|s| s.v_scroll_image_rect = v);
        };
        {
            let v = Rect::new(0, 0, 0, 0);
            self.upd(|s| s.h_scroll_image_rect = v);
        };
        let mut c = self.rd(|s| s.colors);
        c[color_idx::HIGHLIGHT_FILL as usize] = COLOR_UNSET;
        self.upd(|s| s.colors = c);
    }

    /// The tail of `InitializeMemberVariables` before `SetFlags`.
    fn finish_members(&self) {
        self.click_timer.set_units(timer::units::MILLISECONDS);
        self.upd(|s| s.double_click_ms = DEFAULT_DOUBLE_CLICK_MS);
        self.upd(|s| s.caret_period = DEFAULT_CARET_PERIOD);
        let h = self.handle;
        self.caret_timer.set_callback_function(Some(Box::new(move || input::caret_timer_callback(h))));
        self.scroll_timer.set_callback_function(Some(Box::new(move || input::scroll_timer_callback(h))));
        let old = self.clipboard.borrow_mut().take();
        drop(old);
    }

    /// Initialises the text edit's members. Clearing font colours and setting flags are virtual calls, so they go through `this` and reach the most derived control's versions.
    pub fn initialize_member_variables(&self, this: &dyn WinTextEditInterface, flags: u32) {
        self.reset_members();
        this.win().set_fill_color_rgb3(255, 255, 255);
        for i in 0..=5 {
            this.clear_font_color(i);
        }
        self.finish_members();
        this.set_edit_flags(flags);
    }

    /// Returns true for the text edit interface ID, and otherwise defers to the window's own check. Derived controls chain to this check through the class's [`win_interface_ids!`](crate::win_interface_ids) list.
    pub fn query_interface(iid: u32) -> bool {
        <WinTextEdit as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    // -- raw access (offsets in the field docs) ---------------------------

    /// The bytes of the edited content.
    pub fn text(&self) -> Vec<u8> {
        self.text.borrow().clone()
    }
    /// The password string, stored in `password_text`.
    pub fn password_text(&self) -> Vec<u8> {
        self.password_text.borrow().clone()
    }
    /// The password character.
    pub fn password_char(&self) -> u8 {
        self.rd(|s| s.password_char)
    }
    /// The line starts, stored in `lines`.
    pub fn lines(&self) -> Vec<u32> {
        self.lines.borrow().clone()
    }
    /// The insertion position.
    pub fn pos(&self) -> InsertionPosition {
        InsertionPosition {
            line: self.rd(|s| s.line),
            column: self.rd(|s| s.column),
            index: self.rd(|s| s.index),
            sel_start: self.rd(|s| s.sel_start),
            sel_end: self.rd(|s| s.sel_end),
        }
    }
    fn set_pos(&self, p: InsertionPosition) {
        self.upd(|s| s.line = p.line);
        self.upd(|s| s.column = p.column);
        self.upd(|s| s.index = p.index);
        self.upd(|s| s.sel_start = p.sel_start);
        self.upd(|s| s.sel_end = p.sel_end);
    }
    /// The edit flag word.
    pub fn flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }
    /// Writes the flag word without `SetFlags`' side effects (the original
    /// does `flags ^= 0x4000` for the Insert key, `SetInsertMode`,
    /// `SetOutlineUse`).
    pub fn set_flags_raw(&self, v: u32) {
        self.upd(|s| s.flags = v);
    }
    /// The code page, stored in `code_page`.
    pub fn code_page(&self) -> i32 {
        self.rd(|s| s.code_page)
    }
    /// The character being composed, stored in `composing`.
    pub fn composing(&self) -> Vec<u8> {
        self.composing.borrow().clone()
    }
    /// The string, stored in `string_0x210`.
    pub fn string_0x210(&self) -> Vec<u8> {
        self.string_0x210.borrow().clone()
    }
    pub fn visible_size(&self) -> (u32, u32) {
        (self.rd(|s| s.visible_width), self.rd(|s| s.visible_height))
    }
    pub fn visible_lines(&self) -> i32 {
        self.rd(|s| s.visible_lines)
    }
    pub fn remembered_x(&self) -> i32 {
        self.rd(|s| s.remembered_x)
    }
    pub fn first_visible_char(&self) -> i32 {
        self.rd(|s| s.first_visible_char)
    }
    pub fn h_scroll_pixels(&self) -> i32 {
        self.rd(|s| s.h_scroll_pixels)
    }
    /// The undo records, oldest first.
    pub fn undo_records(&self) -> Vec<UndoRedoAction> {
        self.undo.borrow().clone()
    }
    /// The redo records, oldest first.
    pub fn redo_records(&self) -> Vec<UndoRedoAction> {
        self.redo.borrow().clone()
    }
    /// The nine colours.
    pub fn colors(&self) -> [u32; color_idx::COUNT] {
        self.rd(|s| s.colors)
    }
    /// The font style.
    pub fn font_style_raw(&self) -> u32 {
        self.rd(|s| s.font_style)
    }
    /// The scrollbar windows.
    pub fn scrollbars(&self) -> (Option<WinRef>, Option<WinRef>) {
        (self.v_scrollbar.borrow().clone(), self.h_scrollbar.borrow().clone())
    }
    /// The double-click stopwatch, stored in `click_timer`.
    pub fn click_timer(&self) -> &Timer {
        &self.click_timer
    }
    pub fn double_click_ms(&self) -> u32 {
        self.rd(|s| s.double_click_ms)
    }
    pub fn caret_on(&self) -> bool {
        self.rd(|s| s.caret_on)
    }
    /// Sets the caret-on flag directly, without going through the caret logic. The IME composition's init turns the caret on this way.
    pub fn set_caret_on_raw(&self, on: bool) {
        self.upd(|s| s.caret_on = on);
    }
    /// The caret timer.
    pub fn caret_timer(&self) -> &CallbackTimer {
        &self.caret_timer
    }
    /// The drag-scroll timer.
    pub fn scroll_timer(&self) -> &CallbackTimer {
        &self.scroll_timer
    }
    /// The sound IDs.
    pub fn sound_ids(&self) -> [u32; sound::COUNT] {
        self.rd(|s| s.sound_ids)
    }
    /// The clipboard manager, stored in `clipboard`.
    pub fn clipboard(&self) -> Option<Rc<dyn ClipboardManagerInterface>> {
        self.clipboard.borrow().clone()
    }

    fn font_ref(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }

    fn text_len(&self) -> u32 {
        self.text.borrow().len().trunc::<u32>()
    }

    fn line_count(&self) -> usize {
        self.lines.borrow().len()
    }

    /// `lines[i]`; entries past the end read as 0 (the original reads the
    /// vector's stale storage, whose first entry is always 0).
    fn line_start(&self, i: u32) -> u32 {
        self.lines.borrow().get(i as usize).copied().unwrap_or(0)
    }

    fn color(&self, idx: u32) -> u32 {
        self.rd(|s| s.colors)[idx as usize]
    }
}

/// `font->GetStringWidth(text, len)`; without a font the original calls
/// through a null pointer, 0 here.
fn string_width(font: Option<&Rc<dyn FontInterface>>, text: &[u8], start: usize, len: u32) -> i32 {
    let Some(font) = font else { return 0 };
    let s = text.get(start..).unwrap_or(&[]);
    let n = (len as usize).min(s.len());
    font.get_string_width(&s[..n])
}

// ---------------------------------------------------------------------------
// WinTextEditInterface
// ---------------------------------------------------------------------------

/// The functions of the text edit interface, in slot order: the interface's own entry first,
/// then the entry for the same function in the main table, then the functions that exist only
/// in the main table.
/// Entries that are `WinInterface` functions: init ([`WinInterface::init`]) and shutdown ([`WinInterface::shutdown`]),
/// `set_area` ([`WinInterface::set_area`]), `set_fill_color` taking a native colour
/// ([`WinInterface::set_fill_color_native`]) and `set_fill_color` taking an `Color`
/// ([`WinInterface::set_fill_color`]).
pub trait WinTextEditInterface: WinInterface {
    /// The WinTextEdit data of the object.
    fn text_edit_data(&self) -> &WinTextEditData;
    /// `this` as the interface (what the methods of [`WinTextEditData`] take).
    fn as_igz_win_text_edit(&self) -> &dyn WinTextEditInterface;

    /// Returns this control viewed as an `WinInterface`.
    fn as_igz_win(&self) -> &dyn WinInterface {
        self.as_win()
    }
    framework::delegate! { to self.text_edit_data();
        /// Returns the text area as a rectangle.
        fn get_text_area(&self) -> Rect;
        /// Returns the current font, if any.
        fn get_font(&self) -> Option<Rc<dyn FontInterface>>;
    }
    /// Sets the font.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        self.text_edit_data().set_font(self.as_igz_win_text_edit(), font);
    }
    /// Sets the font style.
    fn set_font_style(&self, style: u32) -> bool {
        self.text_edit_data().set_font_style(self.as_igz_win_text_edit(), style)
    }
    /// Gets the font style. Returns None for style 0.
    fn get_font_style(&self) -> Option<u32> {
        self.text_edit_data().get_font_style()
    }
    /// Sets the font colour from a native value, at index 0.
    fn set_font_color(&self, native: u32) -> bool {
        self.text_edit_data().set_font_color(self.as_igz_win_text_edit(), native)
    }
    /// Sets the font colour at the given index from a native value.
    fn set_font_color_idx(&self, idx: u32, native: u32) -> bool {
        self.text_edit_data().set_font_color_idx(self.as_igz_win_text_edit(), idx, native)
    }
    /// Gets the font colour at the given index.
    fn get_font_color(&self, idx: u32) -> Option<u32> {
        self.text_edit_data().get_font_color(self.as_igz_win_text_edit(), idx)
    }
    framework::delegate! { to self.text_edit_data();
        /// Sets the colour at the given index.
        fn set_color(&self, idx: u32, color: Color) -> bool;
        /// Gets the colour at the given index.
        fn get_color(&self, idx: u32) -> Option<Color>;
        /// Clears the font colour at the given index.
        fn clear_font_color(&self, idx: u32) -> bool;
    }
    /// Sets the caret colour from a native value.
    fn set_caret_color(&self, native: u32) {
        self.text_edit_data().set_caret_color(self.as_igz_win_text_edit(), native);
    }
    /// Gets the caret colour.
    fn get_caret_color(&self) -> Option<u32> {
        self.text_edit_data().get_caret_color(self.as_igz_win_text_edit())
    }
    /// Gets the highlight fill colour.
    fn get_highlight_fill_color(&self) -> u32 {
        self.text_edit_data().get_highlight_fill_color(self.as_igz_win_text_edit())
    }
    /// Sets the highlight fill colour from a native value.
    fn set_highlight_fill_color(&self, native: u32) {
        self.text_edit_data().set_highlight_fill_color(self.as_igz_win_text_edit(), native);
    }
    /// Gets the background image and the bool flag returned with it.
    fn get_background_image(&self) -> (Option<Rc<dyn BufferInterface>>, bool) {
        self.text_edit_data().get_background_image()
    }
    /// Sets the background image and the edge flag.
    fn set_background_image(&self, image: Option<Rc<dyn BufferInterface>>, edge: bool) {
        self.text_edit_data().set_background_image(self.as_igz_win_text_edit(), image, edge);
    }
    fn scroll_line_up(&self) -> bool {
        self.text_edit_data().scroll_line_up(self.as_igz_win_text_edit())
    }
    fn scroll_line_down(&self) -> bool {
        self.text_edit_data().scroll_line_down(self.as_igz_win_text_edit())
    }
    fn scroll_to_start(&self) -> bool {
        self.text_edit_data().scroll_to_start(self.as_igz_win_text_edit())
    }
    fn scroll_to_end(&self) -> bool {
        self.text_edit_data().scroll_to_end(self.as_igz_win_text_edit())
    }
    fn scroll_page_up(&self) -> bool {
        self.text_edit_data().scroll_page_up(self.as_igz_win_text_edit())
    }
    fn scroll_page_down(&self) -> bool {
        self.text_edit_data().scroll_page_down(self.as_igz_win_text_edit())
    }
    fn get_maximum_text_to_allow(&self) -> u32 {
        self.text_edit_data().rd(|s| s.max_text)
    }
    fn set_maximum_text_to_allow(&self, max: u32) {
        self.text_edit_data().upd(|s| s.max_text = max);
    }
    fn get_first_visible_line(&self) -> i32 {
        self.text_edit_data().rd(|s| s.first_visible_line)
    }
    fn get_line_count(&self) -> u32 {
        self.text_edit_data().line_count().trunc::<u32>()
    }
    fn get_line_height(&self) -> u32 {
        self.text_edit_data().rd(|s| s.line_height)
    }
    fn set_outline_use(&self, on: bool, native: u32) {
        self.text_edit_data().set_outline_use(self.as_igz_win_text_edit(), on, native);
    }
    fn get_outline_use(&self) -> (bool, u32) {
        self.text_edit_data().get_outline_use(self.as_igz_win_text_edit())
    }
    fn get_text_gutter_x(&self) -> u32 {
        self.text_edit_data().rd(|s| s.text_gutter_x)
    }
    fn set_text_gutter_x(&self, v: u32) {
        self.text_edit_data().set_text_gutter_x(self.as_igz_win_text_edit(), v);
    }
    fn get_text_gutter_y(&self) -> u32 {
        self.text_edit_data().rd(|s| s.text_gutter_y)
    }
    fn set_text_gutter_y(&self, v: u32) {
        self.text_edit_data().set_text_gutter_y(self.as_igz_win_text_edit(), v);
    }
    fn resize_window_for_exact_line_heights(&self) -> bool {
        self.text_edit_data().resize_window_for_exact_line_heights(self.as_igz_win_text_edit())
    }
    /// Gets the text as bytes (the original returns the pointer).
    fn get_text(&self) -> Vec<u8> {
        self.text_edit_data().text()
    }
    fn get_text_length(&self) -> u32 {
        self.text_edit_data().text_len()
    }
    /// The text as a string (converted from the bytes; invalid UTF-8 is replaced).
    fn get_text_string(&self) -> String {
        String::from_utf8_lossy(&self.text_edit_data().text.borrow()).into_owned()
    }
    /// Copies at most `len` bytes (no terminator), `len` shrinks to the text length.
    fn get_text_into(&self, buf: &mut [u8], len: &mut u32) -> u32 {
        self.text_edit_data().get_text_into(buf, len)
    }
    /// Sets the text. `len` 0 means up to the first NUL.
    fn set_text(&self, text: &[u8], len: u32, notify: bool) -> bool {
        self.text_edit_data().set_text(self.as_igz_win_text_edit(), text, len, notify)
    }
    /// Sets the text from a string, passing its bytes and length to `set_text` with the same notify
    /// flag.
    fn set_text_string(&self, text: &str, notify: bool) -> bool {
        self.set_text(text.as_bytes(), text.len().trunc::<u32>(), notify)
    }
    /// The bytes inserted.
    fn insert_text(&self, text: &[u8], len: u32, index: u32) -> u32 {
        self.text_edit_data().insert_text(self.as_igz_win_text_edit(), text, len, index)
    }
    fn insert_text_at(&self, text: &[u8], len: u32, line: u32, column: u32) -> u32 {
        let (_, index) = self.get_index_from_line_and_column(line, column);
        self.insert_text(text, len, index)
    }
    fn remove_char(&self, index: u32, single: bool, removed: Option<&mut Vec<u8>>) -> bool {
        self.text_edit_data().remove_char(self.as_igz_win_text_edit(), index, single, removed)
    }
    /// The bytes removed.
    fn remove_text(&self, index: u32, count: u32, removed: Option<&mut Vec<u8>>) -> u32 {
        self.text_edit_data().remove_text(self.as_igz_win_text_edit(), index, count, removed)
    }
    fn remove_text_at(&self, line: u32, column: u32, count: u32, removed: Option<&mut Vec<u8>>) -> u32 {
        let (_, index) = self.get_index_from_line_and_column(line, column);
        self.remove_text(index, count, removed)
    }
    /// Removes from the first position, length |b - a|, and passes no string on.
    /// Unlike the original game, the removed text argument is dropped.
    fn remove_text_range(
        &self,
        line1: u32,
        column1: u32,
        line2: u32,
        column2: u32,
        removed: Option<&mut Vec<u8>>,
    ) -> u32 {
        let _ = removed;
        let (_, a) = self.get_index_from_line_and_column(line1, column1);
        let (_, b) = self.get_index_from_line_and_column(line2, column2);
        let count = if a <= b { b.wrapping_sub(a) } else { a.wrapping_sub(b) };
        self.remove_text(a, count, None)
    }
    /// The index, or 0xFFFFFFFF.
    fn find_text(&self, text: &[u8], len: u32, start: u32, forward: bool) -> u32 {
        self.text_edit_data().find_text(text, len, start, forward)
    }
    fn get_index_from_position(&self, x: i32, y: i32) -> u32 {
        self.text_edit_data().get_index_from_position(self.as_igz_win_text_edit(), x, y)
    }
    fn get_column_from_position(&self, line: u32, x: i32) -> u32 {
        self.text_edit_data().get_column_from_position(self.as_igz_win_text_edit(), line, x)
    }
    fn get_line_and_column_from_position(&self, x: i32, y: i32) -> (u32, u32) {
        self.text_edit_data().get_line_and_column_from_position(self.as_igz_win_text_edit(), x, y)
    }
    framework::delegate! { to self.text_edit_data();
        fn get_position_from_line_and_column(&self, line: u32, column: u32) -> (i32, i32);
        fn get_line_and_column_from_index(&self, index: u32) -> (u32, u32);
        /// False (and the index set to the text length) when the position is past the end.
        fn get_index_from_line_and_column(&self, line: u32, column: u32) -> (bool, u32);
        /// Bytes, including the newline.
        fn get_character_count_of_line(&self, line: u32) -> u32;
        /// Sets the insert mode.
        fn set_insert_mode(&self, insert: bool) -> bool;
    }
    /// Returns the insert mode.
    fn get_insert_mode(&self) -> bool {
        self.text_edit_data().rd(|s| s.flags) & flag::OVERWRITE == 0
    }
    /// Sets the insertion index.
    fn set_insertion_index(&self, index: u32) -> bool {
        self.text_edit_data().set_insertion_index(self.as_igz_win_text_edit(), index)
    }
    /// Returns the insertion index.
    fn get_insertion_index(&self) -> u32 {
        self.text_edit_data().rd(|s| s.index)
    }
    /// Sets the insertion line and column.
    fn set_insertion_line_and_column(&self, line: u32, column: u32) -> bool {
        self.text_edit_data().set_insertion_line_and_column(self.as_igz_win_text_edit(), line, column)
    }
    /// Returns the insertion line and column.
    fn get_insertion_line_and_column(&self) -> (u32, u32) {
        let d = self.text_edit_data();
        (d.rd(|s| s.line), d.rd(|s| s.column))
    }
    /// Moves the insertion position by the given number of characters.
    fn increment_insertion_position(&self, n: i32) {
        self.text_edit_data().increment_insertion_position(self.as_igz_win_text_edit(), n);
    }
    /// Moves the insertion position by the given number of words.
    fn increment_insertion_position_by_word(&self, n: i32) {
        self.text_edit_data().increment_insertion_position_by_word(self.as_igz_win_text_edit(), n);
    }
    /// Sets the caret blink period in milliseconds.
    fn set_caret_period(&self, ms: u32) -> bool {
        self.text_edit_data().set_caret_period(self.as_igz_win_text_edit(), ms)
    }
    /// Returns the caret blink period.
    fn get_caret_period(&self) -> u32 {
        self.text_edit_data().rd(|s| s.caret_period)
    }
    /// Returns the selection as (anchor, end),
    /// not ordered.
    fn get_selection(&self) -> (u32, u32) {
        let d = self.text_edit_data();
        (d.rd(|s| s.sel_start), d.rd(|s| s.sel_end))
    }
    /// Sets the selection from the anchor to the end.
    fn set_selection(&self, start: u32, end: u32) -> bool {
        self.text_edit_data().set_selection(self.as_igz_win_text_edit(), start, end)
    }
    /// Sets the flag `f`, calling `set_edit_flags(flags | f)` unless it is already set.
    fn set_edit_flag(&self, f: u32) {
        let flags = self.text_edit_data().rd(|s| s.flags);
        if flags & f == 0 {
            self.set_edit_flags(flags | f);
        }
    }
    /// Sets all the flags.
    fn set_edit_flags(&self, flags: u32) {
        self.text_edit_data().set_edit_flags(self.as_igz_win_text_edit(), flags);
    }
    /// Clears the flag `f`, calling `set_edit_flags(flags & !f)` when it is set.
    fn clear_edit_flag(&self, f: u32) {
        let flags = self.text_edit_data().rd(|s| s.flags);
        if flags & f != 0 {
            self.set_edit_flags(flags & !f);
        }
    }
    /// Returns whether a flag is set.
    fn is_edit_flag_set(&self, f: u32) -> bool {
        self.text_edit_data().rd(|s| s.flags) & f != 0
    }
    /// Returns the flags.
    fn get_edit_flags(&self) -> u32 {
        self.text_edit_data().rd(|s| s.flags)
    }
    /// Sets the maximum number of undo levels.
    fn set_max_undo_level_count(&self, n: u32) {
        self.text_edit_data().upd(|s| s.max_undo_levels = n);
    }
    /// Returns the maximum number of undo levels.
    fn get_max_undo_level_count(&self) -> u32 {
        self.text_edit_data().rd(|s| s.max_undo_levels)
    }
    /// Undoes the last change.
    fn undo(&self) -> bool {
        self.text_edit_data().undo(self.as_igz_win_text_edit())
    }
    /// Redoes the last undone change.
    fn redo(&self) -> bool {
        self.text_edit_data().redo(self.as_igz_win_text_edit())
    }
    /// Returns the vertical scroll bar image and its rect,
    /// true when there is an image.
    fn get_scroll_bar_image_vertical(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        let d = self.text_edit_data();
        (d.v_scroll_image.borrow().clone(), d.rd(|s| s.v_scroll_image_rect))
    }
    /// Returns the horizontal scroll bar image and its rect.
    fn get_scroll_bar_image_horizontal(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        let d = self.text_edit_data();
        (d.h_scroll_image.borrow().clone(), d.rd(|s| s.h_scroll_image_rect))
    }
    /// Sets the vertical scroll bar image and its rect.
    fn set_scroll_bar_image_vertical(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        self.text_edit_data().set_scroll_bar_image(true, image, rect)
    }
    /// Sets the horizontal scroll bar image and its rect.
    fn set_scroll_bar_image_horizontal(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        self.text_edit_data().set_scroll_bar_image(false, image, rect)
    }
    /// Sets the sound id for a slot.
    fn set_sound_id(&self, slot: i32, id: u32) -> bool {
        self.text_edit_data().set_sound_id(slot, id)
    }

    // -- virtuals of the main vtable that are not in WinTextEditInterface -----

    /// Initializes the member variables with the given flags.
    fn initialize_member_variables(&self, flags: u32) {
        self.text_edit_data().initialize_member_variables(self.as_igz_win_text_edit(), flags);
    }
    /// Scrolls left.
    fn scroll_left(&self) -> bool {
        self.text_edit_data().scroll_left(self.as_igz_win_text_edit())
    }
    /// Scrolls right.
    fn scroll_right(&self) -> bool {
        self.text_edit_data().scroll_right(self.as_igz_win_text_edit())
    }
    /// Moves the insertion position by the given number of composed characters.
    fn increment_insertion_position_by_composed_character(&self, n: i32) {
        self.text_edit_data().increment_insertion_position_by_composed_character(self.as_igz_win_text_edit(), n);
    }
    /// Plays the sound in the given slot.
    fn play_sound(&self, slot: i32) -> bool {
        self.text_edit_data().play_sound(slot)
    }
}
framework::interface_id!(dyn WinTextEditInterface = IID_IGZWINTEXTEDIT);

/// Implements the two plumbing methods of [`WinTextEditInterface`] for a type
/// whose [`WinTextEditData`] is reachable through the given field path.
#[macro_export]
macro_rules! impl_text_edit_plumbing {
    ($($field:ident).+) => {
        fn text_edit_data(&self) -> &$crate::controls::text_edit::WinTextEditData {
            &self.$($field).+
        }
        fn as_igz_win_text_edit(&self) -> &dyn $crate::controls::text_edit::WinTextEditInterface {
            self
        }
    };
}

// ---------------------------------------------------------------------------
// The concrete class
// ---------------------------------------------------------------------------

/// WinTextEdit (CLSID 588913752).
pub struct WinTextEdit {
    pub win: Window,
    pub edit: WinTextEditData,
}

impl WinTextEdit {
    /// Creates a text edit control with the given flags.
    pub fn new(flags: u32) -> WinTextEdit {
        let win = Window::new();
        let edit = WinTextEditData::new(&win, flags);
        WinTextEdit { win, edit }
    }
}

/// `new WinTextEdit(flags)`.
pub fn new_text_edit(flags: u32) -> Rc<WinTextEdit> {
    win::finish_new(WinTextEdit::new(flags))
}

impl WinInterface for WinTextEdit {
    // The interface lookup in its compare order (tools/sc4skel.py WinTextEdit --faces), then Window's.
    crate::win_interface_ids! { WinTextEdit { dyn WinTextEditInterface } }
    fn as_text_edit_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinTextEditInterface>> {
        Some(self)
    }
    fn set_font_face(&self) -> Option<&dyn crate::controls::gen_dlg::ControlSetFont> {
        Some(self)
    }
    fn text_edit_set_text_bytes_face(&self) -> Option<&dyn crate::controls::gen_dlg::TextEditSetTextBytes> {
        Some(self)
    }
    fn text_edit_set_text_face(&self) -> Option<&dyn crate::controls::utils::WinTextEditSetText> {
        Some(self)
    }
    fn grid_text_edit_face(&self) -> Option<&dyn crate::controls::grid::GridTextEdit> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::TextEdit(self))
    }
    crate::impl_win_plumbing!(win);

    framework::delegate! { to self.edit, hooks self;
        fn do_message(&self, m: &mut Message) -> bool;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32);
    }
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        self.edit.set_window_flag(self, mask, on)
    }
    fn show_window(&self) -> bool {
        self.edit.show_window(self)
    }
    fn get_caption(&self) -> String {
        self.edit.get_caption()
    }
    framework::delegate! { to self.edit, hooks self;
        fn set_caption(&self, caption: &str);
        fn on_paint(&self) -> bool;
        fn set_fill_color_native(&self, native: u32);
        fn set_fill_color(&self, c: Color) -> bool;
        fn on_character(&self, ch: i8) -> bool;
        fn on_key_down(&self, key: u32, flags: u32) -> bool;
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
        fn on_set_focus(&self, old: Option<&WinRef>) -> bool;
        fn on_kill_focus(&self, new: Option<&WinRef>) -> bool;
        fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_down_r(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool;
        fn on_mouse_wheel(&self, x: i32, y: i32, flags: u32, delta: i32) -> bool;
    }
    /// Only in Avenue (live play): see [`WinTextEditData::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        self.edit.paint_state(self, h)
    }
}

impl WinTextEditInterface for WinTextEdit {
    crate::impl_text_edit_plumbing!(edit);
}

impl Drop for WinTextEdit {
    /// `WinTextEdit::`~WinTextEdit (before Window's): Shutdown (the
    /// non-virtual WinTextEdit one), the timers' destructors (which stop
    /// them), the font release.
    fn drop(&mut self) {
        let this: &WinTextEdit = self;
        this.edit.destroy(this);
    }
}

// ---------------------------------------------------------------------------
// The interface lookup helpers
// ---------------------------------------------------------------------------

/// The interface lookup (588913751) as the interface: WinTextEdit or a derived class that declares
/// the face ([`win_interface_ids!`](crate::win_interface_ids)). This is what WinCombo, WinGrid's in-place
/// editor and `WinUtils::SetEditText` go through.
pub fn query_text_edit(w: &dyn WinInterface) -> Option<Rc<dyn WinTextEditInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_text_edit_win())
}

/// The concrete [`WinTextEdit`] behind a window, when the window is one.
pub fn as_text_edit(w: &dyn WinInterface) -> Option<&WinTextEdit> {
    crate::win_class_as!(w, TextEdit)
}

// ---------------------------------------------------------------------------
// COM registration
// ---------------------------------------------------------------------------

/// Factory used by the component director to create a text edit with the default flags 4607.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_text_edit() -> Option<WinObject> {
    Some(WinObject::Win(new_text_edit(DIRECTOR_CTOR_FLAGS)))
}

/// Registers the text edit class ID with its factory, and the property interpreter for the text edit interface ID.
pub fn register() {
    com::add_cls(CLSID_GZWIN_TEXT_EDIT, create_text_edit);
    script_props::register_interpreter(IID_IGZWINTEXTEDIT, interpret_properties);
}

/// Shared helpers for the submodules.
mod util {
    use super::*;

    /// Reports whether the window has its initialised flag (0x4000) set.
    pub fn is_initialized(this: &dyn WinTextEditInterface) -> bool {
        this.win().flags() & crate::flags::INITIALIZED != 0
    }

    /// Reports whether this control is the window with keyboard focus.
    pub fn has_focus(this: &dyn WinTextEditInterface) -> bool {
        this.win().wm().and_then(|m| m.get_focus()).is_some_and(|f| f.win().handle() == this.win().handle())
    }

    /// Reports whether the window is currently capturing the mouse.
    pub fn am_capturing(this: &dyn WinTextEditInterface) -> bool {
        this.win().wm().and_then(|m| m.get_capture()).is_some_and(|c| c.win().handle() == this.win().handle())
    }

    /// Sets mouse capture to this window.
    pub fn set_capture(this: &dyn WinTextEditInterface) {
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.set_capture(Some(&me));
        }
    }

    /// Releases mouse capture.
    pub fn release_capture(this: &dyn WinTextEditInterface) {
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.release_capture(Some(&me));
        }
    }

    /// Sends `code`, `p2` and `p3` to the notification target,
    /// with this control as the sender. A null target fails the window validity check.
    pub fn notify(this: &dyn WinTextEditInterface, code: u32, p2: u64, p3: u64) -> bool {
        match this.win().notification_target() {
            Some(t) => this.send_msg5(&t, code, this.win().handle(), p2, p3),
            None => false,
        }
    }

    /// Sets the cursor to the edit cursor, cursor 3 from the cursor manager.
    /// Unlike the original game, the cursor manager is checked before use.
    pub fn set_edit_cursor(this: &dyn WinTextEditInterface, editable: bool) {
        let c = if editable {
            this.win().wm().and_then(|m| m.get_cursor_manager()).and_then(|cm| cm.get_cursor(EDIT_CURSOR_ID))
        } else {
            None
        };
        this.set_cursor(c, false);
    }

    /// `this` as the Object the caret timer keeps alive while running.
    pub fn keep_alive(this: &dyn WinTextEditInterface) -> Option<crate::rz::KeepAlive> {
        this.win().this().map(crate::rz::KeepAlive::Win)
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinTextEditDataState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinTextEditDataState::new();
        assert_eq!(s.password_char, 0);
        assert_eq!(s.line, 0);
        assert_eq!(s.column, 0);
        assert_eq!(s.index, 0);
        assert_eq!(s.sel_start, 0);
        assert_eq!(s.sel_end, 0);
        assert_eq!(s.flags, 0);
        assert_eq!(s.code_page, 0);
        assert_eq!(s.text_gutter_x, 0);
        assert_eq!(s.text_gutter_y, 0);
        assert_eq!(s.visible_width, 0);
        assert_eq!(s.visible_height, 0);
        assert_eq!(s.visible_lines, 0);
        assert_eq!(s.first_visible_line, 0);
        assert_eq!(s.remembered_x, 0);
        assert_eq!(s.first_visible_char, 0);
        assert_eq!(s.h_scroll_pixels, 0);
        assert_eq!(s.background_edge, false);
        assert_eq!(s.max_undo_levels, 0);
        assert_eq!(s.font_style, 0);
        assert_eq!(s.line_height, 0);
        assert_eq!(s.max_text, 0);
        assert_eq!(s.double_click_ms, 0);
        assert_eq!(s.caret_period, 0);
        assert_eq!(s.caret_on, false);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinTextEditDataState::new());
        {
            let v = cell.borrow().password_char.clone();
            cell.borrow_mut().password_char = v;
        }
        {
            let v = cell.borrow().line.clone();
            cell.borrow_mut().line = v;
        }
        {
            let v = cell.borrow().column.clone();
            cell.borrow_mut().column = v;
        }
        {
            let v = cell.borrow().index.clone();
            cell.borrow_mut().index = v;
        }
        {
            let v = cell.borrow().sel_start.clone();
            cell.borrow_mut().sel_start = v;
        }
        {
            let v = cell.borrow().sel_end.clone();
            cell.borrow_mut().sel_end = v;
        }
        {
            let v = cell.borrow().flags.clone();
            cell.borrow_mut().flags = v;
        }
        {
            let v = cell.borrow().code_page.clone();
            cell.borrow_mut().code_page = v;
        }
        {
            let v = cell.borrow().text_gutter_x.clone();
            cell.borrow_mut().text_gutter_x = v;
        }
        {
            let v = cell.borrow().text_gutter_y.clone();
            cell.borrow_mut().text_gutter_y = v;
        }
        {
            let v = cell.borrow().visible_width.clone();
            cell.borrow_mut().visible_width = v;
        }
        {
            let v = cell.borrow().visible_height.clone();
            cell.borrow_mut().visible_height = v;
        }
        {
            let v = cell.borrow().visible_lines.clone();
            cell.borrow_mut().visible_lines = v;
        }
        {
            let v = cell.borrow().first_visible_line.clone();
            cell.borrow_mut().first_visible_line = v;
        }
        {
            let v = cell.borrow().remembered_x.clone();
            cell.borrow_mut().remembered_x = v;
        }
        {
            let v = cell.borrow().first_visible_char.clone();
            cell.borrow_mut().first_visible_char = v;
        }
        {
            let v = cell.borrow().h_scroll_pixels.clone();
            cell.borrow_mut().h_scroll_pixels = v;
        }
        {
            let v = cell.borrow().background_edge.clone();
            cell.borrow_mut().background_edge = v;
        }
        {
            let v = cell.borrow().max_undo_levels.clone();
            cell.borrow_mut().max_undo_levels = v;
        }
        {
            let v = cell.borrow().font_style.clone();
            cell.borrow_mut().font_style = v;
        }
        {
            let v = cell.borrow().colors.clone();
            cell.borrow_mut().colors = v;
        }
        {
            let v = cell.borrow().line_height.clone();
            cell.borrow_mut().line_height = v;
        }
        {
            let v = cell.borrow().max_text.clone();
            cell.borrow_mut().max_text = v;
        }
        {
            let v = cell.borrow().v_scroll_image_rect.clone();
            cell.borrow_mut().v_scroll_image_rect = v;
        }
        {
            let v = cell.borrow().h_scroll_image_rect.clone();
            cell.borrow_mut().h_scroll_image_rect = v;
        }
        {
            let v = cell.borrow().double_click_ms.clone();
            cell.borrow_mut().double_click_ms = v;
        }
        {
            let v = cell.borrow().caret_period.clone();
            cell.borrow_mut().caret_period = v;
        }
        {
            let v = cell.borrow().caret_on.clone();
            cell.borrow_mut().caret_on = v;
        }
        {
            let v = cell.borrow().sound_ids.clone();
            cell.borrow_mut().sound_ids = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
