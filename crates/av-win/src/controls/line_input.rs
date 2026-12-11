//! A single-line text field. The text is a byte string in UTF-8; the caret, the selection (anchor `sel_start`, end `sel_end`) and the first visible byte (`view_start`) are byte indices.
//! Notifications (type 3): code -1468985041 after every text change (`InsertChar`, `DeleteChar`, `SetText`), and -1468985040 on Return when editable. Tab and Esc go to the notification target as key messages (type 5). A non-editable field inside a combo box (its parent answers interface 1093461142) forwards mouse downs to its notification target as type 7.
//! Known quirks, kept as they are: Backspace without a selection measures the previous character from the start of the string. That length is always 1, so it calls `delete_char(caret - 1, 1)`, which removes the byte before the previous one (nothing when the caret is at 1). Left uses the same length.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::ctrl_mgr::sys;
use crate::draw::FontInterface;
use crate::flags::ENABLED;
use crate::ids;
use crate::message::{key_flags, msg, vk};
use crate::rz::Cursor;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Registers the class under ID 557014106; creating an instance builds an editable line input.
pub const CLSID_GZWIN_LINE_INPUT: u32 = ids::CLSID_GZWIN_LINE_INPUT;
/// Querying interface 557014105 returns the `WinLineInputInterface` interface.
pub const IID_IGZWINLINEINPUT: u32 = ids::IID_IGZWINLINEINPUT;
/// `OnMouseDownL` of a non-editable field queries the parent for WinComboInterface.
pub const IID_IGZWINCOMBO: u32 = ids::IID_IGZWINCOMBO;

/// `InsertChar` / `DeleteChar` / `SetText`: `SendMsg(target, 3, -1468985041, GetID(), 0)`.
pub const NOTIFY_TEXT_CHANGED: u32 = 0xA871_112F;
/// OnKeyDown(Return) when editable: `SendMsg(target, 3, -1468985040, GetID(), 0)`.
pub const NOTIFY_RETURN: u32 = 0xA871_1130;
/// A colour slot that was never set.
pub const COLOR_UNSET: u32 = 0xDEAD_BEEF;
/// The cursor the field shows while editable (cursor manager GetCursor(3)).
pub const CURSOR_ID_TEXT: u32 = 3;
/// The ctor's fill colour and Init's fallback (DefaultColor(-1466548302)).
pub const DEFAULT_COLOR_FILL: i32 = -1466548302;
/// Init: DefaultColor(144064441) for an unset disabled text colour.
pub const DEFAULT_COLOR_TEXT_DISABLED: i32 = 144064441;
/// Init: DefaultColor(680935356) for an unset highlighted text colour.
pub const DEFAULT_COLOR_TEXT_HIGHLIGHT: i32 = 680935356;
/// Init: DefaultColor(-2003419212) for an unset highlight fill.
pub const DEFAULT_COLOR_HIGHLIGHT_FILL: i32 = -2003419212;
/// `DrawTextLine` colour and flags (0x8000000 as colour means "the font's colour").
pub const TEXT_DEFAULT_COLOR: u32 = 0x0800_0000;
pub const TEXT_FLAGS: u32 = 0x0800_0000;
/// Extra outline width for outline types 1 to 3, used when computing the minimum size.
pub const OUTLINE_EXTRA: [i32; 3] = [2, 2, 4];
/// `GetMinMaxInfo`: the maximum size.
pub const MAX_SIZE: i32 = 0x7FFF_FFFF;

/// Font colour slot indices for the line input.
pub mod font_color {
    /// Enabled text.
    pub const NORMAL: u32 = 0;
    /// Disabled text.
    pub const DISABLED: u32 = 1;
    /// Selected text.
    pub const HIGHLIGHT: u32 = 2;
}

/// Outline type values.
pub mod outline_type {
    pub const NONE: u32 = 0;
    /// `DrawRectangleOutline` in colour 0 (converted again with
    /// `ConvertNativeToPackedRGB`, as in the original).
    pub const FLAT: u32 = 1;
    /// `Draw3DRectangleOutline` with colours 0 and 1.
    pub const BEVEL: u32 = 2;
    /// Two 3D outlines: colours 0/1, then 2/3 one pixel inside.
    pub const DOUBLE_BEVEL: u32 = 3;
}

/// `SetSoundID` / `PlaySoundA` indices.
pub mod sound {
    /// A control character was typed.
    pub const INVALID_CHAR: i32 = 0;
    /// The character limit is reached.
    pub const LIMIT: i32 = 1;
}

/// The WinLineInput data.
/// The plain-data scalar state of [`WinLineInput`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct LineInputState {
    /// Encoding of the text (initialised from `GetCurrentFrameworkCodePage()`).
    code_page: i32,
    /// Position of the insertion point, as a byte index.
    caret: u32,
    /// Anchor end of the selection.
    sel_start: u32,
    /// The other end of the selection.
    sel_end: u32,
    /// First visible byte.
    view_start: u32,
    /// Notification guard for `SetText`.
    in_set_text: bool,
    /// Character height of the font (ctor: 1).
    font_height: i32,
    /// Text colours by index, native as given (ctor: 0, 0,
    /// 0xFFFFFFFF)
    font_colors: [u32; 3],
    /// Kind of outline (ctor: 1).
    outline_type: u32,
    /// Outline colours, packed (ctor: 0).
    outline_colors: [u32; 4],
    /// Colour used to fill the highlight, packed (ctor: unset).
    highlight_fill_color: u32,
    /// Alpha of the highlight fill (ctor: 1.0).
    highlight_fill_alpha: f32,
    /// Filled flag (ctor: true).
    filled: bool,
    /// Whether the text can be edited, set from a constructor argument.
    editable: bool,
    /// Maximum number of characters (ctor: 0xFFFFFFFF, no limit).
    char_limit: u32,
    /// Gutters on the left, top, right and bottom, in that order (ctor: 2, 0, 2, 0).
    gutters: [i8; 4],
    /// Sound IDs by index (not set by the ctor; 0 here).
    sound_ids: [u32; 3],
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<LineInputState>();
};

pub struct WinLineInput {
    pub win: Window,
    st: Cell<LineInputState>,
    /// The text, as a string.
    text: RefCell<Vec<u8>>,
    font: RefCell<Option<Rc<dyn FontInterface>>>,
}

impl WinLineInput {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut LineInputState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Builds a line input with the given editability, a 128 by 64 area at the origin, and the default fill colour.
    pub fn construct(editable: bool) -> WinLineInput {
        let li = WinLineInput {
            win: Window::new(),
            st: Cell::new(LineInputState {
                code_page: 0,
                caret: 0,
                sel_start: 0,
                sel_end: 0,
                view_start: 0,
                in_set_text: false,
                font_height: 1,
                font_colors: [COLOR_UNSET, COLOR_UNSET, COLOR_UNSET],
                outline_type: outline_type::FLAT,
                outline_colors: [0, 0, 0, 0],
                highlight_fill_color: COLOR_UNSET,
                highlight_fill_alpha: 1.0,
                filled: true,
                editable: editable,
                char_limit: u32::MAX,
                gutters: [2, 0, 2, 0],
                sound_ids: [0, 0, 0],
            }),
            text: RefCell::new(Vec::new()),
            font: RefCell::new(None),
        };
        li.set_area_impl(0, 0, 128, 64);
        // WCM() is used without a null check in the original.
        if let Some(wcm) = services::wcm() {
            li.set_fill_color_native(wcm.default_color(DEFAULT_COLOR_FILL));
        }
        li.upd(|state| state.font_colors[0] = 0);
        li.upd(|state| state.font_colors[1] = 0);
        li.upd(|state| state.font_colors[2] = u32::MAX);
        li.upd(|state| state.outline_colors = [0; 4]);
        li
    }

    /// Creates a new editable line input behind an `Rc`.
    pub fn new() -> Rc<WinLineInput> {
        Self::new_with(true)
    }

    /// `new WinLineInput(editable)`.
    pub fn new_with(editable: bool) -> Rc<WinLineInput> {
        win::finish_new(Self::construct(editable))
    }

    /// The text bytes.
    pub fn text_bytes(&self) -> Vec<u8> {
        self.text.borrow().clone()
    }

    /// Replaces the text with the given bytes, truncated to the length limit, or clears it when `None`. Fires the change notification unless one is already being sent. The caret, selection and view start reset to 0.
    pub fn set_text_bytes(&self, s: Option<&[u8]>) -> bool {
        match s {
            None => self.text.borrow_mut().clear(),
            Some(s) => {
                let mut t = self.text.borrow_mut();
                *t = s.to_vec();
                let limit = u64::from(self.st.get().char_limit);
                if t.len() as u64 > limit {
                    t.truncate(limit.wrap::<usize>());
                }
            }
        }
        if !self.st.get().in_set_text {
            self.upd(|state| state.in_set_text = true);
            vs::send_command(self, NOTIFY_TEXT_CHANGED);
            self.upd(|state| state.in_set_text = false);
        }
        self.upd(|state| state.in_set_text = false);
        self.upd(|state| state.caret = 0);
        self.upd(|state| state.sel_start = 0);
        self.upd(|state| state.sel_end = 0);
        self.upd(|state| state.view_start = 0);
        self.invalidate_self_and_parents();
        true
    }

    /// Caret, selection anchor, selection end, view start (`caret` to `view_start`).
    pub fn positions(&self) -> (u32, u32, u32, u32) {
        (self.st.get().caret, self.st.get().sel_start, self.st.get().sel_end, self.st.get().view_start)
    }

    /// Writes caret, selection and view start directly (tests and callers
    /// that mirror code writing the fields).
    pub fn set_positions_raw(&self, caret: u32, sel_start: u32, sel_end: u32, view_start: u32) {
        self.upd(|state| state.caret = caret);
        self.upd(|state| state.sel_start = sel_start);
        self.upd(|state| state.sel_end = sel_end);
        self.upd(|state| state.view_start = view_start);
    }

    /// The code page (`code_page`).
    pub fn code_page(&self) -> i32 {
        self.st.get().code_page
    }

    fn len(&self) -> u32 {
        self.text.borrow().len().trunc::<u32>()
    }

    fn gutter(&self, i: usize) -> i32 {
        i32::from(self.st.get().gutters[i])
    }

    fn text_cursor(&self) -> Option<Rc<Cursor>> {
        vs::get_cursor_manager(self).and_then(|cm| cm.get_cursor(CURSOR_ID_TEXT))
    }

    /// GetCharLength(&text[pos], len - pos, codePage).
    fn char_length_at(&self, pos: u32) -> u32 {
        let t = self.text.borrow();
        let p = (pos as usize).min(t.len());
        let remaining = (t.len().trunc::<u32>()).wrapping_sub(pos);
        vs::get_char_length(&t[p..], remaining, self.st.get().code_page)
    }

    /// `GetPreviousCharLength(text.data(), caret, codePage)` as Backspace
    /// and Left call it: the pointer is the start of the string, so the
    /// bytes looked at are the ones before the data. For a libc++ short
    /// string (up to 22 bytes) that is the size byte `len << 1`; a long
    /// string's heap buffer is preceded by bytes this port cannot know, a 0
    /// stands for them.
    fn previous_char_length_at_start(&self, count: u32) -> u32 {
        let len = self.len();
        let before = if len <= 22 { [(len << 1).trunc::<u8>()] } else { [0u8] };
        vs::get_previous_char_length(&before, count, self.st.get().code_page)
    }

    /// Ensures the area is at least the minimum size reported by `get_min_max_info`, then applies it to the base window.
    fn set_area_impl(&self, l: i32, t: i32, r: i32, b: i32) {
        let mut w = r - l;
        let mut h = b - t;
        let mut mm = Rect::new(0, 0, 0, 0);
        self.get_min_max_info(&mut mm);
        if w < mm.left {
            w = mm.left;
        }
        if h < mm.top {
            h = mm.top;
        }
        win::base::set_area(self, l, t, w + l, h + t);
    }

    /// Returns the byte index nearest the given x coordinate, measured from the view start. Left of the left gutter gives the view start; past the text gives the text length.
    pub fn find_text_index_from_cursor_location(&self, x: i32) -> u32 {
        let len = self.len();
        let view = self.st.get().view_start;
        let xr = x.wrapping_sub(self.gutter(0));
        if xr <= 0 {
            return view;
        }
        let avail = len.wrapping_sub(view).cast_signed();
        if avail <= 0 {
            return len;
        }
        let Some(font) = self.font.borrow().clone() else { return len };
        let mut i: i32 = 0;
        let mut back: i32 = 0;
        let mut prev_w: i32 = 0;
        loop {
            let w = {
                let t = self.text.borrow();
                let start = (view as usize).min(t.len());
                let end = (start + i.wrap::<usize>()).min(t.len());
                font.get_string_width(&t[start..end])
            };
            if w - xr > 0 {
                let d = xr - prev_w;
                let adj = if w - xr < d { 0 } else { back };
                return (adj + i).wrapping_add(view.cast_signed()).cast_unsigned();
            }
            let pos = view.wrapping_add(i.cast_unsigned());
            let clen = self.char_length_at(pos).cast_signed();
            i += clen;
            if i >= avail {
                return len;
            }
            back = -clen;
            prev_w = w;
        }
    }

    /// An empty text resets the caret and view. If the caret is at or before the view, the view moves to the caret (at most the last byte). Otherwise the view advances one character at a time until the text from the view to the caret fits between the gutters.
    pub fn update_view_location(&self) -> bool {
        let len = self.len();
        if len == 0 {
            self.upd(|state| state.caret = 0);
            self.upd(|state| state.view_start = 0);
            return true;
        }
        let caret = self.st.get().caret;
        let view = self.st.get().view_start;
        if caret <= view {
            let last = len.wrapping_sub(1);
            self.upd(|state| {
                state.view_start = if (caret.cast_signed()) <= (last.cast_signed()) { caret } else { last }
            });
            return true;
        }
        let a = self.get_area_to_draw_to();
        let avail = a.right - a.left - self.gutter(0) - self.gutter(2);
        let Some(font) = self.font.borrow().clone() else { return true };
        loop {
            let view = self.st.get().view_start;
            let w = {
                let t = self.text.borrow();
                let start = (view as usize).min(t.len());
                let end = (self.st.get().caret as usize).clamp(start, t.len());
                font.get_string_width(&t[start..end])
            };
            if w <= avail {
                return true;
            }
            let clen = self.char_length_at(view);
            if clen == 0 {
                // Only reachable with the view at the end of the text and a
                // negative width between the gutters, where the original
                // reads past the string; stop instead of spinning.
                return true;
            }
            self.upd(|state| state.view_start = clen.wrapping_add(view));
        }
    }

    /// Inserts the character at `pos` while the text is shorter than the limit, then fires the change notification. Otherwise plays sound 1.
    pub fn insert_char(&self, ch: u32, pos: u32) -> bool {
        let len = u64::from(self.len());
        if len < u64::from(self.st.get().char_limit) {
            {
                let mut t = self.text.borrow_mut();
                // std::string::insert throws out_of_range past the end; the
                // callers never pass such a position.
                let p = (pos as usize).min(t.len());
                t.insert(p, ch.trunc::<u8>());
            }
            vs::send_command(self, NOTIFY_TEXT_CHANGED);
            return true;
        }
        WinLineInputInterface::play_sound(self, sound::LIMIT);
        false
    }

    /// Erases `count` bytes starting at index `pos1 - 1` (a 1-based position). Returns false if `pos1` or `count` is 0, or if the range runs past the end. Fires the change notification.
    pub fn delete_char(&self, pos1: u32, count: u32) -> bool {
        if pos1 == 0 {
            return false;
        }
        let len = self.len();
        if count == 0 || len < pos1 {
            return false;
        }
        {
            let mut t = self.text.borrow_mut();
            let start = (pos1 - 1) as usize;
            let end = (start + count as usize).min(t.len());
            t.drain(start..end);
        }
        vs::send_command(self, NOTIFY_TEXT_CHANGED);
        true
    }

    /// Draws a run of text into the buffer using the given colour slot, falling back to the font's default colour when the slot is unset.
    fn draw_text(&self, x: i32, y: i32, start: i32, count: i32, idx: u32) {
        let color = self.st.get().font_colors[idx as usize];
        let Some(font) = self.font.borrow().clone() else { return };
        let Some(buf) = self.win.buffer_to_draw_to_ref() else { return };
        let bytes: Vec<u8> = {
            let t = self.text.borrow();
            let s = (start.max(0).wrap::<usize>()).min(t.len());
            let e = (s + count.max(0).wrap::<usize>()).min(t.len());
            t[s..e].to_vec()
        };
        let c = if color == COLOR_UNSET { TEXT_DEFAULT_COLOR } else { color };
        font.draw_text_line(&buf, x, y, &bytes, c, TEXT_FLAGS, None, None);
    }

    fn paint_outline(&self) {
        let Some(dc) = self.win.draw_context_ref() else { return };
        let a = self.get_area_to_draw_to();
        let oc = |i: usize| self.st.get().outline_colors[i];
        match self.st.get().outline_type {
            outline_type::BEVEL => vs::draw_3d_rectangle_outline(&*dc, &a, oc(0), oc(1)),
            outline_type::FLAT => {
                let c = self.convert_native_to_packed_rgb(oc(0));
                vs::draw_rectangle_outline(&*dc, &a, c, 1);
            }
            outline_type::DOUBLE_BEVEL => {
                vs::draw_3d_rectangle_outline(&*dc, &a, oc(0), oc(1));
                let inner = Rect::new(a.left + 1, a.top + 1, a.right - 1, a.bottom - 1);
                vs::draw_3d_rectangle_outline(&*dc, &inner, oc(2), oc(3));
            }
            _ => {}
        }
    }

    /// `font->CalculateCharsToFitInWidth(&text[view], len - view, width, nullptr)`.
    fn chars_to_fit(&self, font: &dyn FontInterface, width: i32) -> i32 {
        let t = self.text.borrow();
        let s = (self.st.get().view_start as usize).min(t.len());
        let mut out = 0u32;
        font.calculate_chars_to_fit_in_width(&t[s..], width.cast_unsigned(), &mut out).cast_signed()
    }

    fn string_width_prefix(&self, font: &dyn FontInterface, n: i32) -> i32 {
        let t = self.text.borrow();
        let e = (n.max(0).wrap::<usize>()).min(t.len());
        font.get_string_width(&t[..e])
    }
}

impl WinInterface for WinLineInput {
    // Interface lookup, matched in declaration order, then falls back to the base window's interfaces.
    crate::win_interface_ids! { WinLineInput { dyn WinLineInputInterface } }
    fn set_font_face(&self) -> Option<&dyn crate::controls::gen_dlg::ControlSetFont> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::LineInput(self))
    }
    crate::impl_win_plumbing!(win);

    /// Runs once. Resets the view start to 0. With a control manager, uses the default font (ID 1754676300) when none is set and default colours for unset slots. Shows the text cursor when editable, sets the UTF-8 framework code page, resizes to the current width and height, then initialises the base window.
    fn init(&self) -> bool {
        if vs::get_init_flag(self) {
            return true;
        }
        self.upd(|state| state.view_start = 0);
        if let Some(wcm) = services::wcm() {
            if self.font.borrow().is_none() {
                WinLineInputInterface::set_font(self, wcm.system_font(sys::FONT_DEFAULT));
            }
            if self.st.get().font_colors[1] == COLOR_UNSET {
                WinLineInputInterface::set_font_color(
                    self,
                    font_color::DISABLED,
                    wcm.default_color(DEFAULT_COLOR_TEXT_DISABLED),
                );
            }
            if self.st.get().font_colors[2] == COLOR_UNSET {
                WinLineInputInterface::set_font_color(
                    self,
                    font_color::HIGHLIGHT,
                    wcm.default_color(DEFAULT_COLOR_TEXT_HIGHLIGHT),
                );
            }
            if self.get_fill_color_native() == COLOR_UNSET {
                self.set_fill_color_native(wcm.default_color(DEFAULT_COLOR_FILL));
            }
            if self.st.get().highlight_fill_color == COLOR_UNSET {
                WinLineInputInterface::set_highlight_fill_color(self, wcm.default_color(DEFAULT_COLOR_HIGHLIGHT_FILL));
            }
        }
        if self.st.get().editable {
            self.set_cursor(self.text_cursor(), false);
        }
        self.upd(|state| state.code_page = vs::get_current_framework_code_page());
        self.set_size(self.get_w(), self.get_h());
        win::base::init(self)
    }

    /// Hides the window, clears the font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        self.hide_window();
        WinLineInputInterface::set_font(self, None);
        win::base::shutdown(self)
    }

    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.set_area_impl(l, t, r, b);
    }

    /// Enabling an editable field shows the text cursor. Disabling it clears the cursor and forces the reset. Then applies the flag in the base window.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        if mask == ENABLED {
            if !on {
                self.set_cursor(None, true);
            } else if self.st.get().editable {
                self.set_cursor(self.text_cursor(), false);
            }
        }
        win::base::set_flag(self, mask, on)
    }

    /// Fills the background, then draws the visible text if a font is set. With focus, draws either the caret (no selection) or the selection highlight (drawn only at full alpha 1.0), with the selected text in the highlight colour. The outline is drawn last.
    /// Without a font, only the fill is drawn and false is returned.
    fn on_paint(&self) -> bool {
        let dc = self.win.draw_context_ref();
        let a = self.get_area_to_draw_to();
        if self.st.get().filled
            && let Some(dc) = dc.as_ref()
        {
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&a);
        }
        let Some(font) = self.font.borrow().clone() else { return false };
        let x = self.gutter(0) + a.left;
        let y = self.gutter(1) + a.top;
        let right = a.right - self.gutter(2);
        let bottom = a.bottom - self.gutter(3);
        let ty = (bottom - (self.st.get().font_height + y)) / 2 + y;
        let focused = vs::get_focus(self).is_some_and(|f| f.win().handle() == self.win.handle());
        let view = self.st.get().view_start.cast_signed();
        let color_idx = || if self.get_flag(ENABLED) { font_color::NORMAL } else { font_color::DISABLED };
        if !focused {
            if self.len() != 0 {
                let n = self.chars_to_fit(&*font, right - x);
                if n != 0 {
                    self.draw_text(x, ty, view, n, color_idx());
                }
            }
        } else if self.st.get().sel_start == self.st.get().sel_end {
            if self.len() != 0 {
                let n = self.chars_to_fit(&*font, right - x);
                self.draw_text(x, ty, view, n, color_idx());
            }
            let caret = self.st.get().caret;
            if self.st.get().editable && caret >= self.st.get().view_start {
                let thick: i32 = if self.st.get().font_height < 24 { 1 } else { 2 };
                let mut cx = x;
                if caret != 0 {
                    let w = {
                        let t = self.text.borrow();
                        let s = (self.st.get().view_start as usize).min(t.len());
                        let e = (caret as usize).clamp(s, t.len());
                        font.get_string_width(&t[s..e])
                    };
                    cx = x - 1 - (thick >> 1) + w;
                }
                if let Some(dc) = dc.as_ref() {
                    dc.set_color(0xFF00_0000);
                    dc.set_line_thickness(thick.to_f32_lossy());
                    dc.line(cx, thick + ty, cx, ty - thick + self.st.get().font_height);
                    dc.set_line_thickness(1.0);
                }
            }
        } else {
            let n = self.chars_to_fit(&*font, right - x);
            let start = self.st.get().sel_start.cast_signed();
            let end = self.st.get().sel_end.cast_signed();
            let mut lo = if end <= start { end } else { start };
            if lo < 0 {
                lo = 0;
            }
            if lo < view {
                lo = view;
            }
            let mut hi = if start < end { end } else { start };
            let len = self.len().cast_signed();
            if hi > len {
                hi = len;
            }
            let mut vis_end = view + n;
            if vis_end > hi {
                vis_end = hi;
            }
            let mut w_lo = if lo != 0 { self.string_width_prefix(&*font, lo) } else { 0 };
            let mut w_end = self.string_width_prefix(&*font, vis_end);
            if view != 0 {
                let w_view = self.string_width_prefix(&*font, view);
                w_lo -= w_view;
                w_end -= w_view;
            }
            let alpha = self.st.get().highlight_fill_alpha;
            if alpha != 0.0
                && alpha == 1.0
                && let Some(dc) = dc.as_ref()
            {
                let r = Rect::new(w_lo + x, y, w_end + x, bottom);
                dc.set_color(self.st.get().highlight_fill_color);
                dc.fill(&r);
            }
            if n != 0 {
                self.draw_text(x, ty, view, n, font_color::NORMAL);
            }
            if vis_end - lo > 0 {
                self.draw_text(w_lo + x, ty, lo, vis_end - lo, font_color::HIGHLIGHT);
            }
        }
        if self.st.get().outline_type != outline_type::NONE {
            self.paint_outline();
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure while the field is not focused (focused, the player is typing
    /// and it draws the caret and the selection). Then hashes everything it reads: the text and the first visible
    /// byte, the font and its height, the text colours, the gutters, the fill and the fill colour, the outline kind
    /// and colours (and the caret, selection and highlight settings, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        if vs::get_focus(self).is_some_and(|f| f.win().handle() == self.win.handle()) {
            return false;
        }
        let st = self.st.get();
        (st.code_page, st.caret, st.sel_start, st.sel_end, st.view_start, st.in_set_text, st.font_height).hash(h);
        (st.font_colors, st.outline_type, st.outline_colors, st.highlight_fill_color).hash(h);
        paint_hash::f32_bits(st.highlight_fill_alpha, h);
        (st.filled, st.editable, st.char_limit, st.gutters).hash(h);
        self.text.borrow().hash(h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Printable bytes replace any selection (by deleting it through the Backspace handling) and are inserted at the caret, which then moves one byte. Control characters play sound 0; input into a full field plays sound 1.
    fn on_character(&self, ch: i8) -> bool {
        if !self.st.get().editable {
            return false;
        }
        if (ch.cast_unsigned()) < 32 {
            WinLineInputInterface::play_sound(self, sound::INVALID_CHAR);
            return false;
        }
        let start = self.st.get().sel_start;
        let end = self.st.get().sel_end;
        if self.st.get().char_limit != u32::MAX {
            let mut n = self.len();
            let d = end.wrapping_sub(start).cast_signed();
            if d != 0 {
                n = n.wrapping_sub(d.unsigned_abs());
            }
            if n >= self.st.get().char_limit {
                WinLineInputInterface::play_sound(self, sound::LIMIT);
                return false;
            }
        }
        let c = i32::from(ch);
        if start != end {
            self.on_key_down(vk::BACK, 0);
        }
        self.insert_char(c.cast_unsigned(), self.st.get().caret);
        let v = self.st.get().caret.wrapping_add(1);
        self.upd(|state| state.caret = v);
        self.upd(|state| state.sel_start = v);
        self.upd(|state| state.sel_end = v);
        self.update_view_location();
        self.invalidate_self_and_parents();
        true
    }

    /// Handles editing and caret keys. Shift extends the selection for Left and Right. Return fires the notification when editable. Tab and Esc are forwarded as type-5 key messages. Other keys are consumed.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let shift = flags & key_flags::SHIFT != 0;
        match key {
            vk::BACK => {
                if self.st.get().sel_start == self.st.get().sel_end {
                    let caret = self.st.get().caret;
                    if caret == 0 || !self.st.get().editable {
                        return true;
                    }
                    let plen = self.previous_char_length_at_start(caret);
                    self.delete_char(self.st.get().caret.wrapping_sub(plen), plen);
                    let v = self.st.get().caret.wrapping_sub(plen);
                    let view = self.st.get().view_start;
                    self.upd(|state| state.caret = v);
                    self.upd(|state| state.sel_start = v);
                    self.upd(|state| state.sel_end = v);
                    if view == v {
                        let nv = (v.cast_signed()).wrapping_sub(10);
                        self.upd(|state| state.view_start = if nv < 0 { 0 } else { nv.cast_unsigned() });
                    }
                } else {
                    self.delete_selection();
                }
            }
            vk::TAB | vk::ESCAPE => {
                return vs::send_to_notification_target(self, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0);
            }
            vk::RETURN => {
                if self.st.get().editable {
                    vs::send_command(self, NOTIFY_RETURN);
                }
                if self.st.get().sel_start == self.st.get().sel_end {
                    return true;
                }
                self.collapse_selection_to_caret();
            }
            vk::END => {
                let len = self.len();
                if len == self.st.get().caret {
                    return true;
                }
                self.upd(|state| state.caret = len);
                self.upd(|state| state.sel_start = len);
                self.upd(|state| state.sel_end = len);
            }
            vk::HOME => {
                if self.st.get().caret == 0 {
                    return true;
                }
                self.upd(|state| state.caret = 0);
                self.upd(|state| state.sel_start = 0);
                self.upd(|state| state.sel_end = 0);
            }
            vk::LEFT => {
                let caret = self.st.get().caret;
                if caret == 0 {
                    if shift {
                        return true;
                    }
                    WinLineInputInterface::set_cursor_loc(self, 0);
                    self.upd(|state| state.sel_start = 0);
                    self.upd(|state| state.sel_end = 0);
                } else {
                    let plen = self.previous_char_length_at_start(caret);
                    if shift {
                        let c = self.st.get().caret;
                        if c != 0 {
                            self.upd(|state| state.caret = c.wrapping_sub(plen));
                        }
                        let e = self.st.get().sel_end;
                        if (e.cast_signed()) > 0 {
                            self.upd(|state| state.sel_end = e.wrapping_sub(plen));
                        }
                    } else {
                        WinLineInputInterface::set_cursor_loc(self, self.st.get().caret.wrapping_sub(plen));
                        self.collapse_selection_to_caret();
                    }
                }
            }
            vk::RIGHT => {
                let caret = self.st.get().caret;
                let len = self.len();
                if len > caret {
                    let clen = self.char_length_at(caret);
                    if shift {
                        let c = self.st.get().caret;
                        if self.len() > c {
                            self.upd(|state| state.caret = c.wrapping_add(clen));
                        }
                        let e = self.st.get().sel_end;
                        if (e.cast_signed()) < self.len().cast_signed() {
                            self.upd(|state| state.sel_end = e.wrapping_add(clen));
                        }
                    } else {
                        WinLineInputInterface::set_cursor_loc(self, clen.wrapping_add(self.st.get().caret));
                        self.collapse_selection_to_caret();
                    }
                } else {
                    if shift {
                        return true;
                    }
                    WinLineInputInterface::set_cursor_loc(self, len);
                    let l = self.len();
                    self.upd(|state| state.sel_start = l);
                    self.upd(|state| state.sel_end = l);
                }
            }
            vk::DELETE => {
                if self.st.get().sel_start == self.st.get().sel_end {
                    if !self.st.get().editable {
                        return true;
                    }
                    if self.len() == 0 {
                        return true;
                    }
                    let clen = self.char_length_at(self.st.get().caret);
                    self.delete_char(self.st.get().caret.wrapping_add(1), clen);
                    if self.st.get().sel_start != self.st.get().sel_end {
                        self.collapse_selection_to_caret();
                    }
                } else {
                    self.delete_selection();
                }
            }
            _ => return true,
        }
        self.update_view_location();
        self.invalidate_self_and_parents();
        true
    }

    /// Repaints on gaining focus when the field is editable.
    fn on_set_focus(&self, _old: Option<&WinRef>) -> bool {
        if !self.st.get().editable {
            return false;
        }
        self.invalidate_self_and_parents();
        true
    }

    fn on_kill_focus(&self, _new: Option<&WinRef>) -> bool {
        self.invalidate_self_and_parents();
        true
    }

    /// A non-editable field whose parent is a combo box (stock or derived: any parent that answers the combo interface ID) sends `{7, x, y, flags}` to its notification target and returns that result.
    /// An editable field captures the mouse and places the caret. Shift keeps the anchor and moves the caret and selection end.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        if !self.st.get().editable {
            // The parent is used without a null check in the original.
            let combo_parent = self.win.parent().is_some_and(|p| p.query_interface(IID_IGZWINCOMBO));
            if !combo_parent {
                return true;
            }
            return vs::send_to_notification_target(
                self,
                msg::MOUSE_DOWN_L,
                i64::from(x).cast_unsigned(),
                i64::from(y).cast_unsigned(),
                u64::from(flags),
            );
        }
        if !vs::set_capture(self) {
            return true;
        }
        let v;
        if flags & key_flags::SHIFT == 0 {
            let idx = self.find_text_index_from_cursor_location(x);
            WinLineInputInterface::set_cursor_loc(self, idx);
            v = self.st.get().caret;
            self.upd(|state| state.sel_start = v);
        } else {
            v = self.find_text_index_from_cursor_location(x);
            self.upd(|state| state.caret = v);
        }
        self.upd(|state| state.sel_end = v);
        self.update_view_location();
        self.invalidate_self_and_parents();
        true
    }

    /// Releases the mouse; the selection ends at the cursor. No repaint.
    fn on_mouse_up_l(&self, x: i32, _y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return true;
        }
        vs::release_capture(self);
        self.upd(|state| state.sel_end = self.find_text_index_from_cursor_location(x));
        true
    }

    /// While capturing, the selection end follows the cursor.
    fn on_mouse_move(&self, x: i32, _y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return true;
        }
        let idx = self.find_text_index_from_cursor_location(x);
        if self.st.get().sel_end == idx {
            return true;
        }
        self.upd(|state| state.sel_end = idx);
        self.invalidate_self_and_parents();
        true
    }
}

impl WinLineInput {
    /// The common tail `sel_start = sel_end = caret`.
    fn collapse_selection_to_caret(&self) {
        let c = self.st.get().caret;
        self.upd(|state| state.sel_start = c);
        self.upd(|state| state.sel_end = c);
    }

    /// `OnKeyDown`'s selection deletion (Backspace / Delete with a
    /// selection): DeleteChar(lo + 1, hi - lo) when editable, then
    /// SetCursorLoc(lo).
    fn delete_selection(&self) {
        let s = self.st.get().sel_start;
        let e = self.st.get().sel_end;
        let lo = if (e.cast_signed()) < (s.cast_signed()) { e } else { s };
        if self.st.get().editable {
            let hi = if (s.cast_signed()) < (e.cast_signed()) { e } else { s };
            self.delete_char(lo.wrapping_add(1), hi.wrapping_sub(lo));
        }
        WinLineInputInterface::set_cursor_loc(self, lo);
    }
}

/// The line input interface (IID 557014105), with its methods in the original order.
/// Getters that always return true return the value.
pub trait WinLineInputInterface: WinInterface {
    /// Returns this control as a window (`as_igzwin`).
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// Sets the font. The height becomes the font's character height, or 1 without a font.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    /// Sets the default font colour, the same as `set_font_color` with index 0.
    fn set_font_color_default(&self, color: u32) -> bool;
    /// Sets the font colour for an index, stored as given; false
    /// above index 2.
    fn set_font_color(&self, idx: u32, color: u32) -> bool;
    /// Gets the font colour for an index: false when unset.
    fn get_font_color(&self, idx: u32, out: &mut u32) -> bool;
    /// Clears the font colour for an index: `set_font_color` with 0xDEADBEEF.
    fn clear_font_color(&self, idx: u32) -> bool;
    /// Sets the filled flag.
    fn set_filled(&self, on: bool) -> bool;
    /// Returns the filled flag (`is_filled`).
    fn is_filled(&self) -> bool;
    /// Sets the outline type without repainting.
    fn set_outline_type(&self, t: u32) -> bool;
    /// Gets the outline type.
    fn get_outline_type(&self) -> u32;
    /// Sets the outline colour for an index, in native form; false above index 3.
    fn set_outline_color(&self, idx: u32, native: u32) -> bool;
    /// Gets the outline colour for an index, in native form.
    fn outline_color(&self, idx: u32) -> Option<u32>;
    /// Sets the outline on or off, by calling `set_outline_type` with the flag.
    fn set_outline(&self, on: bool) -> bool;
    /// Sets the default outline colour: `set_outline_color` with index 0.
    fn set_outline_color_default(&self, native: u32) -> bool;
    /// Sets the highlight fill colour, in native form.
    fn set_highlight_fill_color(&self, native: u32) -> bool;
    /// Gets the highlight fill colour, in native form.
    fn get_highlight_fill_color(&self) -> u32;
    /// Sets the highlight fill alpha, clamped to 0..1.
    fn set_highlight_fill_alpha(&self, a: f32) -> bool;
    fn get_highlight_fill_alpha(&self) -> f32;
    /// Copies the raw text bytes into the output buffer and returns their count.
    fn get_text(&self, out: &mut Vec<u8>) -> u32;
    /// Sets the text from a string reference.
    fn set_text_ref(&self, s: &str) -> bool;
    /// Sets the text from a string pointer.
    fn set_text(&self, s: Option<&str>) -> bool;
    /// Sets the text from a C string, by way of a temporary string.
    fn set_text_cstr(&self, s: &str) -> bool;
    /// Sets `caret` and the selection, clamped to the length.
    fn set_cursor_loc(&self, pos: u32) -> bool;
    fn get_cursor_loc(&self) -> u32;
    fn is_editable(&self) -> bool;
    fn set_editable(&self, on: bool) -> bool;
    fn set_character_limit(&self, n: u32) -> bool;
    fn get_character_limit(&self) -> u32;
    fn set_selection(&self, start: u32, length: u32) -> bool;
    fn get_selection(&self) -> (u32, u32);
    fn set_gutters(&self, l: i8, t: i8, r: i8, b: i8) -> bool;
    fn get_gutters(&self) -> (i8, i8, i8, i8);
    /// Reports the minimum and maximum bounds as
    /// `{gutters + outline, gutters + outline + font_height, 0x7FFFFFFF, 0x7FFFFFFF}`.
    fn get_min_max_info(&self, rect: &mut Rect) -> bool;
    /// Sets the sound ID for an index: returns false above index 2.
    fn set_sound_id(&self, idx: i32, id: u32) -> bool;
    fn play_sound(&self, idx: i32) -> bool;
}
framework::interface_id!(dyn WinLineInputInterface = IID_IGZWINLINEINPUT);

impl WinLineInputInterface for WinLineInput {
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font.clone());
        drop(old);
        self.upd(|s| {
            s.font_height = match font {
                Some(f) => f.char_height(&[]),
                None => 1,
            }
        });
        true
    }
    fn set_font_color_default(&self, color: u32) -> bool {
        WinLineInputInterface::set_font_color(self, font_color::NORMAL, color);
        true
    }
    fn set_font_color(&self, idx: u32, color: u32) -> bool {
        if (idx.cast_signed()) > 2 {
            return false;
        }
        // A negative index passes the signed check and writes out of
        // bounds in the original; ignored here.
        let mut colors = self.st.get().font_colors;
        let Some(slot) = colors.get_mut(idx as usize) else { return true };
        let same = *slot == color;
        *slot = color;
        self.upd(|state| state.font_colors = colors);
        if !same {
            self.invalidate_self_and_parents();
        }
        true
    }
    fn get_font_color(&self, idx: u32, out: &mut u32) -> bool {
        if (idx.cast_signed()) > 2 {
            return false;
        }
        let Some(&c) = self.st.get().font_colors.get(idx as usize) else { return false };
        if c == COLOR_UNSET {
            return false;
        }
        *out = c;
        true
    }
    fn clear_font_color(&self, idx: u32) -> bool {
        WinLineInputInterface::set_font_color(self, idx, COLOR_UNSET)
    }
    fn set_filled(&self, on: bool) -> bool {
        self.upd(|state| state.filled = on);
        self.invalidate_self_and_parents();
        true
    }
    fn is_filled(&self) -> bool {
        self.st.get().filled
    }
    fn set_outline_type(&self, t: u32) -> bool {
        self.upd(|state| state.outline_type = t);
        true
    }
    fn get_outline_type(&self) -> u32 {
        self.st.get().outline_type
    }
    fn set_outline_color(&self, idx: u32, native: u32) -> bool {
        let packed = self.convert_native_to_packed_rgb(native);
        if (idx.cast_signed()) > 3 {
            return false;
        }
        let mut colors = self.st.get().outline_colors;
        let Some(slot) = colors.get_mut(idx as usize) else { return true };
        let same = *slot == packed;
        *slot = packed;
        self.upd(|state| state.outline_colors = colors);
        if !same {
            self.invalidate_self_and_parents();
        }
        true
    }
    fn outline_color(&self, idx: u32) -> Option<u32> {
        if (idx.cast_signed()) > 3 {
            return None;
        }
        let slot = *self.st.get().outline_colors.get(idx as usize)?;
        Some(self.convert_packed_rgb_to_native(slot))
    }
    fn set_outline(&self, on: bool) -> bool {
        WinLineInputInterface::set_outline_type(self, u32::from(on))
    }
    fn set_outline_color_default(&self, native: u32) -> bool {
        WinLineInputInterface::set_outline_color(self, 0, native)
    }
    fn set_highlight_fill_color(&self, native: u32) -> bool {
        self.upd(|state| state.highlight_fill_color = self.convert_native_to_packed_rgb(native));
        self.invalidate_self_and_parents();
        true
    }
    fn get_highlight_fill_color(&self) -> u32 {
        self.convert_packed_rgb_to_native(self.st.get().highlight_fill_color)
    }
    fn set_highlight_fill_alpha(&self, a: f32) -> bool {
        let lo = if 0.0 > a { 0.0 } else { a };
        self.upd(|state| state.highlight_fill_alpha = if 1.0 < lo { 1.0 } else { lo });
        self.invalidate_self_and_parents();
        true
    }
    fn get_highlight_fill_alpha(&self) -> f32 {
        self.st.get().highlight_fill_alpha
    }
    fn get_text(&self, out: &mut Vec<u8>) -> u32 {
        let t = self.text.borrow();
        out.clear();
        out.extend_from_slice(&t);
        t.len().trunc::<u32>()
    }
    fn set_text_ref(&self, s: &str) -> bool {
        WinLineInputInterface::set_text(self, Some(s))
    }
    /// Replaces the text with the given string, truncated to the length limit, or clears it when `None`. Fires the change notification unless one is already being sent. The caret, selection and view start reset to 0.
    fn set_text(&self, s: Option<&str>) -> bool {
        self.set_text_bytes(s.map(str::as_bytes))
    }
    fn set_text_cstr(&self, s: &str) -> bool {
        let tmp = s.to_string();
        WinLineInputInterface::set_text(self, Some(&tmp))
    }

    fn set_cursor_loc(&self, pos: u32) -> bool {
        let len = self.len();
        let p = if (u64::from(len)) < u64::from(pos) { len } else { pos };
        self.upd(|state| state.caret = p);
        self.upd(|state| state.sel_start = p);
        self.upd(|state| state.sel_end = p);
        true
    }
    fn get_cursor_loc(&self) -> u32 {
        self.st.get().caret
    }
    fn is_editable(&self) -> bool {
        self.st.get().editable
    }
    fn set_editable(&self, on: bool) -> bool {
        self.upd(|state| state.editable = on);
        if on {
            self.set_cursor(self.text_cursor(), false);
        } else {
            self.set_cursor(None, true);
        }
        true
    }
    fn set_character_limit(&self, n: u32) -> bool {
        self.upd(|state| state.char_limit = n);
        true
    }
    fn get_character_limit(&self) -> u32 {
        self.st.get().char_limit
    }
    /// A start at or past the end moves to the last byte. The length is cut to the remaining text. The caret moves to the end of the selection, the view is updated, and the field repaints.
    fn set_selection(&self, start: u32, length: u32) -> bool {
        let len = self.len();
        let mut s = start;
        let mut n = length;
        if u64::from(len) <= u64::from(s) {
            s = if len == 0 { 0 } else { len - 1 };
        }
        let end = s.wrapping_add(n);
        if (u64::from(len)) < u64::from(end) {
            n = len.wrapping_sub(s);
        }
        let anchor = s;
        self.upd(|state| state.sel_start = anchor);
        let e = n.wrapping_add(s);
        self.upd(|state| state.sel_end = e);
        self.upd(|state| state.caret = e);
        self.update_view_location();
        self.invalidate_self_and_parents();
        true
    }
    fn get_selection(&self) -> (u32, u32) {
        (self.st.get().sel_start, self.st.get().sel_end.wrapping_sub(self.st.get().sel_start))
    }
    fn set_gutters(&self, l: i8, t: i8, r: i8, b: i8) -> bool {
        self.upd(|state| state.gutters[0] = l);
        self.upd(|state| state.gutters[1] = t);
        self.upd(|state| state.gutters[2] = r);
        self.upd(|state| state.gutters[3] = b);
        self.invalidate_self_and_parents();
        true
    }
    fn get_gutters(&self) -> (i8, i8, i8, i8) {
        (self.st.get().gutters[0], self.st.get().gutters[1], self.st.get().gutters[2], self.st.get().gutters[3])
    }
    fn get_min_max_info(&self, rect: &mut Rect) -> bool {
        let t = self.st.get().outline_type.wrapping_sub(1);
        let extra = if t <= 2 { OUTLINE_EXTRA[t as usize] } else { 0 };
        rect.left = self.gutter(0) + extra + self.gutter(2);
        rect.top = self.gutter(1) + extra + self.gutter(3) + self.st.get().font_height;
        rect.right = MAX_SIZE;
        rect.bottom = MAX_SIZE;
        true
    }
    fn set_sound_id(&self, idx: i32, id: u32) -> bool {
        if idx > 2 {
            return false;
        }
        // A negative index writes before the array in the original.
        let mut ids = self.st.get().sound_ids;
        if let Some(slot) = usize::try_from(idx).ok().and_then(|i| ids.get_mut(i)) {
            *slot = id;
            self.upd(|state| state.sound_ids = ids);
        }
        true
    }
    /// With a sound ID, creates a sound event for it and plays it.
    fn play_sound(&self, idx: i32) -> bool {
        let Some(id) = usize::try_from(idx).ok().and_then(|i| self.st.get().sound_ids.get(i).copied()) else {
            return false;
        };
        if id == 0 {
            return false;
        }
        let Some(ss) = services::ss() else { return false };
        match ss.event_create(SOUND_EVENT_CLASS, services::IID_SND_EVENT, id, 0, 0, 0) {
            Some(ev) => ss.do_event(&ev),
            None => false,
        }
    }
}

/// `PlaySoundA`: the `EventCreate` class the line input uses (the buttons use 1).
pub const SOUND_EVENT_CLASS: u32 = 5;

/// The concrete [`WinLineInput`] behind a window, when the window is one.
pub fn as_line_input(w: &dyn WinInterface) -> Option<&WinLineInput> {
    crate::win_class_as!(w, LineInput)
}

// The class factory table takes functions returning `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinLineInput::new()))
}

/// Registers the class with the class manager so it can be created by ID.
pub fn register() {
    com::add_cls(CLSID_GZWIN_LINE_INPUT, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINLINEINPUT, interpret_properties);
}

/// Script property IDs read by `InterpretPropertiesWinLineInput`.
pub mod props {
    /// cursor position (uint32), second pass.
    pub const CURSOR: u32 = 3593;
    /// `editable` (uint32 bool), second pass.
    pub const EDITABLE: u32 = 1024;
    /// character limit (uint32), second pass.
    pub const LIMIT: u32 = 3594;
    /// selection coords `(start,end)`, second pass.
    pub const SELECTION: u32 = 3595;
    /// `font`: uint32 system font ID or a name string.
    pub const FONT: u32 = 61440;
    /// text colours `(r,g,b)` for indices 0, 1, 2.
    pub const COLOR_NORMAL: u32 = 61455;
    pub const COLOR_DISABLED: u32 = 61456;
    pub const COLOR_HIGHLIGHT: u32 = 61457;
    /// outline colours 0 .. 3.
    pub const OUTLINE_COLOR_0: u32 = 3587;
    /// highlight fill colour.
    pub const HIGHLIGHT_FILL: u32 = 3591;
    /// highlight fill alpha 0..255 (uint32).
    pub const HIGHLIGHT_ALPHA: u32 = 3592;
    /// `filled` (uint32 bool).
    pub const FILLED: u32 = 3584;
    /// `style` (uint32): 61450 → outline 1, 3585 → 2, 3586 → 3.
    pub const STYLE: u32 = 61445;
    /// `gutters` string `(l,t,r,b)` or `(h,v)`.
    pub const GUTTERS: u32 = 61444;
}

fn native_color(params: &[ScriptParam], id: u32) -> Option<u32> {
    let (r, g, b) = script_props::get_property_color(params, id)?;
    // GS() is used without a null check in the original.
    Some(services::gs().map_or(0, |g2| g2.convert_rgb_value_to_native(r, g, b)))
}

/// `sscanf(s, fmt)` for `(%d,%d,%d,%d)` / `(%d,%d)`: the values converted
/// (the original's locals are uninitialised when a value is missing; 0 here).
fn scan4(s: &str) -> [i32; 4] {
    let v = script_props::scan_ints(s);
    [
        v.first().copied().unwrap_or(0),
        v.get(1).copied().unwrap_or(0),
        v.get(2).copied().unwrap_or(0),
        v.get(3).copied().unwrap_or(0),
    ]
}

/// Applies script properties to the window. With `pre` true, sets the font, colours, highlight, fill, outline style and gutters. With `pre` false, sets the cursor, editable flag, limit and selection.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(li) = as_line_input(&**win) else { return };
    let li: &dyn WinLineInputInterface = li;
    if !pre {
        if let Some(v) = script_props::get_property_u32(params, props::CURSOR) {
            li.set_cursor_loc(v);
        }
        if let Some(v) = script_props::get_property_u32(params, props::EDITABLE) {
            li.set_editable(v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, props::LIMIT) {
            li.set_character_limit(v);
        }
        if let Some((a, b)) = script_props::get_property_coords(params, props::SELECTION) {
            li.set_selection(a.cast_unsigned(), b.wrapping_sub(a).cast_unsigned());
        }
        return;
    }
    if let Some(id) = script_props::get_property_u32(params, props::FONT) {
        li.set_font(services::wcm().and_then(|w| w.system_font(id.cast_signed())));
        vs::set_gzwin_font_id(&**win, id, 0);
    } else if let Some(name) = script_props::get_property_string(params, props::FONT) {
        vs::set_gzwin_font_name(&**win, name, 0);
    } else {
        let wcm = services::wcm();
        let id = wcm.as_ref().map_or(0, |w| w.get_font_mapping_id(vs::DEFAULT_FONT_MAPPING));
        li.set_font(wcm.and_then(|w| w.system_font(id)));
    }
    let colors = [(props::COLOR_NORMAL, 0), (props::COLOR_DISABLED, 1), (props::COLOR_HIGHLIGHT, 2)];
    for (id, idx) in colors {
        if let Some(c) = native_color(params, id) {
            li.set_font_color(idx, c);
        }
    }
    for i in 0..4u32 {
        if let Some(c) = native_color(params, props::OUTLINE_COLOR_0 + i) {
            li.set_outline_color(i, c);
        }
    }
    if let Some(c) = native_color(params, props::HIGHLIGHT_FILL) {
        li.set_highlight_fill_color(c);
    }
    if let Some(mut v) = script_props::get_property_u32(params, props::HIGHLIGHT_ALPHA) {
        if v >= 256 {
            v = 255;
        }
        li.set_highlight_fill_alpha(v.to_f32_lossy() / 255.0);
    }
    if let Some(v) = script_props::get_property_u32(params, props::FILLED) {
        li.set_filled(v != 0);
    }
    if let Some(s) = script_props::get_property_u32(params, props::STYLE) {
        match s {
            61450 => {
                li.set_outline_type(outline_type::FLAT);
            }
            3586 => {
                li.set_outline_type(outline_type::DOUBLE_BEVEL);
            }
            3585 => {
                li.set_outline_type(outline_type::BEVEL);
            }
            _ => {}
        }
    }
    if let Some(text) = script_props::get_property_string(params, props::GUTTERS)
        && !text.is_empty()
    {
        let commas = text.bytes().filter(|&c| c == b',').count();
        if commas == 3 {
            let v = scan4(text);
            li.set_gutters(v[0].trunc::<i8>(), v[1].trunc::<i8>(), v[2].trunc::<i8>(), v[3].trunc::<i8>());
        } else if commas == 1 {
            let v = scan4(text);
            li.set_gutters(v[0].trunc::<i8>(), v[1].trunc::<i8>(), v[0].trunc::<i8>(), v[1].trunc::<i8>());
        }
    }
}

impl Drop for WinLineInput {
    /// Destructor: hides the window, clears the font, then shuts down the base window.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}
