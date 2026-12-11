//! The window that shows the string being composed. It is a single-line, read-only text edit with no gutters, built on [`WinTextEditData`] (the base `controls::text_edit` keeps for derived classes). It remembers the window that had focus when it opened. When that window answers as a text edit, the composition takes its font and colours and sits at its caret. It keeps the attribute of each composed character and underlines them after the edit's own painting.
//! Object model: the composition's own fields are [`WinIMECompositionData`]. The struct implements [`WinInterface`] (forwarding the overridden slots to the edit data, plus its own interface lookup, `DoMessage`, Init, Shutdown and `Paint`), [`WinTextEditInterface`] (via `impl_text_edit_plumbing!`, overriding `SetCaretColor`) and [`WinIMECompositionInterface`]. `controls::link` registers it in the text edit's cast registry (`text_edit::register_text_edit_class`), so `text_edit::query_text_edit` reaches it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::data::{IMECompositionStringData, convert_string_encoding_utf16};
use super::*;
use crate::controls::text_edit::{self, WinTextEditData, WinTextEditInterface, flag, string_helpers};
use crate::draw::FontInterface;
use crate::flags::PRIVATE_BUFFER;
use crate::message::{Message, msg};
use crate::rz::MessageTarget;
use crate::services;
use crate::types::Color;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Flags passed to the text edit base when the composition is constructed and when a composition starts.
pub const TEXT_EDIT_FLAGS: u32 = 0x11FF;
/// Init: SetFont(SystemFont(1754676300)) when the edit has no font.
pub const FONT_DEFAULT: i32 = 0x6896_3C4C;
/// `SetWindowPosition`: the position without a target window (MoveTo(2, 2))
/// and the start point handed to `WindowToWindowCoordinates` when the target
/// is not a text edit (0x200000002 on the stack).
pub const DEFAULT_POSITION: (i32, i32) = (2, 2);
/// `SetCompositionString`: SetW(2 * gutterX + string width + 4).
pub const WIDTH_PAD: i32 = 4;
/// `SetWindowPosition`: `SetH(GetH()` + 2) unless the language is Korean.
pub const HEIGHT_PAD: i32 = 2;
/// `Paint`: the underline sits `CharHeight` / 5 below the ascent
/// (`imulq 0xcccccccd; shrq $0x22`).
pub const UNDERLINE_DIVISOR: u32 = 5;
/// The composition flag word.
pub mod comp_flag {
    /// `SetCompositionFlags`: a change of bit 1 sets / clears the edit's
    /// OUTLINE (0x10) once initialised.
    pub const OUTLINE: u32 = 0x1;
}
/// The messages Init registers for (and Shutdown unregisters).
pub const REGISTERED_MESSAGES: [u32; 3] =
    [msg_type::COMPOSITION_STRING, msg_type::COMPOSITION_CARET, msg_type::COMPOSITION_POSITION];
/// The default underline colours (the constructor's two 8-byte -1 stores).
pub const DEFAULT_ATTRIBUTE_COLOR: u32 = 0xFFFF_FFFF;

/// The fields of WinIMEComposition after the WinTextEdit.
pub struct WinIMECompositionData {
    flags: Cell<u32>,
    /// The colours that `SetCompositionFontColor` was given for indices 0..=7 (nothing reads them).
    font_colors: Cell<[u32; 8]>,
    /// The window with the focus at Init (held with an added reference).
    target: RefCell<Option<WinRef>>,
    /// The text edit interface of the target (held with an added reference): the target window
    /// when it answers, the interface reached through `text_edit::query_text_edit`.
    target_edit: RefCell<Option<WinRef>>,
    /// The language of the last composition string.
    language: Cell<u32>,
    attributes: RefCell<Vec<u8>>,
    /// The underline colour of attributes 0..=3.
    attribute_colors: Cell<[u32; 4]>,
    /// The MessageTarget standing for the window with `MS()`.
    message_target: RefCell<Option<Rc<dyn MessageTarget>>>,
}

impl Default for WinIMECompositionData {
    fn default() -> Self {
        Self::new()
    }
}

impl WinIMECompositionData {
    /// Starts with the composition fields zeroed, an empty attribute vector, and all four underline colours set to 0xFFFFFFFF.
    pub fn new() -> Self {
        WinIMECompositionData {
            flags: Cell::new(0),
            font_colors: Cell::new([0; 8]),
            target: RefCell::new(None),
            target_edit: RefCell::new(None),
            language: Cell::new(0),
            attributes: RefCell::new(Vec::new()),
            attribute_colors: Cell::new([DEFAULT_ATTRIBUTE_COLOR; 4]),
            message_target: RefCell::new(None),
        }
    }

    pub fn flags(&self) -> u32 {
        self.flags.get()
    }
    pub fn font_colors(&self) -> [u32; 8] {
        self.font_colors.get()
    }
    pub fn target(&self) -> Option<WinRef> {
        self.target.borrow().clone()
    }
    /// The window that answered the text edit interface query.
    pub fn target_edit(&self) -> Option<WinRef> {
        self.target_edit.borrow().clone()
    }
    pub fn language(&self) -> u32 {
        self.language.get()
    }
    pub fn attributes(&self) -> Vec<u8> {
        self.attributes.borrow().clone()
    }
    pub fn attribute_colors(&self) -> [u32; 4] {
        self.attribute_colors.get()
    }

    fn set_attribute_color(&self, i: usize, c: u32) {
        let mut a = self.attribute_colors.get();
        a[i] = c;
        self.attribute_colors.set(a);
    }
}

// ---------------------------------------------------------------------------
// WinIMECompositionInterface
// ---------------------------------------------------------------------------

/// The IME composition interface. The methods that are the same functions as text edit methods come
/// from the supertrait: `AsWin` ([`WinTextEditInterface::as_igz_win`]), Init and Shutdown
/// ([`WinInterface::init`] / [`WinInterface::shutdown`]), `GetFont`, `SetFont`, `GetCaretColor`,
/// `SetCaretColor`, `GetCaretPeriod`, `SetCaretPeriod`, `GetOutlineUse`, `SetOutlineUse`,
/// `GetTextGutterX`, `SetTextGutterX`, `GetTextGutterY`, `SetTextGutterY`,
/// `ResizeWindowForExactLineHeights`, `GetText()`, `GetTextLength`, GetText(a string reference),
/// GetText(char*, unsigned&) (the [`WinTextEditInterface`] methods of those names), `DoMessage` and
/// `Paint` ([`WinInterface`]). The composition's own functions for all of them call the text edit
/// methods (or read the same fields), so the supertrait methods are what they run; `SetCaretColor`
/// is the exception (see the `WinTextEditInterface` impl).
pub trait WinIMECompositionInterface: WinTextEditInterface {
    /// The composition's fields.
    fn ime_composition(&self) -> &WinIMECompositionData;
    /// `self` as the interface (what `base::*` take).
    fn as_ime_composition_dyn(&self) -> &dyn WinIMECompositionInterface;

    /// Reads the composition font colour for an index.
    fn get_composition_font_color(&self, idx: i32) -> Option<u32> {
        base::get_composition_font_color(self.as_ime_composition_dyn(), idx)
    }
    /// Sets the composition font colour for an index.
    fn set_composition_font_color(&self, idx: i32, native: u32) -> bool {
        base::set_composition_font_color(self.as_ime_composition_dyn(), idx, native)
    }
    /// Sets a composition flag.
    fn set_composition_flag(&self, f: u32) {
        base::set_composition_flag(self.as_ime_composition_dyn(), f);
    }
    /// Sets composition flags.
    fn set_composition_flags(&self, f: u32) {
        base::set_composition_flags(self.as_ime_composition_dyn(), f);
    }
    /// Clears a composition flag.
    fn clear_composition_flag(&self, f: u32) {
        base::clear_composition_flag(self.as_ime_composition_dyn(), f);
    }
    /// Tells whether a composition flag is set.
    fn is_composition_flag_set(&self, f: u32) -> bool {
        self.ime_composition().flags.get() & f != 0
    }
    /// Returns the composition flags.
    fn get_composition_flags(&self) -> u32 {
        self.ime_composition().flags.get()
    }
    /// Sets the window position.
    fn set_window_position(&self) {
        base::set_window_position(self.as_ime_composition_dyn());
    }
    /// Sets the window colours.
    fn set_window_colors(&self) {
        base::set_window_colors(self.as_ime_composition_dyn());
    }
    /// Sets the composition string from the given data.
    fn set_composition_string(&self, string_data: Option<&IMECompositionStringData>) {
        base::set_composition_string(self.as_ime_composition_dyn(), string_data);
    }
    /// Sets the composition caret position from the given data.
    fn set_composition_caret_position(&self, string_data: Option<&IMECompositionStringData>) {
        base::set_composition_caret_position(self.as_ime_composition_dyn(), string_data);
    }
}
framework::interface_id!(dyn WinIMECompositionInterface = crate::controls::ime::IID_IGZWINIMECOMPOSITION);

/// The WinIMEComposition implementations; `this` is the most derived
/// object and every call the original makes through a vtable is a trait
/// call on it.
pub mod base {
    use super::*;

    /// Answers the interface IDs this class exposes: its own composition ID first, then the text edit's and the window's IDs. Derived classes whose query chains to this one rely on the [`win_interface_ids!`](crate::win_interface_ids) table.
    pub fn query_interface(iid: u32) -> bool {
        <WinIMEComposition as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// The window's MessageTarget for `MS()`, made the first time.
    fn message_target(this: &dyn WinIMECompositionInterface) -> Option<Rc<dyn MessageTarget>> {
        let d = this.ime_composition();
        if d.message_target.borrow().is_none() {
            let me = this.win().this()?;
            let t: Rc<dyn MessageTarget> = Rc::new(WinMessageTarget { win: Rc::downgrade(&me) });
            *d.message_target.borrow_mut() = Some(t);
        }
        d.message_target.borrow().clone()
    }

    /// The target's text edit interface (`target_edit`) for the duration of `f`.
    fn with_target_edit<R>(
        this: &dyn WinIMECompositionInterface,
        f: impl FnOnce(Option<&dyn WinTextEditInterface>) -> R,
    ) -> R {
        let w = this.ime_composition().target_edit.borrow().clone();
        let te = w.as_ref().and_then(|w| text_edit::query_text_edit(&**w));
        f(te.as_deref())
    }

    /// Initialises the composition. It sets the private-buffer flag, the fixed ID `0x0AC57ECE`, turns single-line on and outline on, turns editable off, sets the caret byte to 1, turns clipboard off and sets both text gutters to 0. When the edit has no font it uses the system font with ID 1754676300. It then initialises the text edit base.
    /// The focused window becomes the target, and the target edit too when it is a text edit. Colours and position are set and the mouse is captured. The composition subscribes to the composition string, caret and position notifications. Returns true once initialised.
    pub fn init(this: &dyn WinIMECompositionInterface) -> bool {
        if is_initialized(this.as_win()) {
            return true;
        }
        this.set_flag(PRIVATE_BUFFER, true);
        this.set_id(ID_COMPOSITION_WIN);
        this.set_edit_flag(flag::SINGLE_LINE);
        this.clear_edit_flag(flag::OUTLINE);
        this.clear_edit_flag(flag::EDITABLE);
        this.text_edit_data().set_caret_on_raw(true);
        this.clear_edit_flag(flag::ENABLE_CLIPBOARD);
        this.set_text_gutter_x(0);
        this.set_text_gutter_y(0);
        // Read directly.
        if this.text_edit_data().get_font().is_none()
            && let Some(wcm) = services::wcm()
        {
            let f = wcm.system_font(FONT_DEFAULT);
            this.set_font(f);
        }
        this.text_edit_data().init(this.as_igz_win_text_edit());
        let d = this.ime_composition();
        // `*(this + 0x10)`: the window manager of the window (no check in
        // the original).
        let focus = this.win().wm().and_then(|m| m.get_focus());
        let differs = match (&*d.target.borrow(), &focus) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if differs {
            let old = std::mem::replace(&mut *d.target.borrow_mut(), focus);
            drop(old);
        }
        let target = d.target.borrow().clone();
        if let Some(t) = target {
            let old = d.target_edit.borrow_mut().take();
            drop(old);
            if t.query_interface(IID_IGZWINTEXTEDIT) {
                *d.target_edit.borrow_mut() = Some(t);
            }
        }
        this.set_window_colors();
        this.set_window_position();
        set_capture(this.as_win());
        if let (Some(ms), Some(t)) = (services::ms(), message_target(this)) {
            for m in REGISTERED_MESSAGES {
                ms.add_notification(&t, m);
            }
        }
        true
    }

    /// Shuts the composition down once it has been initialised. It releases the mouse capture if held, returns focus to the target, releases the target and its edit, and unsubscribes the three notifications. It always then runs the text edit's shutdown and returns its result.
    pub fn shutdown(this: &dyn WinIMECompositionInterface) -> bool {
        if is_initialized(this.as_win()) {
            if am_capturing(this.as_win()) {
                release_capture(this.as_win());
            }
            let d = this.ime_composition();
            let target = d.target.borrow().clone();
            if let Some(t) = target {
                if let Some(wm) = this.win().wm() {
                    wm.set_focus(Some(&t));
                }
                let old = d.target.borrow_mut().take();
                drop(old);
            }
            let old = d.target_edit.borrow_mut().take();
            drop(old);
            let t = d.message_target.borrow().clone();
            if let (Some(ms), Some(t)) = (services::ms(), t) {
                for m in REGISTERED_MESSAGES {
                    ms.remove_notification(&t, m);
                }
            }
        }
        this.text_edit_data().shutdown(this.as_igz_win_text_edit())
    }

    /// Handles composition messages. `COMPOSITION_STRING` sets the string from the data and, when the language differs from the stored one, stores it and refreshes the colours. `COMPOSITION_POSITION` updates the window position. `CHARACTER` forwards to the target window when there is one and returns its result. `COMPOSITION_CARET` sets the caret position from the data. Other messages fall through to the window base's handler, not the text edit's, so the edit's caret and scroll messages are not handled.
    /// Messages without data skip the language check.
    pub fn do_message(this: &dyn WinIMECompositionInterface, m: &mut Message) -> bool {
        match m.msg_type {
            msg_type::COMPOSITION_STRING => {
                let data = composition_data_of(m);
                let snap = data.as_ref().map(|d| d.borrow().clone());
                this.set_composition_string(snap.as_ref());
                if let Some(data) = data {
                    let lang = data.borrow().language;
                    let d = this.ime_composition();
                    if d.language.get() != lang {
                        d.language.set(lang);
                        this.set_window_colors();
                    }
                }
            }
            msg_type::COMPOSITION_POSITION => this.set_window_position(),
            msg::CHARACTER => {
                let t = this.ime_composition().target.borrow().clone();
                if let Some(t) = t {
                    return t.do_message(m);
                }
            }
            msg_type::COMPOSITION_CARET => {
                let snap = composition_data_of(m).map(|d| d.borrow().clone());
                this.set_composition_caret_position(snap.as_ref());
            }
            _ => {}
        }
        win::base::do_message(this.as_win(), m)
    }

    /// Positions the window. Without a target it moves to (2, 2). With a target that is not a text edit, it moves to (2, 2) converted to the parent's coordinates. With a text edit, it copies that edit's font when it has one, then places the window at the edit's insertion point, clamped to the target's width and height and converted to parent coordinates.
    /// It then moves the window, resizes it for exact line heights and, unless the language is Korean, increases its height by 2.
    pub fn set_window_position(this: &dyn WinIMECompositionInterface) {
        let d = this.ime_composition();
        let target = d.target.borrow().clone();
        let (x, y) = match target {
            None => DEFAULT_POSITION,
            Some(t) => {
                // The window's parent pointer.
                let parent = this.win().parent();
                let (mut x, mut y, is_edit) = with_target_edit(this, |te| match te {
                    None => (DEFAULT_POSITION.0, DEFAULT_POSITION.1, false),
                    Some(te) => {
                        if let Some(f) = te.get_font() {
                            this.set_font(Some(f));
                        }
                        let (line, col) = te.get_insertion_line_and_column();
                        let (x, y) = te.get_position_from_line_and_column(line, col);
                        (x, y, true)
                    }
                });
                if is_edit {
                    if x > t.get_w() {
                        x = t.get_w();
                    }
                    if y > t.get_h() {
                        y = t.get_h();
                    }
                }
                t.window_to_window_coordinates(parent.as_ref(), &mut x, &mut y);
                (x, y)
            }
        };
        this.win_move_to(x, y);
        this.resize_window_for_exact_line_heights();
        if d.language.get() == LANGUAGE_KOREAN {
            return;
        }
        let h = this.get_h();
        this.set_h(h.wrapping_add(HEIGHT_PAD));
    }

    /// Sets the window's colours. The eight composition colours are black, white, black, white, black, white, red and grey. The underline colours are white, black, black and dark red (192/0/0), and the fill is white.
    /// With a target edit, colours 0 to 5 are copied from the edit. Colour 0 also underlines entries 1 and 2, and colour 1 underlines entry 0. The fill takes the target's fill colour. For Korean, colour 0 comes from the window's colour 4, and colour 1 and the fill come from its highlight fill colour.
    pub fn set_window_colors(this: &dyn WinIMECompositionInterface) {
        let d = this.ime_composition();
        let mk = |r: u8, g: u8, b: u8| this.make_fill_color(r, g, b);
        this.set_composition_font_color(0, mk(0, 0, 0));
        this.set_composition_font_color(1, mk(255, 255, 255));
        this.set_composition_font_color(2, mk(0, 0, 0));
        this.set_composition_font_color(3, mk(255, 255, 255));
        this.set_composition_font_color(4, mk(0, 0, 0));
        this.set_composition_font_color(5, mk(255, 255, 255));
        this.set_composition_font_color(6, mk(255, 0, 0));
        this.set_composition_font_color(7, mk(128, 128, 128));
        d.set_attribute_color(0, mk(255, 255, 255));
        d.set_attribute_color(1, mk(0, 0, 0));
        d.set_attribute_color(2, mk(0, 0, 0));
        d.set_attribute_color(3, mk(192, 0, 0));
        this.set_fill_color_native(mk(255, 255, 255));
        let target = d.target.borrow().clone();
        let has_edit = d.target_edit.borrow().is_some();
        if has_edit {
            // The local is never initialised in the original; a GetFontColor
            // that fails leaves the previous value (0 at first here).
            let mut c: u32 = 0;
            with_target_edit(this, |te| {
                let mut get = |i: u32| {
                    if let Some(v) = te.and_then(|te| te.get_font_color(i)) {
                        c = v;
                    }
                    c
                };
                let c0 = get(0);
                this.set_font_color_idx(0, c0);
                d.set_attribute_color(1, c0);
                d.set_attribute_color(2, c0);
                let c1 = get(1);
                this.set_font_color_idx(1, c1);
                d.set_attribute_color(0, c1);
                for i in 2..=5 {
                    let ci = get(i);
                    this.set_font_color_idx(i, ci);
                }
            });
            // Reads the fill colour of `target`. The original does not check the target here.
            if let Some(t) = &target {
                this.set_fill_color_native(t.get_fill_color_native());
            }
        }
        if d.language.get() != LANGUAGE_KOREAN {
            return;
        }
        let c4 = this.get_font_color(text_edit::color_idx::HIGHLIGHT_TEXT).unwrap_or(0);
        this.set_font_color_idx(0, c4);
        let hl = this.get_highlight_fill_color();
        this.set_font_color_idx(1, hl);
        this.set_fill_color_native(hl);
    }

    /// Sets the composition string. Null data does nothing. Otherwise the string is converted from UTF-16 to the native encoding, the width is set to twice the text gutter plus the font's string width plus 4, and the text is set without notifying.
    /// With attributes, the attribute vector is resized to the string length and filled from them, with any value of 4 or more stored as 0. The caret position is then updated.
    pub fn set_composition_string(
        this: &dyn WinIMECompositionInterface,
        string_data: Option<&IMECompositionStringData>,
    ) {
        let Some(string_data) = string_data else { return };
        if string_data.string.is_some() {
            let n = string_data.length as usize;
            let units: Vec<u16> = (0..n).map(|i| string_data.unit(i)).collect();
            let (_, s) = convert_string_encoding_utf16(&units, units.len().trunc::<u32>());
            // `movl 0x240(%r14)`: the gutter field (what GetTextGutterX
            // returns).
            let gx = this.get_text_gutter_x().cast_signed();
            let font = this.text_edit_data().get_font();
            let w = string_width(font.as_ref(), &s);
            this.set_w(w.wrapping_add(gx.wrapping_mul(2)).wrapping_add(WIDTH_PAD));
            // Sets the text with the flag off, whose body is the byte-slice text setter called
            // here: the string
            // can hold the bytes the encoding conversion makes for unpaired surrogates, which a
            // &str cannot.
            this.set_text(&s, s.len().trunc::<u32>(), false);
        }
        if string_data.attributes.is_some() {
            let d = this.ime_composition();
            let n = string_data.length as usize;
            let mut a = d.attributes.borrow_mut();
            a.resize(n, 0);
            for (i, slot) in a.iter_mut().enumerate() {
                let v = string_data.attribute(i);
                *slot = if v >= attr::LIMIT { 0 } else { v };
            }
        }
        this.set_composition_caret_position(Some(string_data));
    }

    /// Sets the insertion point from the caret character index. Null data does nothing. Otherwise the index is converted to a byte offset by stepping through characters with their length in code page -2, and that offset becomes the insertion index.
    pub fn set_composition_caret_position(
        this: &dyn WinIMECompositionInterface,
        string_data: Option<&IMECompositionStringData>,
    ) {
        let Some(string_data) = string_data else { return };
        let text = this.text_edit_data().text();
        let mut pos: u32 = 0;
        let mut i: u32 = 0;
        while i < string_data.caret {
            let len = text.len().trunc::<u32>();
            let at = text.get(pos as usize..).unwrap_or(&[]);
            pos = string_helpers::get_char_length(at, len.wrapping_sub(pos), -2).wrapping_add(pos);
            i += 1;
        }
        this.set_insertion_index(pos);
    }

    /// Paints the window. The text edit paints first; Korean needs nothing more. With attributes, it takes the font's character height and size above baseline, then for each attribute finds the character it belongs to by stepping through character lengths.
    /// A non-zero attribute is underlined from the character's start position to its start plus its advance width. The line sits at the ascent plus height / 5 below, or at the area's bottom minus 1 when that is not below the bottom coordinate. The offset is compared as unsigned against the coordinate. The line is offset by the draw area, uses the attribute's colour (slot 0 for values 4 and up), and is one line, or two lines one pixel apart for attribute 2. Returns true.
    /// Without a font the metrics are 0, and without a draw context nothing is drawn.
    pub fn on_paint(this: &dyn WinIMECompositionInterface) -> bool {
        this.text_edit_data().on_paint(this.as_igz_win_text_edit());
        let d = this.ime_composition();
        if d.language.get() == LANGUAGE_KOREAN {
            return true;
        }
        let font = this.text_edit_data().get_font();
        let h = font.as_ref().map_or(0, |f| f.char_height(&[])).cast_unsigned();
        let ascent = font.as_ref().map_or(0, |f| f.get_size_above_baseline()).cast_unsigned();
        let n = d.attributes.borrow().len().trunc::<i32>();
        if n <= 0 {
            return true;
        }
        let below = ascent.wrapping_add(h / UNDERLINE_DIVISOR);
        // The text does not change while the underlines are drawn (the
        // original reads the string header again for each character).
        let text = this.text_edit_data().text();
        let mut index: u32 = 0;
        for i in 0..n.wrap::<usize>() {
            let at = text.get(index as usize..).unwrap_or(&[]);
            let clen = string_helpers::get_char_length(at, (text.len().trunc::<u32>()).wrapping_sub(index), -2);
            let a = d.attributes.borrow().get(i).copied().unwrap_or(0);
            if a != 0 {
                let (line, col) = this.get_line_and_column_from_index(index);
                let (x, y) = this.get_position_from_line_and_column(line, col);
                let area = this.win().area_to_draw_to();
                let bottom = area.bottom.cast_unsigned();
                let off = if below < bottom { below } else { bottom.wrapping_sub(1) };
                let y = y.wrapping_add(off.cast_signed());
                let n_bytes = (clen as usize).min(at.len());
                let adv = font.as_ref().map_or(0, |f| f.get_advance_width(&at[..n_bytes]));
                let x2 = adv.wrapping_add(x).wrapping_add(area.left);
                let x = x.wrapping_add(area.left);
                let mut y1 = y.wrapping_add(area.top);
                let mut y2 = y1;
                let a = d.attributes.borrow().get(i).copied().unwrap_or(0);
                let lines = if a == attr::CONVERTED { 2 } else { 1 };
                let slot = if a < attr::LIMIT { a as usize } else { 0 };
                let color = d.attribute_colors.get()[slot];
                if let Some(dc) = this.win().draw_context_ref() {
                    dc.set_color(this.convert_native_to_packed_rgb(color));
                    for _ in 0..lines {
                        dc.line(x, y1, x2, y2);
                        y1 = y1.wrapping_add(1);
                        y2 = y2.wrapping_add(1);
                    }
                }
            }
            index = index.wrapping_add(clen);
        }
        true
    }

    /// Returns the colour at a composition index. Indices up to 7 are answered by the text edit's colour lookup, using a signed comparison so negative values also pass. Larger indices return None.
    pub fn get_composition_font_color(this: &dyn WinIMECompositionInterface, idx: i32) -> Option<u32> {
        if idx > 7 {
            return None;
        }
        this.text_edit_data().get_font_color(this.as_igz_win_text_edit(), idx.cast_unsigned())
    }

    /// Sets the colour at a composition index. Indices up to 7 (signed comparison, so negatives also pass) set the text edit's colour and store the value in the composition's colour table, returning true. Other indices return false. A negative index only sets the text edit's colour, which ignores it.
    pub fn set_composition_font_color(this: &dyn WinIMECompositionInterface, idx: i32, native: u32) -> bool {
        if idx > 7 {
            return false;
        }
        this.text_edit_data().set_font_color_idx(this.as_igz_win_text_edit(), idx.cast_unsigned(), native);
        if idx >= 0 {
            let d = this.ime_composition();
            let mut c = d.font_colors.get();
            c[idx.wrap::<usize>()] = native;
            d.font_colors.set(c);
        } else if idx == -1 {
            // Index -1 of the colour table is the composition flags word, the entry just before colour 0.
            this.ime_composition().flags.set(native);
        }
        true
    }

    /// When the flag is not already set, calls the text edit's flag setter with the composition flags OR `f`. This uses the edit-flag setter rather than `SetCompositionFlags`, so the composition flags stay unchanged and the edit's flags are replaced.
    pub fn set_composition_flag(this: &dyn WinIMECompositionInterface, f: u32) {
        let flags = this.ime_composition().flags.get();
        if flags & f != 0 {
            return;
        }
        this.set_edit_flags(flags | f);
    }

    /// Stores the new composition flags when they change. Once initialised, a change in bit 1 turns the edit's OUTLINE flag on or off.
    pub fn set_composition_flags(this: &dyn WinIMECompositionInterface, f: u32) {
        let d = this.ime_composition();
        let old = d.flags.get();
        if old == f {
            return;
        }
        d.flags.set(f);
        if !is_initialized(this.as_win()) || (old ^ f) & comp_flag::OUTLINE == 0 {
            return;
        }
        if d.flags.get() & comp_flag::OUTLINE == 0 {
            this.clear_edit_flag(flag::OUTLINE);
        } else {
            this.set_edit_flag(flag::OUTLINE);
        }
    }

    /// When the flag is set, calls the text edit's flag setter with the composition flags AND NOT `f`. It has the same flag-setter mix-up as [`set_composition_flag`].
    pub fn clear_composition_flag(this: &dyn WinIMECompositionInterface, f: u32) {
        let flags = this.ime_composition().flags.get();
        if flags & f == 0 {
            return;
        }
        this.set_edit_flags(flags & !f);
    }
}

/// `font->GetStringWidth(text, len)`; 0 without a font (the original calls through null).
fn string_width(font: Option<&Rc<dyn FontInterface>>, text: &[u8]) -> i32 {
    font.map_or(0, |f| f.get_string_width(text))
}

// ---------------------------------------------------------------------------
// The concrete class
// ---------------------------------------------------------------------------

/// WinIMEComposition (CLSID 717508976).
pub struct WinIMEComposition {
    pub win: Window,
    pub edit: WinTextEditData,
    pub ime: WinIMECompositionData,
}

impl WinIMEComposition {
    /// Constructs a composition: the text edit base with flags 4607, then the composition fields.
    pub fn new_data() -> WinIMEComposition {
        let win = Window::new();
        let edit = WinTextEditData::new(&win, TEXT_EDIT_FLAGS);
        WinIMEComposition { win, edit, ime: WinIMECompositionData::new() }
    }

    /// `new WinIMEComposition()`.
    pub fn new() -> Rc<WinIMEComposition> {
        win::finish_new(Self::new_data())
    }
}

impl WinInterface for WinIMEComposition {
    // Interface IDs are matched in this order, with the window base's entries after them.
    crate::win_interface_ids! { WinIMEComposition {
        dyn WinIMECompositionInterface,
        dyn crate::controls::text_edit::WinTextEditInterface,
    } }
    fn as_text_edit_win(
        self: ::std::rc::Rc<Self>,
    ) -> Option<::std::rc::Rc<dyn crate::controls::text_edit::WinTextEditInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::IMEComposition(self))
    }
    crate::impl_win_plumbing!(win);

    /// The WinIMECompositionInterface subobject the interface lookup (717507216) hands out.
    fn ime_composition_face(&self) -> Option<&dyn WinIMECompositionInterface> {
        Some(self)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }
    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.edit.set_area(self, l, t, r, b);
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
    fn set_caption(&self, caption: &str) {
        self.edit.set_caption(self, caption);
    }
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    framework::delegate! { to self.edit, hooks self;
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
}

impl WinTextEditInterface for WinIMEComposition {
    crate::impl_text_edit_plumbing!(edit);

    /// Copies the argument into a local and calls the text edit's caret-colour getter on that copy, so the caret colour never actually changes. This is a bug.
    fn set_caret_color(&self, native: u32) {
        let _ = native;
        let _ = self.edit.get_caret_color(self);
    }
}

impl WinIMECompositionInterface for WinIMEComposition {
    fn ime_composition(&self) -> &WinIMECompositionData {
        &self.ime
    }
    fn as_ime_composition_dyn(&self) -> &dyn WinIMECompositionInterface {
        self
    }
}

impl Drop for WinIMEComposition {
    /// Frees the attribute vector, releases the target edit and the target window, then tears down the text edit base and the window.
    fn drop(&mut self) {
        let a = std::mem::take(&mut *self.ime.attributes.borrow_mut());
        drop(a);
        let te = self.ime.target_edit.borrow_mut().take();
        drop(te);
        let t = self.ime.target.borrow_mut().take();
        drop(t);
        let this: &WinIMEComposition = self;
        this.edit.destroy(this);
    }
}

/// The composition interface of a window: the stock composition control or a class derived
/// from it ([`WinInterface::ime_composition_face`]).
pub fn as_ime_composition(w: &dyn WinInterface) -> Option<&dyn WinIMECompositionInterface> {
    w.ime_composition_face()
}

/// The stock composition control behind a window.
pub fn as_composition(w: &dyn WinInterface) -> Option<&WinIMEComposition> {
    crate::win_class_as!(w, IMEComposition)
}
