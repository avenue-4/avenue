//! A list of strings, each with a 32-bit data word, drawn one per line under a single selection.
//! When the lines do not fit, a vertical scrollbar child (ID 1131932204) is created through the control manager and driven through `WinScrollbarInterface`; `Paint` reads the top line back from it.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use super::scrollbar::{self, WinScrollbarInterface};
use super::value_support::{self as vs, Timer, timer_units};
use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::draw_support;
use crate::flags::ENABLED;
use crate::ids;
use crate::message::{Message, msg, vk};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

/// AddCls(1432, `CreateWinListBox`) → `new WinListBox(0)`.
pub const CLSID_GZWIN_LIST_BOX: u32 = ids::CLSID_GZWIN_LIST_BOX;
/// Answers IID 1093805099 with this list-box interface; any other IID is passed to the base window's query.
pub const IID_IGZWINLISTBOX: u32 = ids::IID_IGZWINLISTBOX;
/// WinScrollbarInterface, the IID every scrollbar lookup asks for (0x61325A2D).
pub const IID_IGZWINSCROLLBAR: u32 = ids::IID_IGZWINSCROLLBAR;

/// `emit_selection_changed_msg`: `{3, 0x08710E0F, GetID(), GetSelection()}`.
pub const NOTIFY_SELECTION_CHANGED: u32 = 0x0871_0E0F;
/// `emit_dblclick_msg`: `{3, 0x08710E10, GetID(), GetSelection()}`.
pub const NOTIFY_DOUBLE_CLICK: u32 = 0x0871_0E10;

/// `AddScrollBar`: CreateScrollbar(0x4377EA2C, 2, 0, 0, 0); every lookup
/// (`GetChildAs`, `ChildExists`, `GetChildWindowFromID`) uses it.
pub const SCROLLBAR_VERTICAL_ID: u32 = 0x4377_EA2C;
/// `SetFlag` and `RemoveScrollBar` also look up 0x4377EA2D (nothing creates
/// it; `SetScrollBarImageHorizontal` returns false).
pub const SCROLLBAR_HORIZONTAL_ID: u32 = 0x4377_EA2D;
/// `AddScrollBar`: `CreateScrollbar` direction 2 (vertical).
pub const SCROLLBAR_DIRECTION: i32 = 2;
/// `AddScrollBar`: `sbw->SetW(16)`.
pub const SCROLLBAR_WIDTH: i32 = 16;

/// The "unset" colour word (ctor: `highlight_color`, `font_colors`, `outline_color_1`,
/// `outline_color_2` = 0xDEADBEEF; the getters and the paint routine test for it).
pub const COLOR_UNSET: u32 = 0xDEAD_BEEF;

/// `Paint`: `DrawTextLine` flags argument (`movl $0x8000000, 0x8(%rsp)`).
pub const TEXT_DRAW_FLAGS: u32 = 0x0800_0000;

/// Font colour index type; `SetFontColor` accepts 0..=2.
pub mod font_color {
    /// Font colour of an enabled line.
    pub const NORMAL: u32 = 0;
    /// Font colour for every line of a disabled box.
    pub const DISABLED: u32 = 1;
    /// Font colour for the selected line when the highlight is drawn.
    pub const HIGHLIGHT: u32 = 2;
}

/// Init / `ResizeBoxToFitContentsHorizontal`: `WCM()->SystemFont(0x68963C4C)`
/// when no font is set.
pub const SYS_FONT_DEFAULT: i32 = 1754676300;
/// Init (dropped): `WCM()->SystemBMP(0xE8963EE5)` as the popup background.
pub const SYS_BMP_POPUP_BACKGROUND: i32 = -392806683;
/// ctor: `SetFillColor(WCM()->DefaultColor(0x28963FA8))` (white).
pub const COLOR_FILL: i32 = 680935336;
/// Init: outline colour 1 from `DefaultColor(0xA8963FAD)`.
pub const COLOR_OUTLINE_1: i32 = -1466548307;
/// Init: outline colour 2 from `DefaultColor(0x08963FAF)`.
pub const COLOR_OUTLINE_2: i32 = 144064431;
/// Init: font colour 1 (disabled) from `DefaultColor(0x08963FB9)`.
pub const COLOR_FONT_DISABLED: i32 = 144064441;
/// Init: font colour 2 (highlighted) from `DefaultColor(0x28963FBC)`.
pub const COLOR_FONT_HIGHLIGHT: i32 = 680935356;
/// Init: highlight colour from `DefaultColor(0x88963FB4)`.
pub const COLOR_HIGHLIGHT: i32 = -2003419212;

/// A list entry: a text string and a 32-bit data word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListEntry {
    pub text: String,
    pub data: u32,
}

/// `a / b` as the `idivl` the original executes; the original faults when
/// the line height is 0 (no font, no minimum height, no line background),
/// here the quotient is 0.
fn idiv(a: i32, b: i32) -> i32 {
    if b == 0 { 0 } else { a.wrapping_div(b) }
}

/// The WinListBox data (offsets in the comments).
pub struct WinListBox {
    st: RefCell<WinListBoxState>,
    pub win: Window,
    /// The font, as a shared `FontInterface` pointer.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The popup background buffer, set by the popup background setter. It is drawn with
    /// the edge blit routine when the box is dropped.
    popup_background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The line item background buffer, set by the line item background setter. It is tiled
    /// over the text area.
    line_item_background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The image set by the vertical scrollbar image setter.
    scrollbar_image_vertical: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The horizontal image, which is never set; it is released on shutdown.
    scrollbar_image_horizontal: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A timer (in milliseconds) for the double click.
    double_click_timer: Timer,
}

/// Plain-data state of [`WinListBox`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinListBoxState {
    /// A list of `ListEntry` values.
    entries: Vec<ListEntry>,
    /// Font colours, indexed by the font colour index (ctor 0xDEADBEEF each).
    font_colors: [u32; 3],
    /// Alpha of the highlight fill (set to 1.0 by the constructor).
    highlight_fill_alpha: f32,
    /// Highlight colour, packed RGB (ctor 0xDEADBEEF).
    highlight_color: u32,
    /// Starts at -1 (set by the constructor).
    selection: i32,
    /// Starts at 0 (set by the constructor).
    visible_lines: i32,
    /// Starts at 0 (set by the constructor).
    index_of_top_line: i32,
    /// Starts at 10 (set by the constructor).
    line_height: i32,
    /// Starts at 0 and is changed by the minimum line height setter.
    minimum_line_height: i32,
    /// Whether the entries are sorted; set by the should-sort setter.
    should_sort: bool,
    /// Whether the outline is drawn; set by the outline drawing setter.
    outline_drawing: bool,
    /// Whether a sunken rectangle is drawn; set by the draw sunken rect setter.
    draw_sunken_rect: bool,
    /// The constructor argument, also set by the drop setter.
    drop: bool,
    /// Resize vertically to fit the contents (ctor 1; set by the fit-to-contents resize call).
    resize_to_contents: bool,
    /// Resize horizontally to fit the contents (set by the horizontal fit-to-contents resize call).
    resize_to_contents_horizontal: bool,
    /// A double click is reported on the next button up.
    double_click_pending: bool,
    /// The line of the last button down (ctor -1).
    last_click_index: i32,
    /// Outline colours, packed RGB (ctor 0xDEADBEEF).
    outline_color_1: u32,
    outline_color_2: u32,
    /// Scrollbar gutters, set by the scrollbar gutters setter (ctor 3, 0); the first is the
    /// gap left of the scrollbar.
    scrollbar_gutter_1: i8,
    scrollbar_gutter_2: i8,
    /// Text gutters, set by the text gutters setter (ctor 3, 1).
    text_gutter_h: i8,
    text_gutter_v: i8,
    /// Scrollbar enabled flags (ctor 1, 0), set by the enable scrollbar call.
    vertical_scrollbar_enabled: bool,
    horizontal_scrollbar_enabled: bool,
    /// Whether the highlight is drawn, set by the highlight draw flag setter (ctor 1).
    highlight_draw_flag: bool,
    /// The rect set by the vertical scrollbar image setter. The constructor leaves it
    /// uninitialised; it is only read once an image was set with it.
    scrollbar_image_vertical_rect: Rect,
    /// Set by the use post message setter.
    use_post_msg: bool,
    /// Set while the dropped box sends mouse messages to the scrollbar.
    scrollbar_has_mouse: bool,
    line_count: i32,
}

impl WinListBox {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinListBoxState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinListBoxState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    /// Borrows one collection of the state.
    fn part<T>(&self, f: impl FnOnce(&WinListBoxState) -> &T) -> std::cell::Ref<'_, T> {
        std::cell::Ref::map(self.st.borrow(), f)
    }

    /// Mutably borrows one collection of the state.
    fn part_mut<T>(&self, f: impl FnOnce(&mut WinListBoxState) -> &mut T) -> std::cell::RefMut<'_, T> {
        std::cell::RefMut::map(self.st.borrow_mut(), f)
    }
}

impl WinListBox {
    /// Sets up the fields and the fill colour from `DefaultColor(680935336)`, then `SetOutlineDrawing(true)` when dropped, else `SetDrawSunkenRect(true)`.
    pub fn construct(drop: bool) -> WinListBox {
        let lb = WinListBox {
            win: Window::new(),
            st: RefCell::new(WinListBoxState {
                entries: Vec::new(),
                font_colors: [COLOR_UNSET; 3],
                highlight_fill_alpha: 1.0,
                highlight_color: COLOR_UNSET,
                selection: -1,
                visible_lines: 0,
                index_of_top_line: 0,
                line_height: 10,
                minimum_line_height: 0,
                should_sort: false,
                outline_drawing: false,
                draw_sunken_rect: false,
                drop: drop,
                resize_to_contents: true,
                resize_to_contents_horizontal: false,
                double_click_pending: false,
                last_click_index: -1,
                outline_color_1: COLOR_UNSET,
                outline_color_2: COLOR_UNSET,
                scrollbar_gutter_1: 3,
                scrollbar_gutter_2: 0,
                text_gutter_h: 3,
                text_gutter_v: 1,
                vertical_scrollbar_enabled: true,
                horizontal_scrollbar_enabled: false,
                highlight_draw_flag: true,
                scrollbar_image_vertical_rect: Rect::new(0, 0, 0, 0),
                use_post_msg: false,
                scrollbar_has_mouse: false,
                line_count: 0,
            }),
            font: RefCell::new(None),
            popup_background: RefCell::new(None),
            line_item_background: RefCell::new(None),
            scrollbar_image_vertical: RefCell::new(None),
            scrollbar_image_horizontal: RefCell::new(None),
            double_click_timer: Timer::new(timer_units::MILLISECONDS),
        };
        // `WCM()` is dereferenced unconditionally; without a control
        // manager the fill colour is left alone here.
        if let Some(wcm) = services::wcm() {
            lb.set_fill_color_native(wcm.default_color(COLOR_FILL));
        }
        if lb.rd(|s| s.drop) {
            lb.set_outline_drawing(true);
        } else {
            lb.set_draw_sunken_rect(true);
        }
        lb
    }

    /// `new WinListBox(drop)`.
    pub fn new(drop: bool) -> Rc<WinListBox> {
        win::finish_new(Self::construct(drop))
    }

    /// The items (the list of entries), in order.
    pub fn entries(&self) -> Vec<ListEntry> {
        self.part(|s| &s.entries).clone()
    }

    /// The font.
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }

    /// The highlight colour as stored, packed RGB.
    pub fn highlight_color_raw(&self) -> u32 {
        self.rd(|s| s.highlight_color)
    }

    /// The alpha used to fill the highlight.
    pub fn highlight_fill_alpha(&self) -> f32 {
        self.rd(|s| s.highlight_fill_alpha)
    }

    /// The font colours as stored.
    pub fn font_colors_raw(&self) -> [u32; 3] {
        [self.rd(|s| s.font_colors[0]), self.rd(|s| s.font_colors[1]), self.rd(|s| s.font_colors[2])]
    }

    /// The outline colours as stored, packed RGB.
    pub fn outline_colors_raw(&self) -> (u32, u32) {
        (self.rd(|s| s.outline_color_1), self.rd(|s| s.outline_color_2))
    }

    /// The minimum line height.
    pub fn minimum_line_height(&self) -> i32 {
        self.rd(|s| s.minimum_line_height)
    }

    /// The resize-to-contents flags.
    pub fn resize_to_contents_flags(&self) -> (bool, bool) {
        (self.rd(|s| s.resize_to_contents), self.rd(|s| s.resize_to_contents_horizontal))
    }

    /// The popup background.
    pub fn popup_background(&self) -> Option<Rc<dyn BufferInterface>> {
        self.popup_background.borrow().clone()
    }

    /// The line item background.
    pub fn line_item_background(&self) -> Option<Rc<dyn BufferInterface>> {
        self.line_item_background.borrow().clone()
    }

    /// The vertical scrollbar image and rect.
    pub fn scroll_bar_image_vertical(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        (self.scrollbar_image_vertical.borrow().clone(), self.rd(|s| s.scrollbar_image_vertical_rect))
    }

    /// Whether a double click is pending.
    pub fn double_click_pending(&self) -> bool {
        self.rd(|s| s.double_click_pending)
    }

    /// The line of the last button down.
    pub fn last_click_index(&self) -> i32 {
        self.rd(|s| s.last_click_index)
    }

    /// The dropped box's "mouse goes to the scrollbar" byte.
    pub fn scrollbar_has_mouse(&self) -> bool {
        self.rd(|s| s.scrollbar_has_mouse)
    }

    /// `GetChildAs(1131932204, WinScrollbarInterface)`: the vertical scrollbar.
    pub fn vertical_scrollbar(&self) -> Option<WinRef> {
        self.get_child_as(SCROLLBAR_VERTICAL_ID, IID_IGZWINSCROLLBAR)
            .filter(|w| scrollbar::as_scrollbar(&**w).is_some())
    }

    // -----------------------------------------------------------------
    // The class-vtable methods the interface does not have
    // -----------------------------------------------------------------

    /// Handles a character message: calls `scroll_to_first_letter` with the character as a signed
    /// byte unless capturing; always returns false. (Nothing routes character messages here: the
    /// base window's character handler is not overridden.)
    pub fn character(&self, ch: u32) -> bool {
        if !vs::am_capturing(self) {
            self.scroll_to_first_letter((ch.trunc::<u8>()).cast_signed());
        }
        false
    }

    /// Sets the popup background buffer. Only the buffer's reference counts change; no other work
    /// is done.
    pub fn set_popup_background_buffer(&self, buffer: Option<Rc<dyn BufferInterface>>) {
        let old = std::mem::replace(&mut *self.popup_background.borrow_mut(), buffer);
        drop(old);
    }

    /// Returns the text at an index, going through `get_string_address_from_index`.
    pub fn get_string_from_index_rz(&self, index: i32) -> Option<String> {
        let i = self.get_string_address_from_index(index)?;
        self.part(|s| &s.entries).get(i).map(|e| e.text.clone())
    }

    /// Finds the first item whose text has the same length and bytes.
    pub fn get_index_from_string_rz(&self, text: &str) -> Option<i32> {
        self.part(|s| &s.entries)
            .iter()
            .position(|e| e.text.as_bytes() == text.as_bytes())
            .map(framework::cast::IntCast::trunc::<i32>)
    }

    /// Removes the first string equal to `text` by removing its index; false when there is none.
    /// Returns the result of that index removal.
    pub fn remove_string_rz(&self, text: &str) -> bool {
        match self.get_index_from_string_rz(text) {
            Some(i) => self.remove_string_index(i),
            None => false,
        }
    }

    /// Recalculates all metrics: the line height is the largest of the minimum height, the line
    /// background's height and the font's line height; `visibleLines = (GetH() - 2 * textGutterV) /
    /// lineHeight` (0 for a zero line height). No invalidation.
    pub fn calculate_all_metrics(&self) {
        let mut lh = self.rd(|s| s.minimum_line_height);
        self.upd(|s| s.line_height = lh);
        let bg = self.line_item_background.borrow().clone();
        if let Some(bg) = bg {
            let h = bg.height().cast_signed();
            lh = if lh > h { self.rd(|s| s.line_height) } else { h };
            self.upd(|s| s.line_height = lh);
        }
        let font = self.font.borrow().clone();
        if let Some(font) = font {
            let h = font.get_line_height();
            lh = if lh > h { self.rd(|s| s.line_height) } else { h };
            self.upd(|s| s.line_height = lh);
        }
        let v = if lh == 0 {
            0
        } else {
            let g = i32::from(self.rd(|s| s.text_gutter_v));
            idiv(self.get_h().wrapping_sub(g.wrapping_mul(2)), lh)
        };
        self.upd(|s| s.visible_lines = v);
    }

    /// Returns the position of item `index` when `0 <= index < line_count` (the loop compares the
    /// index with an unsigned counter). The original walks `line_count` nodes, past the end of a
    /// shorter list into the list head; such an index finds nothing here.
    pub fn get_string_address_from_index(&self, index: i32) -> Option<usize> {
        let n = self.rd(|s| s.line_count);
        if n <= index {
            return None;
        }
        let i = index.cast_unsigned();
        if i < n.cast_unsigned() && (i as usize) < self.part(|s| &s.entries).len() { Some(i as usize) } else { None }
    }

    /// Removes the item at `index`; false when the list is empty. -2 and any index at or past the end remove the last item, 0 removes the first; otherwise the node at the index is erased.
    /// A negative index other than -2 finds no node, but the line count is still decremented, so the two fall out of step.
    pub fn remove_string_at_index(&self, index: i32) -> bool {
        let n = self.rd(|s| s.line_count);
        if n == 0 {
            return false;
        }
        {
            let mut e = self.part_mut(|s| &mut s.entries);
            if index == -2 || (index != 0 && n <= index) {
                e.pop();
            } else if index == 0 {
                if !e.is_empty() {
                    e.remove(0);
                }
            } else if index > 0 && (index.wrap::<usize>()) < e.len() {
                e.remove(index.wrap::<usize>());
            }
        }
        {
            let v = n.wrapping_sub(1);
            self.upd(|s| s.line_count = v);
        };
        true
    }

    /// Inserts `entry` at `index`: -2 and any index at or past the line count append, 0 prepends, otherwise the entry goes before the node at the index.
    /// A negative index other than -2 inserts nothing, yet the line count is still incremented.
    pub fn insert_entry_at_index(&self, index: i32, entry: &ListEntry) -> bool {
        if index == -2 {
            self.part_mut(|s| &mut s.entries).push(entry.clone());
        } else if index == 0 {
            self.part_mut(|s| &mut s.entries).insert(0, entry.clone());
        } else if self.get_line_count() <= index {
            self.part_mut(|s| &mut s.entries).push(entry.clone());
        } else {
            let mut e = self.part_mut(|s| &mut s.entries);
            if index > 0 && (index.wrap::<usize>()) < e.len() {
                e.insert(index.wrap::<usize>(), entry.clone());
            }
        }
        {
            let v = self.rd(|s| s.line_count).wrapping_add(1);
            self.upd(|s| s.line_count = v);
        };
        true
    }

    /// Updates the scrollbar: with a scrollbar and visible lines, the range is 0 to
    /// `max(line_count - visible_lines, 0)`, the line and page count is `line_count` /
    /// `visible_lines` + 1, and the value is `index_of_top_line`.
    pub fn set_scroll_bar_value(&self) {
        let Some(w) = self.vertical_scrollbar() else { return };
        let Some(sb) = scrollbar::as_scrollbar(&*w) else { return };
        let visible = self.rd(|s| s.visible_lines);
        if visible == 0 {
            return;
        }
        let max = self.get_line_count().wrapping_sub(self.rd(|s| s.visible_lines)).max(0);
        WinScrollbarInterface::set_min_max(sb, 0, max);
        let pages = idiv(self.get_line_count(), self.rd(|s| s.visible_lines)).wrapping_add(1);
        WinScrollbarInterface::set_line_and_page_count(sb, max.cast_unsigned(), pages.cast_unsigned());
        WinScrollbarInterface::set_value(sb, self.get_index_of_top_line());
    }

    /// Sizes the scrollbar: it keeps its width and fills the right edge, running from `GetW() - w`
    /// to `GetW()` across the full height.
    pub fn set_scroll_bar_sizes(&self) {
        let Some(w) = self.vertical_scrollbar() else { return };
        let Some(sb) = scrollbar::as_scrollbar(&*w) else { return };
        let sbw = WinScrollbarInterface::as_igzwin(sb);
        let width = sbw.get_w();
        let (lw, lh) = (self.get_w(), self.get_h());
        sbw.set_area(lw.wrapping_sub(width), 0, lw, lh);
    }

    /// Adds the vertical scrollbar when it is enabled and not already there; there is no horizontal
    /// one. It creates the scrollbar through the control manager with arguments `1131932204, 2, 0,
    /// 0, 0`, sets up its image with the vertical image (its rect when it is not empty, else the
    /// image's area), sets its width to 16, adds it as a child, brings it to the front, then calls
    /// `set_scroll_bar_sizes` and `set_scroll_bar_value`. Always returns true. (The original
    /// dereferences a null control manager or scrollbar; here nothing is added then.)
    pub fn add_scroll_bar(&self, vertical: bool, _horizontal: bool) -> bool {
        if !vertical || !self.rd(|s| s.vertical_scrollbar_enabled) {
            return true;
        }
        if self.child_exists_id(SCROLLBAR_VERTICAL_ID) {
            return true;
        }
        let Some(wcm) = services::wcm() else { return true };
        let Some(w) = wcm.create_scrollbar(SCROLLBAR_VERTICAL_ID, SCROLLBAR_DIRECTION, 0, 0, 0) else { return true };
        let Some(sb) = scrollbar::as_scrollbar(&*w) else { return true };
        let image = self.scrollbar_image_vertical.borrow().clone();
        if let Some(img) = image {
            let r = self.rd(|s| s.scrollbar_image_vertical_rect);
            let rect = if r.right > r.left && r.bottom > r.top { r } else { img.get_buffer_area() };
            WinScrollbarInterface::image_setup(sb, &rect, Some(img), 0);
        }
        WinScrollbarInterface::as_igzwin(sb).set_w(SCROLLBAR_WIDTH);
        self.child_add(&w);
        self.child_to_front(&w);
        self.set_scroll_bar_sizes();
        self.set_scroll_bar_value();
        true
    }

    /// Removes the requested scrollbar children with `child_delete`.
    pub fn remove_scroll_bar(&self, vertical: bool, horizontal: bool) {
        if vertical && let Some(w) = self.get_child_window_from_id(SCROLLBAR_VERTICAL_ID) {
            self.child_delete(&w);
        }
        if !horizontal {
            return;
        }
        if let Some(w) = self.get_child_window_from_id(SCROLLBAR_HORIZONTAL_ID) {
            self.child_delete(&w);
        }
    }

    /// The notification both emitters send: it is sent to the target directly, or posted when
    /// `use_post_msg` is set; `{3, code, GetID(), (int64)GetSelection()}`.
    fn emit(&self, code: u32) -> bool {
        let id = u64::from(self.get_id());
        let sel = i64::from(self.get_selection()).cast_unsigned();
        if self.rd(|s| s.use_post_msg) {
            self.post_msg_to_notification_target(msg::COMMAND, u64::from(code), id, sel);
        } else {
            vs::send_to_notification_target(self, msg::COMMAND, u64::from(code), id, sel);
        }
        true
    }

    /// Emits the selection-changed notification.
    pub fn emit_selection_changed_msg(&self) -> bool {
        self.emit(NOTIFY_SELECTION_CHANGED)
    }

    /// Emits the double-click notification.
    pub fn emit_dblclick_msg(&self) -> bool {
        self.emit(NOTIFY_DOUBLE_CLICK)
    }

    /// Ends the dialog with `code`, only when dropped: posts a message with `code` (zero-extended)
    /// to the window manager. The modal loop returns it.
    pub fn end_dialog(&self, code: u32) -> bool {
        if !self.rd(|s| s.drop) {
            return false;
        }
        if let Some(m) = self.get_window_manager() {
            m.win_msg_post(msg::END_MODAL, self.win.handle(), u64::from(code));
        }
        true
    }

    /// Forwards to `emit_selection_changed_msg`.
    pub fn send_selection_changed_msg(&self) -> bool {
        self.emit_selection_changed_msg()
    }

    /// Forwards to `emit_dblclick_msg`.
    pub fn send_dblclick_msg(&self) -> bool {
        self.emit_dblclick_msg()
    }

    /// The resizes `InsertString`, `ModifyString` and `RemoveString` run for a
    /// dropped box.
    fn resize_dropped(&self) {
        if self.rd(|s| s.drop) {
            if self.rd(|s| s.resize_to_contents) {
                self.resize_box_to_fit_contents();
            }
            if self.rd(|s| s.resize_to_contents_horizontal) {
                self.resize_box_to_fit_contents_horizontal();
            }
        }
    }

    /// The scrollbar's `DoMessage` for a forwarded mouse message: `{type,
    /// (int64)x, (int64)y, (uint64)flags}` in the scrollbar's coordinates
    /// (the flags go to p3 as they are, not shifted).
    fn forward_mouse(sbw: &dyn WinInterface, kind: u32, x: i32, y: i32, flags: u32) -> bool {
        let mut m = Message::new(kind, i64::from(x).cast_unsigned(), i64::from(y).cast_unsigned(), u64::from(flags));
        sbw.do_message(&mut m)
    }

    /// `WM()->GetCapture() == sbw`.
    fn capture_is(w: &WinRef) -> bool {
        services::wm().and_then(|m| m.get_capture()).is_some_and(|c| c.win().handle() == w.win().handle())
    }

    // -----------------------------------------------------------------
    // Paint helpers
    // -----------------------------------------------------------------

    /// The text of one line as `Paint` prepares it, and whether a colour
    /// applies (the `-0x78(%rbp)` byte). `color` carries the colour across
    /// lines like the original's `-0x2c(%rbp)`.
    fn paint_line_text(
        &self,
        text: &[u8],
        selected_highlight: bool,
        enabled: bool,
        color: &mut u32,
        rgb: &mut [u32; 3],
    ) -> (Vec<u8>, bool) {
        let mut t = text.to_vec();
        let mut has_color;
        if enabled {
            let c = if selected_highlight {
                self.rd(|s| s.font_colors[font_color::HIGHLIGHT as usize])
            } else {
                self.rd(|s| s.font_colors[font_color::NORMAL as usize])
            };
            has_color = c != COLOR_UNSET;
            if has_color {
                *color = c;
            }
            if begins_with(&t, b"#") {
                if begins_with(&t, b"##") {
                    t = mid(&t, 1);
                } else if t.len() >= 7 {
                    // Appends a NUL byte before the scan, so the `mid(7)` that follows keeps a trailing NUL in the text that is measured and drawn.
                    t.push(0);
                    scan_hex_color(&t, rgb);
                    *color = self.make_fill_color(rgb[0].trunc::<u8>(), rgb[1].trunc::<u8>(), rgb[2].trunc::<u8>());
                    t = mid(&t, 7);
                    has_color = true;
                } else {
                    t.clear();
                }
            }
        } else {
            let c = self.rd(|s| s.font_colors[font_color::DISABLED as usize]);
            has_color = c != COLOR_UNSET;
            if has_color {
                *color = c;
            }
            if begins_with(&t, b"#") {
                if begins_with(&t, b"##") {
                    t = mid(&t, 1);
                } else if t.len() >= 7 {
                    t = mid(&t, 7);
                } else {
                    t.clear();
                }
            }
        }
        (t, has_color)
    }
}

/// True when `s` has at least `prefix.len()` bytes and its first bytes equal `prefix`.
fn begins_with(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && &s[..prefix.len()] == prefix
}

/// Returns the bytes from `start` onward; empty when the length is at most `start`.
fn mid(s: &[u8], start: usize) -> Vec<u8> {
    if s.len() <= start { Vec::new() } else { s[start..].to_vec() }
}

/// `sscanf(s, "#%02x%02x%02x", &r, &g, &b)` on the C string, the low byte of
/// each. A conversion sscanf does not make leaves an uninitialised stack
/// word in the original; it is 0 here.
fn scan_hex_color(s: &[u8], out: &mut [u32; 3]) {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    let s = &s[..end];
    if s.first() != Some(&b'#') {
        return;
    }
    let mut i = 1;
    for slot in out.iter_mut() {
        while i < s.len() && s[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut width = 2;
        let mut neg = false;
        if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
            neg = s[i] == b'-';
            i += 1;
            width -= 1;
        }
        let start = i;
        let mut v: u32 = 0;
        while width > 0 && i < s.len() && s[i].is_ascii_hexdigit() {
            v = v * 16 + (s[i] as char).to_digit(16).unwrap_or(0);
            i += 1;
            width -= 1;
        }
        if i == start {
            break;
        }
        *slot = if neg { v.wrapping_neg() } else { v };
    }
}

/// The `%d` conversions of an sscanf format made of `%d` and literal
/// characters (the formats the list box and option group interpreters use:
/// `"%d"`, `"(%d,%d)"`, `"(%d,%d,%d,%d)"`, `"(%d,%d,%d)(%d,%d,%d)"`, …).
/// `%d` skips white space and reads an optional sign and decimal digits; a
/// white-space format character skips any white space; any other format
/// character must match the input. Returns the values converted before the
/// first mismatch (sscanf's count is their number).
pub fn scan_format_ints(s: &str, fmt: &str) -> Vec<i32> {
    let b = s.as_bytes();
    let f = fmt.as_bytes();
    let mut i = 0;
    let mut k = 0;
    let mut out = Vec::new();
    while k < f.len() {
        if f[k] == b'%' && f.get(k + 1) == Some(&b'd') {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let mut neg = false;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                neg = b[i] == b'-';
                i += 1;
            }
            let start = i;
            let mut v: i64 = 0;
            while i < b.len() && b[i].is_ascii_digit() {
                v = v.wrapping_mul(10).wrapping_add(i64::from(b[i] - b'0'));
                i += 1;
            }
            if i == start {
                return out;
            }
            out.push(if neg { v.wrapping_neg().trunc::<i32>() } else { v.trunc::<i32>() });
            k += 2;
        } else if f[k].is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            k += 1;
        } else {
            if i >= b.len() || b[i] != f[k] {
                return out;
            }
            i += 1;
            k += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Sort: std::sort (libc++ __sort) with Comparator{LM()->GetLanguageUtility(0)}
// ---------------------------------------------------------------------------

/// Both strings go through the locale encoding conversion, then are compared as C strings: byte-exact when `case_sensitive`, otherwise ignoring ASCII case.
/// The conversion depends on the C locale's code page; the bytes are compared as they are here (identical for ASCII).
pub fn compare_strings(a: &[u8], b: &[u8], case_sensitive: bool) -> i32 {
    let cut = |s: &[u8]| -> Vec<u8> {
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        s[..end].to_vec()
    };
    let (mut x, mut y) = (cut(a), cut(b));
    if !case_sensitive {
        x.make_ascii_lowercase();
        y.make_ascii_lowercase();
    }
    let mut i = 0;
    loop {
        let ca = i32::from(x.get(i).copied().unwrap_or(0));
        let cb = i32::from(y.get(i).copied().unwrap_or(0));
        if ca != cb || ca == 0 {
            return ca - cb;
        }
        i += 1;
    }
}

/// The Comparator of Sort: `CompareStrings(a, b, true) < 0` (the inlined
/// call `*0xb0(%rax)` with `ecx = 1` in __sort3).
fn entry_less(a: &ListEntry, b: &ListEntry) -> bool {
    compare_strings(a.text.as_bytes(), b.text.as_bytes(), true) < 0
}

type Less<T> = dyn Fn(&T, &T) -> bool;

/// Sorts `v` with an unstable libc++-style algorithm: insertion sort for short inputs (up to 6 elements), and a median-of-5 pivot for larger ones (from 1000 elements).
/// The body is [`framework::libcxx::sort_nontrivial`]. It is ported exactly because the sort is not stable: equal strings end up in the order this algorithm leaves them.
pub fn libcxx_sort<T>(v: &mut [T], less: &Less<T>) {
    framework::libcxx::sort_nontrivial(v, |a, b| less(a, b));
}

// ---------------------------------------------------------------------------
// Window overrides
// ---------------------------------------------------------------------------

impl WinInterface for WinListBox {
    // Interface IDs answered by this type, checked in order: 1093805099 for the list-box interface, then the base window's.
    crate::win_interface_ids! { WinListBox { dyn WinListBoxInterface } }
    fn as_list_box_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinListBoxInterface>> {
        Some(self)
    }
    fn set_font_face(&self) -> Option<&dyn crate::controls::gen_dlg::ControlSetFont> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::ListBox(self))
    }
    crate::impl_win_plumbing!(win);

    /// Initialises the window. With a control manager, fills in the defaults still unset (the system font 1754676300, the outline colours, font colours 1 and 2, the highlight colour).
    /// A dropped box then sizes itself to its contents, scrolls the selection into view, captures the mouse and uses the system bitmap -392806683 as its popup background. Then creates the scrollbar and metrics, and initialises the base window.
    fn init(&self) -> bool {
        if vs::get_init_flag(self) {
            return true;
        }
        let wcm = services::wcm();
        if let Some(m) = wcm.as_ref() {
            if self.font.borrow().is_none() {
                self.set_font(m.system_font(SYS_FONT_DEFAULT));
            }
            if self.rd(|s| s.outline_color_1) == COLOR_UNSET {
                let c = self.convert_native_to_packed_rgb(m.default_color(COLOR_OUTLINE_1));
                self.upd(|s| s.outline_color_1 = c);
            }
            if self.rd(|s| s.outline_color_2) == COLOR_UNSET {
                let c = self.convert_native_to_packed_rgb(m.default_color(COLOR_OUTLINE_2));
                self.upd(|s| s.outline_color_2 = c);
            }
            if self.rd(|s| s.font_colors[1]) == COLOR_UNSET {
                self.set_font_color(font_color::DISABLED, m.default_color(COLOR_FONT_DISABLED));
            }
            if self.rd(|s| s.font_colors[2]) == COLOR_UNSET {
                self.set_font_color(font_color::HIGHLIGHT, m.default_color(COLOR_FONT_HIGHLIGHT));
            }
            if self.rd(|s| s.highlight_color) == COLOR_UNSET {
                self.set_highlight_color(m.default_color(COLOR_HIGHLIGHT));
            }
        }
        if self.rd(|s| s.drop) {
            self.calculate_all_metrics();
            if self.rd(|s| s.resize_to_contents) {
                self.resize_box_to_fit_contents();
            }
            if self.rd(|s| s.resize_to_contents_horizontal) {
                self.resize_box_to_fit_contents_horizontal();
            }
            self.set_index_of_top_line(0);
            self.put_index_in_view(self.rd(|s| s.selection));
            vs::set_capture(self);
            if let Some(m) = wcm.as_ref()
                && self.popup_background.borrow().is_none()
            {
                self.set_popup_background_buffer(m.system_bmp(SYS_BMP_POPUP_BACKGROUND));
            }
        }
        self.set_scroll_bar_sizes();
        self.set_scroll_bar_value();
        self.calculate_all_metrics();
        base::init(self)
    }

    /// Hides the window, releases the popup and line backgrounds, the font and the scrollbar images, then shuts down the base window.
    fn shutdown(&self) -> bool {
        self.hide_window();
        let a = self.popup_background.borrow_mut().take();
        drop(a);
        let b = self.line_item_background.borrow_mut().take();
        drop(b);
        let f = self.font.borrow_mut().take();
        drop(f);
        let c = self.scrollbar_image_vertical.borrow_mut().take();
        drop(c);
        let d = self.scrollbar_image_horizontal.borrow_mut().take();
        drop(d);
        base::shutdown(self)
    }

    /// Sets the area through the base window and recalculates all metrics. When the size changed, updates the scrollbar sizes and value. Then invalidates this window and its parents.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let changed = !(r.wrapping_sub(l) == self.get_w() && b.wrapping_sub(t) == self.get_h());
        base::set_area(self, l, t, r, b);
        self.calculate_all_metrics();
        if changed {
            self.set_scroll_bar_sizes();
            self.set_scroll_bar_value();
        }
        self.invalidate_self_and_parents();
    }

    /// Setting the enabled flag (2) first sets it on both scrollbars; then the base window's flag handling runs.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        if mask == ENABLED {
            for id in [SCROLLBAR_VERTICAL_ID, SCROLLBAR_HORIZONTAL_ID] {
                if let Some(w) = self.get_child_as(id, IID_IGZWINSCROLLBAR)
                    && let Some(sb) = scrollbar::as_scrollbar(&*w)
                {
                    WinScrollbarInterface::as_igzwin(sb).set_flag(ENABLED, on);
                }
            }
        }
        base::set_flag(self, mask, on)
    }

    /// Draws into the area less the scrollbar, whose value gives the top line.
    /// Draws the line background tiled or filled with the fill colour; a dropped box's popup frame, using a third of the image as the tile; and the highlight bar behind the selected line (only with the flag, a fill alpha of exactly 1.0, and the line in view).
    /// With a font, draws the visible lines from the top line: font colour by state, a `#RRGGBB` prefix sets a colour, and `##` is a literal `#`. Each line is cut to what fits in the width and drawn onto the buffer.
    /// Last, the sunken 3D outline or the plain outline. Without a font nothing after the highlight is drawn.
    fn on_paint(&self) -> bool {
        let mut r = self.win.area_to_draw_to();
        if let Some(w) = self.vertical_scrollbar()
            && let Some(sb) = scrollbar::as_scrollbar(&*w)
        {
            let sw = WinScrollbarInterface::as_igzwin(sb).get_w();
            r.right = r.right.wrapping_sub(sw.wrapping_add(i32::from(self.rd(|s| s.scrollbar_gutter_1))));
            {
                let v = WinScrollbarInterface::get_value(sb);
                self.upd(|s| s.index_of_top_line = v);
            };
        }
        // The original reads the draw context without a check.
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let bg = self.line_item_background.borrow().clone();
        if let Some(bg) = bg {
            let src = bg.get_buffer_area();
            dc.blt_tiled(&bg, &src, &r, 0, 0);
        } else {
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&r);
        }
        if self.rd(|s| s.drop) {
            let popup = self.popup_background.borrow().clone();
            if let Some(p) = popup {
                // `imulq $0xaaaaaaab; shrq $0x21`: unsigned thirds.
                let src = Rect::new(0, 0, (p.width() / 3).cast_signed(), (p.height() / 3).cast_signed());
                draw_support::draw_blt_edge(&*dc, &p, &src, &r, false);
            }
        }
        if self.rd(|s| s.highlight_draw_flag) {
            let alpha = self.rd(|s| s.highlight_fill_alpha);
            // ucomiss/jne/jnp: a NaN alpha passes this test.
            let sel = self.rd(|s| s.selection);
            if !(alpha == 0.0) && sel >= 0 && self.is_index_in_view(sel) {
                let lh = self.rd(|s| s.line_height);
                let top = (sel.wrapping_sub(self.rd(|s| s.index_of_top_line)))
                    .wrapping_mul(lh)
                    .wrapping_add(r.top)
                    .wrapping_add(i32::from(self.rd(|s| s.text_gutter_v)));
                let bottom = top.wrapping_add(lh).min(r.bottom);
                let hl = Rect::new(r.left + 1, top, r.right - 1, bottom);
                if self.rd(|s| s.highlight_fill_alpha) == 1.0 {
                    dc.set_color(self.rd(|s| s.highlight_color));
                    dc.fill(&hl);
                }
            }
        }
        let font = self.font.borrow().clone();
        let Some(font) = font else { return true };
        // Skip the lines above the top line (as far as the list goes).
        let top_line = self.rd(|s| s.index_of_top_line);
        let lines: Vec<Vec<u8>> = self.part(|s| &s.entries).iter().map(|e| e.text.as_bytes().to_vec()).collect();
        let mut skipped: i32 = 0;
        while skipped < top_line && (skipped.wrap::<usize>()) < lines.len() {
            skipped += 1;
        }
        let gutter_h = i32::from(self.rd(|s| s.text_gutter_h));
        let x = r.left.wrapping_add(gutter_h);
        let gutter_v = i32::from(self.rd(|s| s.text_gutter_v));
        let lh = self.rd(|s| s.line_height);
        let font_lh = font.get_line_height();
        if (skipped.wrap::<usize>()) < lines.len() {
            let avail = r.right.wrapping_sub(gutter_h).wrapping_sub(x);
            let mut y = r.top.wrapping_add(gutter_v).wrapping_add(lh.wrapping_sub(font_lh) / 2);
            let mut color: u32 = 0;
            let mut rgb = [0u32; 3];
            let buffer = self.win.buffer_to_draw_to_ref();
            for (i, line) in (0i32..).zip(&lines[skipped.wrap::<usize>()..]) {
                if i >= self.rd(|s| s.visible_lines) {
                    break;
                }
                let enabled = self.get_flag(ENABLED);
                let selected = skipped + i == self.rd(|s| s.selection) && self.rd(|s| s.highlight_draw_flag);
                let (text, has_color) = self.paint_line_text(line, selected, enabled, &mut color, &mut rgb);
                if !text.is_empty() {
                    let mut unused = 0u32;
                    let fit = font.calculate_chars_to_fit_in_width(&text, avail.cast_unsigned(), &mut unused) as usize;
                    let shown = &text[..fit.min(text.len())];
                    let c = if has_color { color } else { 0 };
                    // `draw_text_line` targets the buffer drawn to; the original passes it even
                    // when it is null.
                    if let Some(buf) = buffer.as_ref() {
                        font.draw_text_line(buf, x, y, shown, c, TEXT_DRAW_FLAGS, None, None);
                    }
                }
                y = y.wrapping_add(self.rd(|s| s.line_height));
            }
        }
        if self.rd(|s| s.draw_sunken_rect) {
            draw_support::draw_3d_rectangle_outline(
                &*dc,
                &r,
                self.rd(|s| s.outline_color_1),
                self.rd(|s| s.outline_color_2),
            );
        } else if self.rd(|s| s.outline_drawing) {
            draw_support::draw_rectangle_outline(&*dc, &r, self.rd(|s| s.outline_color_1), 1);
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure once the top line matches the vertical scrollbar (the paint
    /// copies the scrollbar's value into it first). Then hashes everything it reads: the entries, the selection
    /// and its highlight, the top line and line metrics, the colours, the gutters, the frame, the line and popup
    /// backgrounds, the font, the scrollbar's width and the fill colour (and every other setting kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let top = self.rd(|s| s.index_of_top_line);
        let mut scroll = None;
        if let Some(w) = self.vertical_scrollbar()
            && let Some(sb) = scrollbar::as_scrollbar(&*w)
        {
            let v = WinScrollbarInterface::get_value(sb);
            if v != top {
                return false;
            }
            scroll = Some((WinScrollbarInterface::as_igzwin(sb).get_w(), v));
        }
        scroll.hash(h);
        self.rd(|s| {
            for e in &s.entries {
                (&e.text, e.data).hash(h);
            }
            (s.entries.len(), s.font_colors, s.highlight_color, s.selection, s.visible_lines, s.index_of_top_line)
                .hash(h);
            paint_hash::f32_bits(s.highlight_fill_alpha, h);
            (s.line_height, s.minimum_line_height, s.should_sort, s.outline_drawing, s.draw_sunken_rect, s.drop)
                .hash(h);
            (s.resize_to_contents, s.resize_to_contents_horizontal, s.outline_color_1, s.outline_color_2).hash(h);
            (s.scrollbar_gutter_1, s.scrollbar_gutter_2, s.text_gutter_h, s.text_gutter_v).hash(h);
            (s.vertical_scrollbar_enabled, s.horizontal_scrollbar_enabled, s.highlight_draw_flag).hash(h);
            paint_hash::rect(&s.scrollbar_image_vertical_rect, h);
            (s.use_post_msg, s.line_count).hash(h);
        });
        paint_hash::font(self.font.borrow().as_ref(), h);
        paint_hash::buffer(self.popup_background.borrow().as_ref(), h);
        paint_hash::buffer(self.line_item_background.borrow().as_ref(), h);
        paint_hash::buffer(self.scrollbar_image_vertical.borrow().as_ref(), h);
        paint_hash::buffer(self.scrollbar_image_horizontal.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Page Up, Page Down, Up and Down scroll or move the selection without notifying, then the selection is set with notification when it changed.
    /// Return re-selects the line (notifying) and reports a double click, or ends a dropped box with the selection. Escape ends a dropped box with -1.
    /// Every other key (Escape too when not dropped) is forwarded to the notification target as `{5, key, flags, 0}`, and swallowed (returns true) by a dropped box.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let old = self.rd(|s| s.selection);
        match key {
            vk::PRIOR => {
                self.scroll_page_up();
            }
            vk::NEXT => {
                self.scroll_page_down();
            }
            vk::UP => {
                self.move_line_up();
            }
            vk::DOWN => {
                self.move_line_down();
            }
            vk::RETURN => {
                self.set_selection(old, true);
                if !self.rd(|s| s.drop) {
                    return self.emit_dblclick_msg();
                }
                self.end_dialog(self.rd(|s| s.selection).cast_unsigned());
                return true;
            }
            vk::ESCAPE => {
                if !self.rd(|s| s.drop) {
                    return vs::send_to_notification_target(
                        self,
                        msg::KEY_DOWN,
                        u64::from(vk::ESCAPE),
                        u64::from(flags),
                        0,
                    );
                }
                self.end_dialog(u32::MAX);
                return true;
            }
            _ => {
                if self.rd(|s| s.drop) {
                    return true;
                }
                return vs::send_to_notification_target(self, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0);
            }
        }
        let sel = self.rd(|s| s.selection);
        if sel != old {
            self.set_selection(sel, true);
        }
        true
    }

    /// Swallowed when dropped; otherwise forwarded to the notification target as `{6, key, flags, 0}`.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        if self.rd(|s| s.drop) {
            return true;
        }
        vs::send_to_notification_target(self, msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// Left button down, when not capturing: captures the mouse, selects the line under the cursor (clamped, notifying) if it is a line and not already selected, and arms a double click when the same line was pressed within the double-click time of the last press. Restarts the timer.
    /// When capturing (a dropped box): a press outside the box ends the popup with -1. Over the scrollbar it is forwarded to the scrollbar, the result of whether the scrollbar took the capture is recorded in a flag, and the box captures again. Anywhere else ends the popup with the pressed line.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        let idx = self.get_item_index_from_cursor_position(x, y, true);
        if !vs::am_capturing(self) {
            vs::set_capture(self);
            if idx < self.get_line_count() && idx != self.get_selection() {
                self.set_selection(idx, true);
            }
            if self.rd(|s| s.last_click_index) == idx {
                let elapsed = self.double_click_timer.get_elapsed_time();
                let limit = services::wcm().map_or(0, |m| m.get_double_click_time_milliseconds());
                // `cmpl %eax, %r14d; jae`: unsigned.
                if elapsed < limit {
                    self.upd(|s| s.double_click_pending = true);
                }
            } else {
                self.upd(|s| s.last_click_index = idx);
            }
            self.double_click_timer.restart();
            return true;
        }
        if !self.is_point_in_window_window_coordinates(x, y) {
            self.end_dialog(u32::MAX);
            return true;
        }
        if let Some(w) = self.vertical_scrollbar()
            && let Some(sb) = scrollbar::as_scrollbar(&*w)
        {
            let sbw = WinScrollbarInterface::as_igzwin(sb);
            let (mut px, mut py) = (x, y);
            self.window_to_window_coordinates(Some(&w), &mut px, &mut py);
            if (px | py) >= 0 && px < sbw.get_w() && py < sbw.get_h() {
                let r = Self::forward_mouse(sbw, msg::MOUSE_DOWN_L, px, py, flags);
                {
                    let v = Self::capture_is(&w);
                    self.upd(|s| s.scrollbar_has_mouse = v);
                };
                vs::set_capture(self);
                return r;
            }
        }
        self.end_dialog(idx.cast_unsigned());
        true
    }

    /// Left button up, only while capturing. A dropped box forwards the up to the scrollbar when the recorded flag is set or the cursor is over it, first handing the scrollbar the capture when the flag is set.
    /// The flag is then set to whether the scrollbar no longer holds the capture (the opposite test of down and move), and the box captures again. Otherwise a box that is not dropped releases the capture, and a pending double click is reported and the click state reset.
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return true;
        }
        if self.rd(|s| s.drop) {
            if (self.rd(|s| s.scrollbar_has_mouse) || self.is_point_in_window_window_coordinates(x, y))
                && let Some(w) = self.vertical_scrollbar()
                && let Some(sb) = scrollbar::as_scrollbar(&*w)
            {
                let sbw = WinScrollbarInterface::as_igzwin(sb);
                let (mut px, mut py) = (x, y);
                self.window_to_window_coordinates(Some(&w), &mut px, &mut py);
                let forward = if self.rd(|s| s.scrollbar_has_mouse) {
                    Some(false)
                } else if (px | py) >= 0 && px < sbw.get_w() && py < sbw.get_h() {
                    Some(true)
                } else {
                    None
                };
                if let Some(skip_capture) = forward {
                    if !skip_capture && let Some(m) = services::wm() {
                        m.set_capture(Some(&w));
                    }
                    let r = Self::forward_mouse(sbw, msg::MOUSE_UP_L, px, py, flags);
                    {
                        let v = !Self::capture_is(&w);
                        self.upd(|s| s.scrollbar_has_mouse = v);
                    };
                    vs::set_capture(self);
                    return r;
                }
            }
        } else {
            vs::release_capture(self);
        }
        if self.rd(|s| s.double_click_pending) {
            self.emit_dblclick_msg();
            self.upd(|s| s.last_click_index = -1);
            self.upd(|s| s.double_click_pending = false);
        }
        true
    }

    /// Only for a dropped box that captures. When the recorded flag is set, or the cursor is over the scrollbar, the move is forwarded to the scrollbar (handing it the capture first when the flag is set), and the flag records whether it holds the capture.
    /// Otherwise, inside the box, the line under the cursor becomes the selection without notifying.
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        if !vs::am_capturing(self) || !self.rd(|s| s.drop) {
            return true;
        }
        if !self.rd(|s| s.scrollbar_has_mouse) && !self.is_point_in_window_window_coordinates(x, y) {
            return true;
        }
        if let Some(w) = self.vertical_scrollbar()
            && let Some(sb) = scrollbar::as_scrollbar(&*w)
        {
            let sbw = WinScrollbarInterface::as_igzwin(sb);
            let (mut px, mut py) = (x, y);
            self.window_to_window_coordinates(Some(&w), &mut px, &mut py);
            let forward = if self.rd(|s| s.scrollbar_has_mouse) {
                Some(true)
            } else if (px | py) >= 0 && px < sbw.get_w() && py < sbw.get_h() {
                Some(self.rd(|s| s.scrollbar_has_mouse))
            } else {
                None
            };
            if let Some(give_capture) = forward {
                if give_capture && let Some(m) = services::wm() {
                    m.set_capture(Some(&w));
                }
                let r = Self::forward_mouse(sbw, msg::MOUSE_MOVE, px, py, flags);
                {
                    let v = Self::capture_is(&w);
                    self.upd(|s| s.scrollbar_has_mouse = v);
                };
                vs::set_capture(self);
                return r;
            }
        }
        let g = i32::from(self.rd(|s| s.text_gutter_v));
        let idx = idiv(y.wrapping_sub(g), self.rd(|s| s.line_height)).wrapping_add(self.rd(|s| s.index_of_top_line));
        if self.rd(|s| s.selection) == idx {
            return true;
        }
        if idx >= self.get_line_count() {
            return true;
        }
        self.set_selection(idx, false);
        true
    }
}

impl Drop for WinListBox {
    /// ~WinListBox: the timer goes, `Shutdown()` through the vtable (the
    /// list box's), the list is cleared, then ~Window (the `Window` field).
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

// ---------------------------------------------------------------------------
// WinListBoxInterface
// ---------------------------------------------------------------------------

/// The list box interface (IID 1093805099), in the order of its vtable; the class-vtable slot,
/// which the combo box calls, is in parentheses.
pub trait WinListBoxInterface: WinInterface {
    /// Returns the list box as its base window interface.
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// Removes the item with the given text, working on a copy of the string.
    fn remove_string(&self, text: &str) -> bool;
    /// Removes the item at the given index.
    fn remove_string_index(&self, index: i32) -> bool;
    /// Removes all items.
    fn remove_all_strings(&self);
    /// Inserts an item with the given text, index and data.
    fn insert_string(&self, text: &str, index: i32, item_data: u32) -> bool;
    /// Changes the text of the item at the given index.
    fn modify_string(&self, text: &str, index: i32) -> bool;
    /// Resizes the window to fit the exact line heights.
    fn resize_window_for_exact_line_heights(&self) -> bool;
    /// Selects the item at the given index; the notify flag is passed on.
    fn set_selection(&self, index: i32, notify: bool) -> bool;
    /// Selects the item with the given ID; the notify flag is passed on.
    fn set_selection_by_id(&self, id: u32, notify: bool) -> bool;
    /// Returns the index of the selected item.
    fn get_selection(&self) -> i32;
    fn get_selection_id(&self) -> u32;
    fn set_should_sort(&self);
    fn get_should_sort(&self) -> bool;
    fn sort(&self);
    fn set_drop(&self, drop: bool);
    fn get_drop(&self) -> bool;
    fn get_text_area(&self, rect: &mut Rect);
    fn move_line_up(&self) -> bool;
    fn move_line_down(&self) -> bool;
    fn scroll_to_start(&self) -> bool;
    fn scroll_to_end(&self) -> bool;
    fn scroll_page_up(&self) -> bool;
    fn scroll_page_down(&self) -> bool;
    fn is_index_in_view(&self, index: i32) -> bool;
    fn put_index_in_view(&self, index: i32);
    fn scroll_to_first_letter(&self, ch: i8) -> bool;
    fn set_index_of_top_line(&self, index: i32);
    fn get_line_count(&self) -> i32;
    fn get_line_height(&self) -> i32;
    fn get_visible_lines(&self) -> i32;
    fn get_index_of_top_line(&self) -> i32;
    fn get_item_index_from_cursor_position(&self, x: i32, y: i32, clamp: bool) -> i32;
    fn enable_scroll_bar(&self, vertical: bool, horizontal: bool) -> bool;
    fn are_scroll_bars_enabled(&self) -> (bool, bool);
    fn set_line_item_background_buffer(&self, buffer: Option<Rc<dyn BufferInterface>>);
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn set_font_color(&self, index: u32, color: u32) -> bool;
    /// Returns None when
    /// unset or out of range.
    fn get_font_color(&self, index: u32) -> Option<u32>;
    fn clear_font_color(&self, index: u32) -> bool;
    fn set_highlight_color(&self, native: u32);
    /// Returns None when unset.
    fn get_highlight_color(&self) -> Option<u32>;
    fn set_highlight_draw_flag(&self, on: bool);
    fn get_highlight_draw_flag(&self) -> bool;
    fn set_highlight_fill_alpha(&self, alpha: f32);
    fn resize_box_to_fit_contents(&self) -> bool;
    fn resize_box_to_fit_contents_horizontal(&self) -> bool;
    fn get_string_from_index(&self, index: i32) -> Option<String>;
    fn get_index_from_string(&self, text: &str) -> Option<i32>;
    fn set_outline_drawing(&self, on: bool);
    fn get_outline_drawing(&self) -> bool;
    /// Sets whether the list box draws a sunken rectangle around its contents.
    fn set_draw_sunken_rect(&self, on: bool);
    /// Gets whether the list box draws a sunken rectangle around its contents.
    fn get_draw_sunken_rect(&self) -> bool;
    /// Sets the two outline colors, each given as a native color value.
    fn set_outline_colors(&self, c1: u32, c2: u32);
    /// Gets the two outline colors.
    /// Returns None while either color is unset.
    fn get_outline_colors(&self) -> Option<(u32, u32)>;
    /// Sets the two scrollbar gutter sizes.
    fn set_scrollbar_gutters(&self, g1: i8, g2: i8) -> bool;
    /// Gets the two scrollbar gutter sizes.
    fn get_scrollbar_gutters(&self) -> (i8, i8);
    /// Sets the horizontal and vertical text gutters.
    fn set_text_gutters(&self, h: i8, v: i8) -> bool;
    /// Gets the horizontal and vertical text gutters.
    fn get_text_gutters(&self) -> (i8, i8);
    /// Sets the minimum line height.
    fn set_minimum_line_height(&self, h: u8) -> bool;
    /// Sets the image and rectangle used for the vertical scrollbar.
    fn set_scroll_bar_image_vertical(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool;
    /// Sets the image and rectangle used for the horizontal scrollbar.
    fn set_scroll_bar_image_horizontal(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool;
    /// Turns use of posted messages on or off.
    fn set_use_post_msg(&self, on: bool) -> bool;
    /// Gets whether posted messages are used.
    fn get_use_post_msg(&self) -> bool;
}
framework::interface_id!(dyn WinListBoxInterface = IID_IGZWINLISTBOX);

impl WinListBoxInterface for WinListBox {
    /// Returns `self` as the window interface.
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }

    /// Copies the text and removes the first matching string.
    fn remove_string(&self, text: &str) -> bool {
        self.remove_string_rz(text)
    }

    /// Removes the item at `index`; false past the end. The top line moves up when it was below the removed item.
    /// The selection moves up when it was below, or when the last item was the selected one (both notifying). A dropped box resizes.
    /// The scrollbar is removed (top line 0) when the lines now fit, otherwise it is resized and updated.
    fn remove_string_index(&self, index: i32) -> bool {
        let n = self.get_line_count();
        if n <= index {
            return false;
        }
        self.remove_string_at_index(index);
        let top = self.rd(|s| s.index_of_top_line);
        self.set_index_of_top_line(if top > index { top - 1 } else { top });
        let sel = self.rd(|s| s.selection);
        if sel == index {
            if n - 1 == index {
                self.set_selection(index - 1, true);
            }
        } else if sel > index {
            self.set_selection(sel - 1, true);
        }
        self.resize_dropped();
        let has_bar = self.vertical_scrollbar().is_some();
        if has_bar && self.get_line_count() <= self.rd(|s| s.visible_lines) {
            self.remove_scroll_bar(true, false);
            self.set_index_of_top_line(0);
        } else {
            self.set_scroll_bar_sizes();
            self.set_scroll_bar_value();
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Clears the list: line count 0, selection -1, top line 0, recalculates all metrics, removes the scrollbars, and invalidates this window and its parents.
    fn remove_all_strings(&self) {
        self.part_mut(|s| &mut s.entries).clear();
        self.upd(|s| s.line_count = 0);
        self.upd(|s| s.selection = -1);
        self.upd(|s| s.index_of_top_line = 0);
        self.calculate_all_metrics();
        self.remove_scroll_bar(true, true);
        self.invalidate_self_and_parents();
    }

    /// Inserts `text` with `data` at `index`, clamped to 0..=count (-2 appends). The selection follows the item it was on, or becomes 0 when the list was empty and a selection was set, notifying.
    /// A dropped box resizes. A scrollbar is added when there is none and the lines do not fit; otherwise it is resized and updated.
    fn insert_string(&self, text: &str, index: i32, item_data: u32) -> bool {
        let n = self.get_line_count();
        let clamped = if n < index { n } else { index.max(0) };
        let at = if index == -2 { n } else { clamped };
        self.insert_entry_at_index(at, &ListEntry { text: text.to_string(), data: item_data });
        let sel = self.rd(|s| s.selection);
        if n == 0 {
            if sel != -1 {
                self.set_selection(0, true);
            }
        } else if at <= sel && sel != -1 {
            self.set_selection(sel + 1, true);
        }
        self.resize_dropped();
        if self.vertical_scrollbar().is_none() {
            if self.get_line_count() > self.rd(|s| s.visible_lines) {
                self.add_scroll_bar(true, false);
            } else {
                self.set_scroll_bar_sizes();
                self.set_scroll_bar_value();
            }
        } else {
            self.set_scroll_bar_sizes();
            self.set_scroll_bar_value();
        }
        self.invalidate_self_and_parents();
        true
    }

    /// False for an empty list. The index is clamped to 0..count (-2 is the last); the item's text is replaced and its data word kept. A dropped box resizes.
    fn modify_string(&self, text: &str, index: i32) -> bool {
        let n = self.get_line_count();
        if n == 0 {
            return false;
        }
        let last = n - 1;
        let clamped_index = if n <= index { last } else { index.max(0) };
        let at = if index == -2 { last } else { clamped_index };
        let Some(i) = self.get_string_address_from_index(at) else { return false };
        if let Some(e) = self.part_mut(|s| &mut s.entries).get_mut(i) {
            e.text = text.to_string();
        }
        self.resize_dropped();
        self.invalidate_self_and_parents();
        true
    }

    /// False with a zero line height. Otherwise the height becomes a whole number of lines plus the vertical text gutters, when it is not already, and the visible line count is updated.
    /// Then updates the scrollbar and invalidates this window and its parents.
    fn resize_window_for_exact_line_heights(&self) -> bool {
        let lh = self.rd(|s| s.line_height);
        if lh == 0 {
            return false;
        }
        let h = self.get_h();
        let g2 = (i32::from(self.rd(|s| s.text_gutter_v))).wrapping_mul(2);
        let n = idiv(h.wrapping_sub(g2), lh);
        let exact = lh.wrapping_mul(n).wrapping_add(g2);
        if exact != h {
            self.set_h(exact);
            self.upd(|s| s.visible_lines = n);
        }
        self.set_scroll_bar_sizes();
        self.set_scroll_bar_value();
        self.invalidate_self_and_parents();
        true
    }

    /// A selection of -1 stays -1; anything else is clamped to 0..count (an empty list gives -1). A change is stored and scrolled into view when not already visible.
    /// `notify` sends the selection notification (not for a dropped box), also when nothing changed. Invalidates this window and its parents; returns true.
    fn set_selection(&self, index: i32, notify: bool) -> bool {
        let mut i = index;
        if i != -1 && (i < 0 || self.get_line_count() <= i) {
            if i < 0 {
                i = 0;
            }
            if i >= self.get_line_count() {
                i = self.get_line_count() - 1;
            }
        }
        if i != self.rd(|s| s.selection) {
            self.upd(|s| s.selection = i);
            if i >= 0 && !self.is_index_in_view(i) {
                self.put_index_in_view(i);
            }
        }
        if notify && !self.rd(|s| s.drop) {
            self.emit_selection_changed_msg();
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Selects the first item whose data word equals `id` (false when none), then as `set_selection` without clamping.
    fn set_selection_by_id(&self, id: u32, notify: bool) -> bool {
        let pos = self.part(|s| &s.entries).iter().position(|e| e.data == id);
        let Some(pos) = pos else { return false };
        let i = pos.trunc::<i32>();
        if i != self.rd(|s| s.selection) {
            self.upd(|s| s.selection = i);
            if i >= 0 && !self.is_index_in_view(i) {
                self.put_index_in_view(i);
            }
        }
        if notify && !self.rd(|s| s.drop) {
            self.emit_selection_changed_msg();
        }
        self.invalidate_self_and_parents();
        true
    }

    fn get_selection(&self) -> i32 {
        self.rd(|s| s.selection)
    }

    /// Returns the selected item's data word; 0 without a selection, or when the selection is not below the line count (unsigned comparison).
    fn get_selection_id(&self) -> u32 {
        let s = self.rd(|s| s.selection);
        if s < 0 || (s.cast_unsigned()) >= (self.rd(|s| s.line_count).cast_unsigned()) {
            return 0;
        }
        // The original walks the nodes; past the end of a list shorter than
        // lineCount it would read the list head.
        self.part(|s| &s.entries).get(s.wrap::<usize>()).map_or(0, |e| e.data)
    }

    /// Sorts once: sets the flag and sorts now. Later insertions are not sorted.
    fn set_should_sort(&self) {
        if self.rd(|s| s.should_sort) {
            return;
        }
        self.upd(|s| s.should_sort = true);
        self.sort();
    }

    fn get_should_sort(&self) -> bool {
        self.rd(|s| s.should_sort)
    }

    /// Remembers the selected text, copies the list into a vector of line-count entries, and sorts it by text with a case-sensitive comparison using [`libcxx_sort`].
    /// Copies it back, then selects the first item with the remembered text again (notifying). If the list is shorter than the line count, default entries (empty text, data 0) are sorted with the rest and copied back only as far as the list goes.
    fn sort(&self) {
        let sel = self.rd(|s| s.selection);
        let selected = if sel >= 0 { self.get_string_from_index_rz(sel) } else { None };
        let n = self.rd(|s| s.line_count).max(0).wrap::<usize>();
        let mut v: Vec<ListEntry> = vec![ListEntry::default(); n];
        {
            let e = self.part(|s| &s.entries);
            for (slot, item) in v.iter_mut().zip(e.iter()) {
                slot.text = item.text.clone();
                slot.data = item.data;
            }
        }
        libcxx_sort(&mut v, &entry_less);
        {
            let mut e = self.part_mut(|s| &mut s.entries);
            for (item, sorted) in e.iter_mut().zip(v) {
                *item = sorted;
            }
        }
        if self.rd(|s| s.selection) != -1 {
            // The original reads an uninitialised int when the text is not
            // found; the selection is kept as it is then.
            let text = selected.unwrap_or_default();
            let i = self.get_index_from_string_rz(&text).unwrap_or(self.rd(|s| s.selection));
            self.set_selection(i, true);
        }
    }

    fn set_drop(&self, drop: bool) {
        self.upd(|s| s.drop = drop);
    }

    fn get_drop(&self) -> bool {
        self.rd(|s| s.drop)
    }

    /// Returns the text area: the window's own area at the origin, inset by the text gutters, less the scrollbar and its gutter on the right.
    fn get_text_area(&self, rect: &mut Rect) {
        let a = self.get_area();
        let w = a.right - a.left;
        let h = a.bottom - a.top;
        let gh = i32::from(self.rd(|s| s.text_gutter_h));
        let gv = i32::from(self.rd(|s| s.text_gutter_v));
        *rect = Rect::new(gh, gv, w - gh, h - gv);
        if let Some(sw) = self.vertical_scrollbar()
            && let Some(sb) = scrollbar::as_scrollbar(&*sw)
        {
            let width = WinScrollbarInterface::as_igzwin(sb).get_w();
            rect.right -= width + i32::from(self.rd(|s| s.scrollbar_gutter_1));
        }
    }

    /// False for an empty list or when already on the first line. Otherwise selects the line above without notifying.
    fn move_line_up(&self) -> bool {
        let n = self.get_line_count();
        if n == 0 || self.rd(|s| s.selection) <= 0 {
            return false;
        }
        self.set_selection(self.rd(|s| s.selection) - 1, false);
        true
    }

    /// False for an empty list or when already on the last line. Otherwise selects the line below without notifying.
    fn move_line_down(&self) -> bool {
        let n = self.get_line_count();
        if n <= 0 || self.rd(|s| s.selection) >= n - 1 {
            return false;
        }
        self.set_selection(self.rd(|s| s.selection) + 1, false);
        true
    }

    /// False for an empty list. Otherwise sets the top visible line to the first line.
    fn scroll_to_start(&self) -> bool {
        if self.get_line_count() <= 0 {
            return false;
        }
        self.set_index_of_top_line(0);
        true
    }

    /// Scrolls so the last page sits at the top: the top line becomes the item count minus the visible lines, or 0 if that is negative. Always returns true, including for an empty list.
    fn scroll_to_end(&self) -> bool {
        let n = self.get_line_count();
        if n <= 0 {
            return true;
        }
        let visible = self.rd(|s| s.visible_lines);
        self.set_index_of_top_line(if n > visible { n - visible } else { 0 });
        true
    }

    /// Scrolls up one page: the new top line is one page above the current top, clamped at 0, and that line is selected.
    fn scroll_page_up(&self) -> bool {
        if self.get_line_count() <= 0 {
            return true;
        }
        let t = (self.rd(|s| s.index_of_top_line) + 1 - self.rd(|s| s.visible_lines)).max(0);
        self.set_index_of_top_line(t);
        self.set_selection(t, false);
        true
    }

    /// Scrolls down one page unless the last page is already shown. The new top line is the current top plus a page less one, and the selection moves to one page below that new top.
    fn scroll_page_down(&self) -> bool {
        let old_top = self.rd(|s| s.index_of_top_line);
        let n = self.get_line_count();
        if n <= 0 || self.rd(|s| s.index_of_top_line) >= n - self.rd(|s| s.visible_lines) {
            return true;
        }
        let t = old_top + self.rd(|s| s.visible_lines) - 1;
        self.set_index_of_top_line(t);
        self.set_selection(t + self.rd(|s| s.visible_lines), false);
        true
    }

    /// Returns true when the index is within the visible lines, from the top line up to but not including the top line plus the visible count.
    fn is_index_in_view(&self, index: i32) -> bool {
        let top = self.rd(|s| s.index_of_top_line);
        if top > index {
            return false;
        }
        self.rd(|s| s.visible_lines) + top > index
    }

    /// Scrolls the minimum needed to show the index: an index above the view becomes the top line, and one below it becomes the bottom line. Updates the scrollbar and marks the box and its parents for repaint.
    fn put_index_in_view(&self, index: i32) {
        let top = self.rd(|s| s.index_of_top_line);
        if top > index {
            self.set_index_of_top_line(index);
        } else if self.rd(|s| s.visible_lines) + top - 1 < index {
            let v = self.rd(|s| s.visible_lines) - 1;
            self.set_index_of_top_line(index - v);
        }
        self.set_scroll_bar_value();
        self.invalidate_self_and_parents();
    }

    /// Selects the first item whose first byte equals the character, matching case-sensitively, and notifies. Returns false if no item matches.
    fn scroll_to_first_letter(&self, ch: i8) -> bool {
        let c = [ch.cast_unsigned()];
        let pos = self.part(|s| &s.entries).iter().position(|e| begins_with(e.text.as_bytes(), &c));
        match pos {
            Some(i) => {
                self.set_selection(i.trunc::<i32>(), true);
                true
            }
            None => false,
        }
    }

    /// Sets the top line, clamped so the last page is full when the lines fill the box, and never below 0. Updates the scrollbar and marks the box and its parents for repaint.
    fn set_index_of_top_line(&self, index: i32) {
        self.upd(|s| s.index_of_top_line = index);
        if self.get_line_count() > self.rd(|s| s.visible_lines) {
            let t = self.rd(|s| s.index_of_top_line);
            if t > self.get_line_count() - self.rd(|s| s.visible_lines) {
                {
                    let v = self.get_line_count() - self.rd(|s| s.visible_lines);
                    self.upd(|s| s.index_of_top_line = v);
                };
            }
        }
        if self.rd(|s| s.index_of_top_line) < 0 {
            self.upd(|s| s.index_of_top_line = 0);
        }
        self.set_scroll_bar_value();
        self.invalidate_self_and_parents();
    }

    fn get_line_count(&self) -> i32 {
        self.rd(|s| s.line_count)
    }

    fn get_line_height(&self) -> i32 {
        self.rd(|s| s.line_height)
    }

    fn get_visible_lines(&self) -> i32 {
        self.rd(|s| s.visible_lines)
    }

    fn get_index_of_top_line(&self) -> i32 {
        self.rd(|s| s.index_of_top_line)
    }

    /// Returns the item index under a vertical cursor position, or -1 for an empty list.
    /// When `clamp` is set, positions above the box count as the first pixel row and positions below it count as the last pixel row.
    /// The index is the top line plus the offset below the text gutter divided by the line height. Positions past the last item return the last item when clamping, otherwise -1.
    fn get_item_index_from_cursor_position(&self, _x: i32, y: i32, clamp: bool) -> i32 {
        let n = self.get_line_count();
        if n == 0 {
            return -1;
        }
        let fallback_y = if clamp { 0 } else { y };
        let mut row_y = if y >= 0 { y } else { fallback_y };
        if row_y >= self.get_h() && clamp {
            row_y = self.get_h() - 1;
        }
        let idx = self.rd(|s| s.index_of_top_line)
            + idiv(row_y - i32::from(self.rd(|s| s.text_gutter_v)), self.rd(|s| s.line_height));
        if idx < n {
            return idx;
        }
        if clamp { n - 1 } else { -1 }
    }

    /// Stores the vertical and horizontal scrollbar flags only.
    fn enable_scroll_bar(&self, vertical: bool, horizontal: bool) -> bool {
        self.upd(|s| s.vertical_scrollbar_enabled = vertical);
        self.upd(|s| s.horizontal_scrollbar_enabled = horizontal);
        true
    }

    fn are_scroll_bars_enabled(&self) -> (bool, bool) {
        (self.rd(|s| s.vertical_scrollbar_enabled), self.rd(|s| s.horizontal_scrollbar_enabled))
    }

    /// Keeps a reference to the line item background buffer. No metrics are recalculated and nothing is repainted.
    fn set_line_item_background_buffer(&self, buffer: Option<Rc<dyn BufferInterface>>) {
        let old = std::mem::replace(&mut *self.line_item_background.borrow_mut(), buffer);
        drop(old);
    }

    /// Keeps a reference to the new font, then recalculates all metrics.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        self.calculate_all_metrics();
    }

    /// Returns false for an index above 2. Stores the colour as given, and repaints only when the colour is unchanged; the comparison is inverted, so a real change is not repainted.
    fn set_font_color(&self, index: u32, color: u32) -> bool {
        if index > 2 {
            return false;
        }
        let changed = self.upd(|s| std::mem::replace(&mut s.font_colors[index as usize], color)) != color;
        if !changed {
            self.invalidate_self_and_parents();
        }
        true
    }

    fn get_font_color(&self, index: u32) -> Option<u32> {
        if index > 2 {
            return None;
        }
        let c = self.rd(|s| s.font_colors[index as usize]);
        if c == COLOR_UNSET { None } else { Some(c) }
    }

    /// Clears the colour at the index by setting it to the sentinel `0xDEADBEEF` through `set_font_color`.
    fn clear_font_color(&self, index: u32) -> bool {
        self.set_font_color(index, COLOR_UNSET)
    }

    /// Stores the highlight colour converted to packed RGB and marks the box for repaint.
    fn set_highlight_color(&self, native: u32) {
        let c = self.convert_native_to_packed_rgb(native);
        self.upd(|s| s.highlight_color = c);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored highlight colour converted back to native format.
    fn get_highlight_color(&self) -> Option<u32> {
        let c = self.rd(|s| s.highlight_color);
        if c == COLOR_UNSET {
            return None;
        }
        Some(self.convert_packed_rgb_to_native(c))
    }

    fn set_highlight_draw_flag(&self, on: bool) {
        self.upd(|s| s.highlight_draw_flag = on);
    }

    fn get_highlight_draw_flag(&self) -> bool {
        self.rd(|s| s.highlight_draw_flag)
    }

    /// Clamps the alpha to the range 0 to 1 (NaN stays NaN) and marks the box for repaint.
    /// The highlight is only filled when the alpha is exactly 1.0.
    fn set_highlight_fill_alpha(&self, alpha: f32) {
        let v = if 1.0 < alpha { 1.0 } else { alpha };
        let v = if 0.0 > v { 0.0 } else { v };
        self.upd(|s| s.highlight_fill_alpha = v);
        self.invalidate_self_and_parents();
    }

    /// Only applies to a dropped-down box, and sets the resize flag.
    /// Does nothing for an empty list or one with fewer lines than are visible.
    /// If every line's height, plus the vertical gutters, fits above the parent's bottom edge with 2 pixels to spare, the box is sized to that with top line 0 and no scrollbar.
    /// Otherwise the box takes the remaining room, gets a scrollbar, and its height is a whole number of lines.
    fn resize_box_to_fit_contents(&self) -> bool {
        if !self.rd(|s| s.drop) {
            return false;
        }
        let n = self.get_line_count();
        self.upd(|s| s.resize_to_contents = true);
        if n <= 0 || n < self.rd(|s| s.visible_lines) {
            return false;
        }
        let g2 = (i32::from(self.rd(|s| s.text_gutter_v))).wrapping_mul(2);
        let h = self.rd(|s| s.line_height).wrapping_mul(n).wrapping_add(g2);
        let max_h = match self.get_parent_win() {
            None => i32::MAX,
            Some(p) => p.get_h(),
        };
        let avail = max_h.wrapping_sub(self.get_t()).wrapping_sub(2);
        let w = self.get_w();
        if h > avail {
            self.set_size(w, avail);
            {
                let v = idiv(avail.wrapping_sub(g2), self.rd(|s| s.line_height));
                self.upd(|s| s.visible_lines = v);
            };
            self.add_scroll_bar(true, false);
            self.resize_window_for_exact_line_heights();
        } else {
            self.set_size(w, h);
            self.upd(|s| s.visible_lines = n);
            self.set_index_of_top_line(0);
            self.remove_scroll_bar(true, false);
        }
        self.set_scroll_bar_sizes();
        self.set_scroll_bar_value();
        self.invalidate_self_and_parents();
        true
    }

    /// Only applies to a dropped-down box, and sets the resize flag.
    /// The width becomes the widest visible string width among the items (at least 1), plus both horizontal gutters.
    /// If no font is set, the system font is set first. If that also fails, nothing is measured.
    fn resize_box_to_fit_contents_horizontal(&self) -> bool {
        if !self.rd(|s| s.drop) {
            return false;
        }
        self.upd(|s| s.resize_to_contents_horizontal = true);
        let mut w: u32 = 1;
        if !self.part(|s| &s.entries).is_empty() {
            if self.font.borrow().is_none() {
                let f = services::wcm().and_then(|m| m.system_font(SYS_FONT_DEFAULT));
                self.set_font(f);
            }
            let font = self.font.borrow().clone();
            if let Some(font) = font {
                let texts: Vec<String> = self.part(|s| &s.entries).iter().map(|e| e.text.clone()).collect();
                for t in texts {
                    let mut out = t.len().trunc::<u32>();
                    let v = font.get_string_visible_width(t.as_bytes(), &mut out).cast_unsigned();
                    if w < v {
                        w = v;
                    }
                }
            }
        }
        let g = i32::from(self.rd(|s| s.text_gutter_h));
        self.set_w((w.cast_signed()).wrapping_add(g.wrapping_mul(2)));
        true
    }

    /// Returns a copy of the item text at the index.
    fn get_string_from_index(&self, index: i32) -> Option<String> {
        self.get_string_from_index_rz(index)
    }

    /// Returns the index of the first item equal to the text (same length and bytes), or None.
    fn get_index_from_string(&self, text: &str) -> Option<i32> {
        let t = text.as_bytes();
        // IsEqual(&item, true): same length, then strncmp over that length.
        let strncmp_eq = |a: &[u8], b: &[u8]| {
            for (x, y) in a.iter().zip(b) {
                if x != y {
                    return false;
                }
                if *x == 0 {
                    return true;
                }
            }
            true
        };
        self.part(|s| &s.entries)
            .iter()
            .position(|e| e.text.len() == t.len() && strncmp_eq(t, e.text.as_bytes()))
            .map(framework::cast::IntCast::trunc::<i32>)
    }

    /// Turns the plain outline on and the sunken rect off, then marks the box for repaint.
    fn set_outline_drawing(&self, on: bool) {
        self.upd(|s| s.outline_drawing = on);
        self.upd(|s| s.draw_sunken_rect = false);
        self.invalidate_self_and_parents();
    }

    fn get_outline_drawing(&self) -> bool {
        self.rd(|s| s.outline_drawing)
    }

    /// Turns the sunken rect on and the plain outline off, then marks the box for repaint.
    fn set_draw_sunken_rect(&self, on: bool) {
        self.upd(|s| s.draw_sunken_rect = on);
        self.upd(|s| s.outline_drawing = false);
        self.invalidate_self_and_parents();
    }

    fn get_draw_sunken_rect(&self) -> bool {
        self.rd(|s| s.draw_sunken_rect)
    }

    /// Stores both outline colours converted to packed RGB, then marks the box for repaint.
    fn set_outline_colors(&self, c1: u32, c2: u32) {
        let a = self.convert_native_to_packed_rgb(c1);
        self.upd(|s| s.outline_color_1 = a);
        let b = self.convert_native_to_packed_rgb(c2);
        self.upd(|s| s.outline_color_2 = b);
        self.invalidate_self_and_parents();
    }

    fn get_outline_colors(&self) -> Option<(u32, u32)> {
        let (a, b) = (self.rd(|s| s.outline_color_1), self.rd(|s| s.outline_color_2));
        if a == COLOR_UNSET || b == COLOR_UNSET {
            return None;
        }
        Some((self.convert_packed_rgb_to_native(a), self.convert_packed_rgb_to_native(b)))
    }

    /// Stores the scrollbar gutters, recalculates metrics, and marks the box for repaint.
    fn set_scrollbar_gutters(&self, g1: i8, g2: i8) -> bool {
        self.upd(|s| s.scrollbar_gutter_1 = g1);
        self.upd(|s| s.scrollbar_gutter_2 = g2);
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
        true
    }

    fn get_scrollbar_gutters(&self) -> (i8, i8) {
        (self.rd(|s| s.scrollbar_gutter_1), self.rd(|s| s.scrollbar_gutter_2))
    }

    /// Stores the text gutters, recalculates metrics, and marks the box for repaint.
    fn set_text_gutters(&self, h: i8, v: i8) -> bool {
        self.upd(|s| s.text_gutter_h = h);
        self.upd(|s| s.text_gutter_v = v);
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
        true
    }

    fn get_text_gutters(&self) -> (i8, i8) {
        (self.rd(|s| s.text_gutter_h), self.rd(|s| s.text_gutter_v))
    }

    /// Stores the minimum line height, recalculates metrics, and marks the box for repaint.
    fn set_minimum_line_height(&self, h: u8) -> bool {
        {
            let v = i32::from(h);
            self.upd(|s| s.minimum_line_height = v);
        };
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
        true
    }

    /// Stores the vertical scrollbar image and rect.
    /// If a scrollbar already exists, it is set up with the rect when the rect is non-empty, otherwise with the image's full area, along with the image.
    /// Always returns true.
    fn set_scroll_bar_image_vertical(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        let old = std::mem::replace(&mut *self.scrollbar_image_vertical.borrow_mut(), image);
        drop(old);
        {
            let v = *rect;
            self.upd(|s| s.scrollbar_image_vertical_rect = v);
        };
        let Some(w) = self.vertical_scrollbar() else { return true };
        let Some(sb) = scrollbar::as_scrollbar(&*w) else { return true };
        let img = self.scrollbar_image_vertical.borrow().clone();
        let Some(img) = img else { return true };
        let r = self.rd(|s| s.scrollbar_image_vertical_rect);
        let rect = if r.right > r.left && r.bottom > r.top { r } else { img.get_buffer_area() };
        WinScrollbarInterface::image_setup(sb, &rect, Some(img), 0);
        true
    }

    /// Does nothing: the horizontal scrollbar image is not kept, and the call returns false.
    fn set_scroll_bar_image_horizontal(&self, _image: Option<Rc<dyn BufferInterface>>, _rect: &Rect) -> bool {
        false
    }

    fn set_use_post_msg(&self, on: bool) -> bool {
        self.upd(|s| s.use_post_msg = on);
        true
    }

    fn get_use_post_msg(&self) -> bool {
        self.rd(|s| s.use_post_msg)
    }
}

/// The concrete [`WinListBox`] behind a window, when the window is one.
pub fn as_list_box(w: &dyn WinInterface) -> Option<&WinListBox> {
    crate::win_class_as!(w, ListBox)
}

/// Creates a new list box and returns it as a window object.
// The class-factory table takes `fn() -> Option<WinObject>`; this factory cannot fail.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinListBox::new(false)))
}

/// AddCls(1432, `CreateWinListBox`) and the script interpreter.
pub fn register() {
    com::add_cls(CLSID_GZWIN_LIST_BOX, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    script_props::register_interpreter(IID_IGZWINLISTBOX, interpret_properties);
}

/// Script property IDs `InterpretPropertiesWinListBox` reads.
pub mod props {
    /// 1282 (string, repeatable, post pass): InsertString(text, -2, 0).
    pub const ITEM: u32 = 1282;
    /// 1283 (uint32 1, post pass): `SetShouldSort`, Sort.
    pub const SORT: u32 = 1283;
    /// 1281 (uint32, post pass): SetSelection(value, true).
    pub const SELECTION: u32 = 1281;
    /// 1285 (uint32, post pass): `PutIndexInView`.
    pub const PUT_INDEX_IN_VIEW: u32 = 1285;
    /// 1286 (uint32, post pass): `SetIndexOfTopLine`.
    pub const TOP_LINE: u32 = 1286;
    /// 772 (any value, post pass): auto size, recorded in [`PARAM_AUTO_SIZE`].
    pub const AUTO_SIZE: u32 = 772;
    /// 1026 (uint32): vertical scrollbar enabled when absent or 1.
    pub const VERTICAL_SCROLLBAR: u32 = 1026;
    /// 1025 (uint32): horizontal scrollbar enabled when 1.
    pub const HORIZONTAL_SCROLLBAR: u32 = 1025;
    /// 61440: font, a system font ID (uint32) or a name (string, only
    /// recorded with `SetWinFont`).
    pub const FONT: u32 = 61440;
    /// 61455 / 61456 / 61457 (colour "(r,g,b)"): `SetFontColor` 0 / 1 / 2.
    pub const COLOR_NORMAL: u32 = 61455;
    pub const COLOR_DISABLED: u32 = 61456;
    pub const COLOR_HIGHLIGHT: u32 = 61457;
    /// 1032 (colour): `SetHighlightColor`.
    pub const HIGHLIGHT_COLOR: u32 = 1032;
    /// 61465 (uint32): SetOutlineDrawing(value == 1).
    pub const OUTLINE: u32 = 61465;
    /// 1035 (string "(r,g,b)(r,g,b)"): `SetOutlineColors`.
    pub const OUTLINE_COLORS: u32 = 1035;
    /// 61451 (uint32): SetDrawSunkenRect(value == 1).
    pub const SUNKEN: u32 = 61451;
    /// 1280 (coords): `SetScrollbarGutters` (low bytes).
    pub const SCROLLBAR_GUTTERS: u32 = 1280;
    /// 61444 (coords): `SetTextGutters` (low bytes).
    pub const TEXT_GUTTERS: u32 = 61444;
    /// 1284 (uint32): SetDrop(value == 1).
    pub const DROP: u32 = 1284;
    /// SetParam(-623931492 (0xDACF8F9C), VariantValue(bool)): whether 772 was given.
    pub const PARAM_AUTO_SIZE: u32 = 3_671_035_804; // -623931492 as a signed value
}

/// Converts an RGB value to a native color through the graphic system's
/// `convert_rgb_value_to_native`. Unlike the original game, which dereferences a null
/// graphic system, this returns 0 when no graphic system is available.
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Applies a list box's script properties. The post pass (`pre` false) adds the items, sorts, selects, scrolls, and records the auto-size flag, running the three resizes when it is set.
/// The pre pass sets the scrollbar flags, font, colours, outline, gutters, and drop flag.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(lb) = as_list_box(&**win) else { return };
    let lb: &dyn WinListBoxInterface = lb;
    if !pre {
        for (id, v) in params {
            if *id == props::ITEM {
                // GetType() == 32782 (0x800E, a string): GetValString.
                if let Some(VariantValue::String(s)) = v {
                    lb.insert_string(s, -2, 0);
                }
            }
        }
        if script_props::get_property_u32(params, props::SORT) == Some(1) {
            lb.set_should_sort();
            lb.sort();
        }
        if let Some(v) = script_props::get_property_u32(params, props::SELECTION) {
            lb.set_selection(v.cast_signed(), true);
        }
        if let Some(v) = script_props::get_property_u32(params, props::PUT_INDEX_IN_VIEW) {
            lb.put_index_in_view(v.cast_signed());
        }
        if let Some(v) = script_props::get_property_u32(params, props::TOP_LINE) {
            lb.set_index_of_top_line(v.cast_signed());
        }
        if params.iter().any(|(id, _)| *id == props::AUTO_SIZE) {
            win.set_param(props::PARAM_AUTO_SIZE, Some(crate::rz::variant(VariantValue::Bool(true))));
            lb.resize_window_for_exact_line_heights();
            lb.resize_box_to_fit_contents();
            lb.resize_box_to_fit_contents_horizontal();
            return;
        }
        win.set_param(props::PARAM_AUTO_SIZE, Some(crate::rz::variant(VariantValue::Bool(false))));
        return;
    }
    // The second lookup only overwrites the value when 1025 is present.
    let v_found = script_props::get_property_u32(params, props::VERTICAL_SCROLLBAR);
    let h_found = script_props::get_property_u32(params, props::HORIZONTAL_SCROLLBAR);
    let vertical = v_found.is_none() || v_found == Some(1);
    let horizontal = h_found == Some(1);
    lb.enable_scroll_bar(vertical, horizontal);
    match script_props::get_property_u32(params, props::FONT) {
        Some(id) => {
            let font = services::wcm().and_then(|m| m.system_font(id.cast_signed()));
            lb.set_font(font);
            script_props::set_gzwin_font_id(win, id, 0);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, props::FONT) {
                script_props::set_gzwin_font_name(win, name, 0);
            }
        }
    }
    for (prop, idx) in [(props::COLOR_NORMAL, 0), (props::COLOR_DISABLED, 1), (props::COLOR_HIGHLIGHT, 2)] {
        if let Some((r, g, b)) = script_props::get_property_color(params, prop) {
            lb.set_font_color(idx, gs_native(r, g, b));
        }
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, props::HIGHLIGHT_COLOR) {
        lb.set_highlight_color(gs_native(r, g, b));
    }
    if let Some(v) = script_props::get_property_u32(params, props::OUTLINE) {
        lb.set_outline_drawing(v == 1);
    }
    if let Some(s) = script_props::get_property_string(params, props::OUTLINE_COLORS) {
        let v = scan_format_ints(s, "(%d,%d,%d)(%d,%d,%d)");
        if v.len() == 6 {
            let c1 = gs_native(v[0].trunc::<u8>(), v[1].trunc::<u8>(), v[2].trunc::<u8>());
            let c2 = gs_native(v[3].trunc::<u8>(), v[4].trunc::<u8>(), v[5].trunc::<u8>());
            lb.set_outline_colors(c1, c2);
        }
    }
    if let Some(v) = script_props::get_property_u32(params, props::SUNKEN) {
        lb.set_draw_sunken_rect(v == 1);
    }
    if let Some((a, b)) = script_props::get_property_coords(params, props::SCROLLBAR_GUTTERS) {
        lb.set_scrollbar_gutters(a.trunc::<i8>(), b.trunc::<i8>());
    }
    if let Some((a, b)) = script_props::get_property_coords(params, props::TEXT_GUTTERS) {
        lb.set_text_gutters(a.trunc::<i8>(), b.trunc::<i8>());
    }
    if let Some(v) = script_props::get_property_u32(params, props::DROP) {
        lb.set_drop(v == 1);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinListBoxState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let lb = WinListBox::construct(false);
        assert_eq!(lb.rd(|s| s.selection), -1);
        assert_eq!(lb.rd(|s| s.line_count), 0);
        assert_eq!(lb.rd(|s| s.font_colors), [COLOR_UNSET; 3]);
        assert!(lb.part(|s| &s.entries).is_empty());
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let lb = WinListBox::construct(false);
        lb.upd(|s| s.selection = 4);
        lb.upd(|s| s.font_colors[2] = 7);
        let sel = lb.rd(|s| s.selection);
        lb.part_mut(|s| &mut s.entries).push(ListEntry { text: "a".into(), data: sel.cast_unsigned() });
        assert_eq!(lb.part(|s| &s.entries).len(), 1);
        assert_eq!(lb.part(|s| &s.entries)[0].data, 4);
        assert_eq!(lb.rd(|s| s.font_colors[2]), 7);
        let _shared = (lb.part(|s| &s.entries), lb.part(|s| &s.entries));
    }
}
