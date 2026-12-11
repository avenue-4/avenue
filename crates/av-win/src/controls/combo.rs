//! A drop-down combo box. The field is a single-line text edit child, created by `create_text_edit`. The button is drawn by the combo at the right of the field: a quarter of the down-arrow image, or a raised rect in the down colour when there is no image.
//! The list is a drop-mode [`ListBox`] that is filled with the combo's strings and run modally. Its result becomes the selection.
//! The list opens on a left button down on the combo, on Alt+Down, or, on a combo that is not editable, on a button down on the field. The text edit reports that press to the combo; a line-input child reports it as a mouse-down instead.
//! Up and Down move the selection and notify. Other keys are forwarded to the notification target as key-down or key-up messages.
//! Sends a changed notification (type 3, carrying the combo's ID) to the notification target when `set_selection` is asked to notify, which covers the keys, the drop-down and the script property. It is also sent when the text edit reports Return with notify-on-return.
//! The arrow image holds four frames side by side. The source x selects the frame drawn: 0 disabled, 1 enabled, 2 dropped.
//! `insert_string` does not move the selection. `remove_string` does not touch it either, so it can point past the end.
//! The highlight colour is passed to the list box even when unset (`COLOR_UNSET`). `get_font_color` with an index above 2 reads the slots after the three colours.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use super::list_box::{WinListBox, WinListBoxInterface};
use super::text_edit::{self, WinTextEditInterface};
use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::draw_support;
use crate::flags::{ENABLED, PRIVATE_BUFFER};
use crate::ids;
use crate::message::{Message, key_flags, msg, vk};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

/// Class 1435 is registered so that creating it builds a combo in editable mode.
pub const CLSID_GZWIN_COMBO: u32 = ids::CLSID_GZWIN_COMBO;
/// `query_interface` answers the combo interface for one specific IID. Everything else is handled by the base window.
pub const IID_IGZWINCOMBO: u32 = ids::IID_IGZWINCOMBO;

/// `send_combo_changed_msg`: sends the message `NOTIFY_COMBO_CHANGED` (0xE8711255) with the combo's
/// ID, message type 3 and a 0 argument.
pub const NOTIFY_COMBO_CHANGED: u32 = 0xE871_1255;
/// `get_text_edit` / `create_text_edit`: the field's ID (`$0x53430d98`).
pub const TEXT_EDIT_ID: u32 = 0x5343_0D98;
/// `do_drop_down`: the list box's ID (`$0x53430d99`).
pub const LIST_BOX_ID: u32 = 0x5343_0D99;
/// `create_text_edit`: GetClassObject(0x231A1C58, 0x231A1C57), else
/// `new WinTextEdit(0x11FF)`.
pub const TEXT_EDIT_STYLE: u32 = 0x11FF;
/// Sentinel meaning a colour has not been set.
pub const COLOR_UNSET: u32 = 0xDEAD_BEEF;

/// ctor: `SetFillColor(WCM()->DefaultColor(0xA8963FB2))`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const COLOR_FILL: i32 = 0xA896_3FB2u32 as i32;
/// Init: `SetComboDownArrow(WCM()->SystemBMP(0x68963ED8), 0)` when unset.
pub const SYS_BMP_DOWN_ARROW: i32 = 0x6896_3ED8;
/// Init: `SetComboDownColor(WCM()->DefaultColor(0x28963F93))` when unset.
pub const COLOR_DOWN: i32 = 0x2896_3F93;
/// Init: `SetFont(WCM()->SystemFont(0x68963C4C))` when unset.
pub const SYS_FONT_DEFAULT: i32 = 0x6896_3C4C;
/// Init: `SetFontColor(1, DefaultColor(0x08963FB9))` when unset.
pub const COLOR_FONT_DISABLED: i32 = 0x0896_3FB9;
/// Init: `SetFontColor(2, DefaultColor(0x28963FBC))` when unset.
pub const COLOR_FONT_HIGHLIGHT: i32 = 0x2896_3FBC;
/// Init: `SetHighlightColor(DefaultColor(0x88963FB4))` when unset.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const COLOR_HIGHLIGHT: i32 = 0x8896_3FB4u32 as i32;
/// `create_text_edit`: `SetOutlineUse(1, WCM()->DefaultColor(0xA8963FAD))`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const COLOR_TEXT_EDIT_OUTLINE: i32 = 0xA896_3FADu32 as i32;

/// Constructor sets `button_w` to 16 and `button_h` to 8: a 16 x 8 button.
pub const DEFAULT_BUTTON_WIDTH: i32 = 16;
pub const DEFAULT_BUTTON_HEIGHT: i32 = 8;
/// Constructor: `btn_gutter` is 1, and the text gutters are 3 (x) and 0 (y).
pub const DEFAULT_BTN_GUTTER: i8 = 1;
pub const DEFAULT_TEXT_GUTTER_X: i8 = 3;
pub const DEFAULT_TEXT_GUTTER_Y: i8 = 0;
/// `do_drop_down`: the widest string plus 8 (`addl $0x8, %r13d`).
pub const DROP_WIDTH_PADDING: i32 = 8;
/// `do_drop_down`: the main window's width less 16, or 1024 without one.
pub const DROP_WIDTH_MAIN_MARGIN: i32 = 16;
pub const DROP_WIDTH_NO_MAIN: i32 = 1024;
/// `GetMinMaxInfo`: the maximum size (`movabsq $0x7fffffff7fffffff`).
pub const MAX_SIZE: i32 = 0x7FFF_FFFF;

/// The combo flag word (`flags`).
pub mod flag {
    /// `do_drop_down`: the list is as wide as the widest string plus 8 (at
    /// least the combo, at most the main window less 16); `SetFlags` marks
    /// the cached width dirty when this bit changes.
    pub const FIT_LIST_WIDTH: u32 = 0x1;
}

/// Font colour slots: the three colours stored with the combo.
pub mod font_color {
    pub const NORMAL: u32 = 0;
    pub const DISABLED: u32 = 1;
    pub const HIGHLIGHT: u32 = 2;
}

/// The WinCombo data (offsets in the comments).
pub struct WinCombo {
    pub win: Window,
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<ComboState>,
    /// The font, held as a counted reference.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The down-arrow image, held as a counted reference.
    arrow: RefCell<Option<Rc<dyn BufferInterface>>>,
}

/// Plain-data state of [`WinCombo`]: every scalar and the string list in one `Send + Sync` value.
struct ComboState {
    /// The combo flags (0 in the constructor).
    flags: u32,
    /// The combo's items.
    strings: Vec<String>,
    /// The index of the selected string, -1 in the constructor.
    selection: i32,
    /// Whether the list is down (0 in the constructor).
    dropped: bool,
    /// The string counter, kept up to date when strings are inserted or removed.
    count: i32,
    /// Font colours, indexed by colour index (each starts unset).
    font_colors: [u32; 3],
    /// The highlight colour (unset in the constructor).
    highlight_color: u32,
    /// The highlight fill alpha (1.0 in the constructor).
    highlight_fill_alpha: f32,
    /// The drop-down outline colour (0 in the constructor).
    drop_down_outline_color: u32,
    /// Whether the combo is editable, set from the constructor argument and by later changes.
    editable: bool,
    /// The image's top-left corner: the rectangle given when the down arrow is set, else 0, 0.
    arrow_src_left: i32,
    arrow_src_top: i32,
    /// The button width: a quarter of the image.
    button_w: i32,
    /// The button height.
    button_h: i32,
    /// The button's position in the combo, set by layout.
    button_x: i32,
    button_y: i32,
    /// The source x of the frame that is drawn.
    arrow_frame_x: i32,
    /// The button colour used when there is no image.
    down_color: u32,
    /// The button gutter.
    btn_gutter: i8,
    /// The text gutters.
    text_gutter_x: i8,
    text_gutter_y: i8,
    /// Whether the cached widest string is stale.
    width_dirty: bool,
    /// The cached widest string.
    max_string_width: i32,
}

impl ComboState {
    fn new(editable: bool) -> Self {
        Self {
            flags: 0,
            strings: Vec::new(),
            selection: -1,
            dropped: false,
            count: 0,
            font_colors: [COLOR_UNSET; 3],
            highlight_color: COLOR_UNSET,
            highlight_fill_alpha: 1.0,
            drop_down_outline_color: 0,
            editable,
            arrow_src_left: 0,
            arrow_src_top: 0,
            button_w: DEFAULT_BUTTON_WIDTH,
            button_h: DEFAULT_BUTTON_HEIGHT,
            button_x: 0,
            button_y: 0,
            arrow_frame_x: 0,
            down_color: COLOR_UNSET,
            btn_gutter: DEFAULT_BTN_GUTTER,
            text_gutter_x: DEFAULT_TEXT_GUTTER_X,
            text_gutter_y: DEFAULT_TEXT_GUTTER_Y,
            width_dirty: false,
            max_string_width: 0,
        }
    }
}

impl WinCombo {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&ComboState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut ComboState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut ComboState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }

    /// Builds the combo with the given editable flag and gives it the default fill colour.
    /// The fill colour is set directly here, since the text field does not exist yet to forward it to.
    pub fn construct(editable: bool) -> WinCombo {
        let c = WinCombo {
            win: Window::new(),
            st: RefCell::new(ComboState::new(editable)),
            font: RefCell::new(None),
            arrow: RefCell::new(None),
        };
        // WCM() is dereferenced without a check in the original.
        if let Some(wcm) = services::wcm() {
            c.set_fill_color_native(wcm.default_color(COLOR_FILL));
        }
        c
    }

    /// `new WinCombo(editable)`.
    pub fn new(editable: bool) -> Rc<WinCombo> {
        win::finish_new(Self::construct(editable))
    }

    /// The strings, in order.
    pub fn strings(&self) -> Vec<String> {
        self.rd(|s| s.strings.clone())
    }
    /// The string counter, kept up to date by insertions and removals.
    pub fn string_count(&self) -> i32 {
        self.rd(|s| s.count)
    }
    /// True while the list is down.
    pub fn is_dropped(&self) -> bool {
        self.rd(|s| s.dropped)
    }
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    /// The font colours as stored.
    pub fn font_colors_raw(&self) -> [u32; 3] {
        self.rd(|s| s.font_colors)
    }
    /// The highlight colour as stored (0xDEADBEEF while unset).
    pub fn highlight_color_raw(&self) -> u32 {
        self.rd(|s| s.highlight_color)
    }
    /// The image's top-left, the button width (a quarter of the image) and height.
    pub fn button_metrics(&self) -> (i32, i32, i32, i32) {
        (self.rd(|s| s.arrow_src_left), self.rd(|s| s.arrow_src_top), self.rd(|s| s.button_w), self.rd(|s| s.button_h))
    }
    /// Where layout put the button.
    pub fn button_position(&self) -> (i32, i32) {
        (self.rd(|s| s.button_x), self.rd(|s| s.button_y))
    }
    /// The source x of the arrow frame that is drawn when painting.
    pub fn arrow_frame_x(&self) -> i32 {
        self.rd(|s| s.arrow_frame_x)
    }
    /// The widest-string cache used by `do_drop_down`.
    pub fn width_cache(&self) -> (bool, i32) {
        (self.rd(|s| s.width_dirty), self.rd(|s| s.max_string_width))
    }

    /// The colour slot `idx`, read without a bound check as `GetFontColor` reads it, so 3..5 read
    /// the next fields: `highlight_color`, the bits of `highlight_fill_alpha`, and
    /// `drop_down_outline_color`. Further indices read the fields the original reads (padding, then
    /// pointers); they read as 0 here.
    fn color_slot(&self, idx: u32) -> u32 {
        match idx {
            0..=2 => self.rd(|s| s.font_colors[idx as usize]),
            3 => self.rd(|s| s.highlight_color),
            4 => self.rd(|s| s.highlight_fill_alpha).to_bits(),
            5 => self.rd(|s| s.drop_down_outline_color),
            _ => 0,
        }
    }

    /// The field as its WinTextEditInterface interface (`get_text_edit`'s result).
    fn with_text_edit<R>(&self, f: impl FnOnce(&dyn WinTextEditInterface) -> R) -> Option<R> {
        let w = self.get_text_edit_child()?;
        let te = text_edit::query_text_edit(&*w)?;
        Some(f(&*te))
    }

    // -----------------------------------------------------------------
    // The virtuals of the main vtable the interface does not have
    // -----------------------------------------------------------------

    /// `get_text_edit()`: looks up the child with ID `TEXT_EDIT_ID` and the interface
    /// `text_edit::IID_IGZWINTEXTEDIT`. The reference that the lookup adds is released, so the
    /// caller holds a plain pointer.
    pub fn get_text_edit_child(&self) -> Option<WinRef> {
        self.get_child_as(TEXT_EDIT_ID, text_edit::IID_IGZWINTEXTEDIT)
    }

    /// `create_text_edit()`: returns true when the field exists. Otherwise it gets the class object
    /// for the text edit, or else creates a new text edit (type 0x11FF). It sets the ID to
    /// `TEXT_EDIT_ID`, moves it to 0, 0, and gives it this combo's fill colour. Its edit flags are
    /// `SINGLE_LINE`, EDITABLE and `NOTIFY_ON_RETURN`, and it takes this combo's `font` and the
    /// text gutters. It turns on the outline with the default colour 0xA8963FAD, and adds itself as
    /// a child. Then it sets itself editable from `editable`. Returns the result of adding the
    /// child.
    pub fn create_text_edit(&self) -> bool {
        if self.get_text_edit_child().is_some() {
            return true;
        }
        let wcm = services::wcm();
        let w: WinRef = match com::get_class_object(text_edit::CLSID_GZWIN_TEXT_EDIT, text_edit::IID_IGZWINTEXTEDIT) {
            Some(WinObject::Win(w)) => w,
            _ => text_edit::new_text_edit(TEXT_EDIT_STYLE),
        };
        let Some(te) = text_edit::query_text_edit(&*w) else { return false };
        let tw = te.as_igz_win();
        tw.set_id(TEXT_EDIT_ID);
        tw.win_move_to(0, 0);
        tw.set_fill_color_native(self.get_fill_color_native());
        te.set_edit_flag(text_edit::flag::SINGLE_LINE);
        te.set_edit_flag(text_edit::flag::EDITABLE);
        te.set_edit_flag(text_edit::flag::NOTIFY_ON_RETURN);
        te.set_font(self.font.borrow().clone());
        te.set_text_gutter_x(i32::from(self.rd(|s| s.text_gutter_x)).cast_unsigned());
        te.set_text_gutter_y(i32::from(self.rd(|s| s.text_gutter_y)).cast_unsigned());
        // The window manager is optional here. Without one, the outline colour falls back to 0.
        let outline = wcm.map_or(0, |m| m.default_color(COLOR_TEXT_EDIT_OUTLINE));
        te.set_outline_use(true, outline);
        let r = self.child_add(&w);
        WinComboInterface::set_editable(self, self.rd(|s| s.editable));
        r
    }

    /// `get_string_address_from_index(index)`: the position of string `index`, None when `index` is
    /// not below the counter (or the counter is not positive).
    pub fn get_string_address_from_index(&self, index: i32) -> Option<usize> {
        let count = self.rd(|s| s.count);
        if count <= index || count <= 0 {
            return None;
        }
        (0..count).find(|&i| i == index).map(framework::cast::IntCast::wrap::<usize>)
    }

    /// layout(int w, int h): without an image the button is as high
    /// as the combo; it sits at the right (x = w - button width), centred
    /// vertically (`(h - bh) / 2`, rounded toward zero); the field gets
    /// resized to button x minus `btn_gutter`, and height h. Then `InvalidateSelfAndParents`.
    pub fn layout(&self, w: i32, h: i32) -> bool {
        let bh = if self.arrow.borrow().is_some() {
            self.rd(|s| s.button_h)
        } else {
            self.upd_with(h, |s, v| s.button_h = v);
            h
        };
        self.upd_with(w.wrapping_sub(self.rd(|s| s.button_w)), |s, v| s.button_x = v);
        self.upd_with(h.wrapping_sub(bh) / 2, |s, v| s.button_y = v);
        if let Some(fw) = self.get_text_edit_child()
            && let Some(te) = text_edit::query_text_edit(&*fw)
        {
            te.as_igz_win().set_size(self.rd(|s| s.button_x).wrapping_sub(i32::from(self.rd(|s| s.btn_gutter))), h);
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Opens the drop-down list. Returns false if it is already open, and the button shows the dropped frame while it is open.
    /// The list is as wide as the combo. With `FIT_LIST_WIDTH` it is the widest string + 8, at least the combo's width and at most the main window's width - 16 (or 1024).
    /// It is placed directly under the combo in screen coordinates, with the combo's height.
    /// It takes the combo's fill colour, font, font colours, drop-down outline colour, highlight colour and alpha. It uses zero scrollbar gutters and the text gutters.
    /// Strings are inserted without the private buffer, which is re-enabled afterwards. The selection is set without notifying. The modal result becomes the combo's selection, with notification.
    /// The list is then shut down and released, and the button returns to the enabled frame.
    pub fn do_drop_down(&self) -> bool {
        if self.rd(|s| s.dropped) {
            return false;
        }
        let lb = WinListBox::new(true);
        let lbi: &dyn WinListBoxInterface = &*lb;
        self.upd_with(true, |s, v| s.dropped = v);
        self.upd_with(self.rd(|s| s.arrow_src_left).wrapping_add(self.rd(|s| s.button_w).wrapping_mul(2)), |s, v| {
            s.arrow_frame_x = v
        });
        self.invalidate_self_and_parents();
        let abs = self.win.abs_area();
        let mut width = abs.right.wrapping_sub(abs.left);
        if self.rd(|s| s.flags) & flag::FIT_LIST_WIDTH != 0 {
            let widest = if self.rd(|s| s.width_dirty) {
                self.upd_with(0, |s, v| s.max_string_width = v);
                let mut m = 0;
                let font = self.font.borrow().clone();
                let strings = self.rd(|s| s.strings.clone());
                for s in &strings {
                    // The font's string width is read without a null
                    // check; without a font the strings measure nothing.
                    let w = font.as_ref().map_or(0, |f| f.get_string_width(s.as_bytes()));
                    m = self.rd(|s| s.max_string_width);
                    if m < w {
                        self.upd_with(w, |s, v| s.max_string_width = v);
                        m = w;
                    }
                }
                if strings.is_empty() {
                    m = 0;
                }
                self.upd_with(false, |s, v| s.width_dirty = v);
                m
            } else {
                self.rd(|s| s.max_string_width)
            };
            let mut w = widest.wrapping_add(DROP_WIDTH_PADDING);
            if width >= w {
                w = width;
            }
            let limit = match self.get_main_window() {
                Some(_) => match self.get_main_window() {
                    Some(m) => m.get_w().wrapping_sub(DROP_WIDTH_MAIN_MARGIN),
                    None => DROP_WIDTH_NO_MAIN,
                },
                None => DROP_WIDTH_NO_MAIN,
            };
            if w > limit {
                w = limit;
            }
            width = w;
        }
        let lbw = lbi.as_igzwin();
        lbw.set_id(LIST_BOX_ID);
        let h = self.get_h();
        lbi.as_igzwin().set_area(abs.left, abs.bottom, width.wrapping_add(abs.left), h.wrapping_add(abs.bottom));
        lbi.as_igzwin().set_fill_color_native(self.get_fill_color_native());
        lbi.set_font(self.font.borrow().clone());
        for i in 0..3u32 {
            let c = self.rd(|s| s.font_colors[i as usize]);
            if c != COLOR_UNSET {
                lbi.set_font_color(i, c);
            }
        }
        lbi.set_outline_drawing(true);
        let oc = self.rd(|s| s.drop_down_outline_color);
        lbi.set_outline_colors(oc, oc);
        lbi.set_highlight_color(self.rd(|s| s.highlight_color));
        lbi.set_highlight_fill_alpha(self.rd(|s| s.highlight_fill_alpha));
        lbi.set_scrollbar_gutters(0, 0);
        lbi.set_text_gutters(self.rd(|s| s.text_gutter_x), self.rd(|s| s.text_gutter_y));
        lbi.as_igzwin().set_flag(PRIVATE_BUFFER, false);
        let strings = self.rd(|s| s.strings.clone());
        for s in &strings {
            lbi.insert_string(s, -2, 0);
        }
        lbi.as_igzwin().set_flag(PRIVATE_BUFFER, true);
        lbi.set_selection(self.rd(|s| s.selection), false);
        let lb_win: WinRef = lb.clone();
        // The window manager from `get_window_manager()` is used without a check.
        let result = match self.get_window_manager() {
            Some(m) => m.do_modal_win(&lb_win),
            None => ids::MODAL_FAILED,
        };
        WinComboInterface::set_selection(self, result.cast_signed(), true);
        lb_win.shutdown();
        drop(lb_win);
        drop(lb);
        self.upd_with(false, |s, v| s.dropped = v);
        self.upd_with(self.rd(|s| s.arrow_src_left).wrapping_add(self.rd(|s| s.button_w)), |s, v| s.arrow_frame_x = v);
        self.invalidate_self_and_parents();
        true
    }

    /// `send_combo_changed_msg()`: sends the combo-changed command for this window; true.
    pub fn send_combo_changed_msg(&self) -> bool {
        vs::send_command(self, NOTIFY_COMBO_CHANGED);
        true
    }
}

/// Trims spaces and tabs from both ends of the string.
pub fn trim(s: &[u8]) -> &[u8] {
    let blank = |c: u8| c == b' ' || c == b'\t';
    let start = s.iter().position(|&c| !blank(c)).unwrap_or(s.len());
    let s = &s[start..];
    let end = s.iter().rposition(|&c| !blank(c)).map_or(0, |p| p + 1);
    &s[..end]
}

impl WinInterface for WinCombo {
    // Lists the interfaces this window answers, in lookup order. The combo's own interface is checked before the base window's.
    crate::win_interface_ids! { WinCombo { dyn WinComboInterface } }
    fn set_font_face(&self) -> Option<&dyn crate::controls::gen_dlg::ControlSetFont> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Combo(self))
    }
    crate::impl_win_plumbing!(win);

    /// Handles the text field's button-down notifications. On a combo that is not editable these open the list. They are consumed either way.
    /// The field's key notification sends the changed message. Everything else goes to the base window's message handling.
    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type.wrapping_add(0x64EA_AD2A) < 2 {
            if !self.rd(|s| s.editable) {
                self.do_drop_down();
            }
            return true;
        }
        if m.msg_type == text_edit::notify::KEY {
            self.send_combo_changed_msg();
            return true;
        }
        base::do_message(self, m)
    }

    /// Initialises the combo once. With a control manager, unset defaults are filled in: the down arrow image (no rect), the down colour, the font, the two font colours and the highlight colour. Without a font, initialisation fails.
    /// Then creates the text field, re-applies the enabled flag so the field and arrow frame follow, sets the selection without notifying, lays out the children to the current size, and runs the base init.
    fn init(&self) -> bool {
        if vs::get_init_flag(self) {
            return true;
        }
        if let Some(wcm) = services::wcm() {
            if self.arrow.borrow().is_none() {
                WinComboInterface::set_combo_down_arrow(self, wcm.system_bmp(SYS_BMP_DOWN_ARROW), None);
            }
            if self.rd(|s| s.down_color) == COLOR_UNSET {
                WinComboInterface::set_combo_down_color(self, wcm.default_color(COLOR_DOWN));
            }
            if self.font.borrow().is_none() {
                WinComboInterface::set_font(self, wcm.system_font(SYS_FONT_DEFAULT));
            }
            if self.rd(|s| s.font_colors[1]) == COLOR_UNSET {
                WinComboInterface::set_font_color(self, font_color::DISABLED, wcm.default_color(COLOR_FONT_DISABLED));
            }
            if self.rd(|s| s.font_colors[2]) == COLOR_UNSET {
                WinComboInterface::set_font_color(self, font_color::HIGHLIGHT, wcm.default_color(COLOR_FONT_HIGHLIGHT));
            }
            if self.rd(|s| s.highlight_color) == COLOR_UNSET {
                WinComboInterface::set_highlight_color(self, wcm.default_color(COLOR_HIGHLIGHT));
            }
        }
        if self.font.borrow().is_none() {
            return false;
        }
        self.create_text_edit();
        let enabled = self.get_flag(ENABLED);
        self.set_flag(ENABLED, enabled);
        WinComboInterface::set_selection(self, self.rd(|s| s.selection), false);
        let (w, h) = (self.get_w(), self.get_h());
        self.layout(w, h);
        base::init(self)
    }

    /// Hides the window, releases the arrow image and the font, then runs the base shutdown.
    fn shutdown(&self) -> bool {
        self.hide_window();
        let a = self.arrow.borrow_mut().take();
        drop(a);
        let f = self.font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }

    /// The requested size is raised to the window's minimum. If the size changes, the children are laid out first, and the right and bottom edges follow the raised size.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let mut w = r.wrapping_sub(l);
        let mut h = b.wrapping_sub(t);
        let mm = WinComboInterface::get_min_max_info(self);
        if w < mm.left {
            w = mm.left;
        }
        if h < mm.top {
            h = mm.top;
        }
        if w == self.get_w() && h == self.get_h() {
            base::set_area(self, l, t, r, b);
            return;
        }
        self.layout(w, h);
        base::set_area(self, l, t, w.wrapping_add(l), h.wrapping_add(t));
    }

    /// Refuses (returns 0) a change that sets the enabled bit while the list is down.
    /// After the base flag change, if the enabled flag itself changed, the text field's flag is set to match and the arrow shows the enabled or disabled frame. Then the window and its parents are invalidated.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        if mask & ENABLED != 0 && self.rd(|s| s.dropped) {
            return 0;
        }
        let r = base::set_flag(self, mask, on);
        if mask != ENABLED {
            return r;
        }
        if let Some(fw) = self.get_text_edit_child()
            && let Some(te) = text_edit::query_text_edit(&*fw)
        {
            te.as_igz_win().set_flag(ENABLED, on);
        }
        let m: i32 = if on { -1 } else { 0 };
        self.upd_with((m & self.rd(|s| s.button_w)).wrapping_add(self.rd(|s| s.arrow_src_left)), |s, v| {
            s.arrow_frame_x = v
        });
        self.invalidate_self_and_parents();
        r
    }

    /// Draws the button at its position, offset by the area being drawn. With an arrow image, the current frame is blitted to it. Without one, a raised rectangle is drawn in the down colour, raised unless the list is open.
    fn on_paint(&self) -> bool {
        let a = self.win.area_to_draw_to();
        let (bw, bh) = (self.rd(|s| s.button_w), self.rd(|s| s.button_h));
        let l = self.rd(|s| s.button_x).wrapping_add(a.left);
        let t = self.rd(|s| s.button_y).wrapping_add(a.top);
        let dst = Rect::new(l, t, l.wrapping_add(bw), t.wrapping_add(bh));
        // The draw context is read without a check in the original game.
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let arrow = self.arrow.borrow().clone();
        match arrow {
            Some(img) => {
                let sx = self.rd(|s| s.arrow_frame_x);
                let sy = self.rd(|s| s.arrow_src_top);
                let src = Rect::new(sx, sy, sx.wrapping_add(bw), sy.wrapping_add(bh));
                dc.blt(&img, &src, &dst);
            }
            None => {
                draw_support::draw_raised_rect(&*dc, &dst, self.rd(|s| s.down_color), !self.rd(|s| s.dropped), true);
            }
        }
        true
    }
    /// Only in Avenue (live play): the paint is pure; it draws only the down button (the text field and the list
    /// are child windows of their own). Hashes everything it reads: the button's size and place, the arrow image
    /// with its frame and source, the button colour and whether the list is down (and the flags, selection and
    /// item count, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        self.rd(|s| {
            (s.flags, s.selection, s.dropped, s.count, s.editable).hash(h);
            (s.button_w, s.button_h, s.button_x, s.button_y, s.arrow_frame_x, s.arrow_src_left, s.arrow_src_top)
                .hash(h);
            s.down_color.hash(h);
        });
        paint_hash::buffer(self.arrow.borrow().as_ref(), h);
        true
    }

    /// Sets the fill colour as the base window does, then passes it to the text field.
    fn set_fill_color_native(&self, native: u32) {
        base::set_fill_color_native(self, native);
        if let Some(fw) = self.get_text_edit_child()
            && let Some(te) = text_edit::query_text_edit(&*fw)
        {
            te.as_igz_win().set_fill_color_native(native);
        }
    }

    /// Up selects the previous string and Down selects the next, both notifying. Returns true even when the new index is out of range. Alt+Down opens the list.
    /// Any other key is forwarded to the notification target as a key-down message, and its result is returned.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match key {
            vk::UP => {
                WinComboInterface::set_selection(self, self.rd(|s| s.selection).wrapping_sub(1), true);
                true
            }
            vk::DOWN => {
                if flags & key_flags::ALT != 0 {
                    self.do_drop_down();
                    return true;
                }
                WinComboInterface::set_selection(self, self.rd(|s| s.selection).wrapping_add(1), true);
                true
            }
            _ => vs::send_to_notification_target(self, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
        }
    }

    /// Forwards the key-up to the notification target as a type 6 message.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(self, msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// A left button down opens the drop-down list and is consumed.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.do_drop_down();
        true
    }
}

impl Drop for WinCombo {
    /// Shuts the combo down, clears the list, then releases the base window.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

/// The combo interface, a view of the combo window.
pub trait WinComboInterface: WinInterface {
    fn as_igzwin(&self) -> Option<WinRef>;
    fn get_line_input(&self) -> Option<WinRef>;
    /// The text edit field, created first when missing (None when that fails).
    /// The text edit is `text_edit::query_text_edit` of the window returned.
    fn get_text_edit(&self) -> Option<WinRef>;
    /// Sets the flag bit f: calls `set_combo_flags(flags | f)` unless already set.
    fn set_combo_flag(&self, f: u32);
    /// `set_combo_flags(f)`: a change of bit 1 marks the cached width stale.
    fn set_combo_flags(&self, f: u32);
    /// Clears the flag bit f: calls `set_combo_flags(flags & ~f)` when set.
    fn clear_combo_flag(&self, f: u32);
    fn is_combo_flag_set(&self, f: u32) -> bool;
    fn get_combo_flags(&self) -> u32;
    /// `set_font(font)`: stored, and handed to the field.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
    /// `set_font_color(idx, color)`: false above 2; a change repaints and goes to the field as its
    /// colour `idx * 2`.
    fn set_font_color(&self, idx: u32, color: u32) -> bool;
    /// `get_font_color_value(idx)`: the slot as stored.
    fn get_font_color_value(&self, idx: u32) -> u32;
    /// `get_font_color(idx)`: None while unset (0xDEADBEEF).
    fn get_font_color(&self, idx: u32) -> Option<u32>;
    /// `clear_font_color(idx)`: calls `set_font_color(idx, 0xDEADBEEF)`.
    fn clear_font_color(&self, idx: u32) -> bool;
    /// `set_highlight_color(color)`: also the field's colour 5.
    fn set_highlight_color(&self, color: u32) -> bool;
    /// `get_highlight_color()`: None while unset.
    fn get_highlight_color(&self) -> Option<u32>;
    /// `set_highlight_fill_alpha(alpha)`: clamped to 0..1.
    fn set_highlight_fill_alpha(&self, alpha: f32) -> bool;
    fn get_highlight_fill_alpha(&self) -> f32;
    fn get_editable(&self) -> bool;
    /// `set_editable(editable)`: the field's EDITABLE edit flag.
    fn set_editable(&self, editable: bool) -> bool;
    fn set_drop_down_outline_color(&self, color: u32) -> bool;
    fn get_drop_down_outline_color(&self) -> u32;
    fn remove_string(&self, text: &str) -> bool;
    fn remove_string_index(&self, index: i32) -> bool;
    fn remove_all_strings(&self);
    /// `insert_string(text, index)`: 0 at the front, -2 or an index at or past the counter at the
    /// back, else before string `index` (false for other negative indices).
    fn insert_string(&self, text: &str, index: i32) -> bool;
    fn set_selection(&self, index: i32, notify: bool) -> bool;
    fn get_selection(&self) -> i32;
    /// `get_selection_and_string()`: the selection and
    /// `get_string_from_index(selection)` (None when that fails; the original
    /// leaves the string as it was). The result is always true.
    fn get_selection_and_string(&self) -> (i32, Option<String>);
    fn get_string_from_index(&self, index: i32) -> Option<String>;
    /// `get_index_from_string(text)`: the first string equal to `text` (case-sensitive).
    fn get_index_from_string(&self, text: &str) -> Option<i32>;
    fn set_combo_down_arrow(&self, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool;
    /// `get_combo_down_arrow()`: the image
    /// and the image rect (four frames wide); the result is "has an image".
    fn get_combo_down_arrow(&self) -> (Option<Rc<dyn BufferInterface>>, Rect);
    fn set_combo_down_color(&self, color: u32) -> bool;
    fn get_combo_down_color(&self) -> u32;
    /// Sets the gutter around the button, taking a signed byte.
    fn set_btn_gutter(&self, gutter: i8) -> bool;
    /// Gets the gutter around the button, returned as a signed byte.
    fn get_btn_gutter(&self) -> i8;
    /// Sets the gutters around the text from two signed byte values.
    fn set_text_gutters(&self, x: i8, y: i8) -> bool;
    /// Gets the gutters around the text as two signed byte values.
    fn get_text_gutters(&self) -> (i8, i8);
    /// Gets the min and max size info: (left, top) the minimum
    /// width and height, (right, bottom) the maximum.
    fn get_min_max_info(&self) -> Rect;
}
framework::interface_id!(dyn WinComboInterface = IID_IGZWINCOMBO);

impl WinComboInterface for WinCombo {
    /// Returns this combo as a window reference.
    fn as_igzwin(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// Returns the text field, the same as `get_text_edit`.
    fn get_line_input(&self) -> Option<WinRef> {
        WinComboInterface::get_text_edit(self)
    }

    /// Returns the text field, creating it first if it does not exist yet.
    fn get_text_edit(&self) -> Option<WinRef> {
        if let Some(w) = self.get_text_edit_child() {
            return Some(w);
        }
        if !self.create_text_edit() {
            return None;
        }
        self.get_text_edit_child()
    }

    fn set_combo_flag(&self, f: u32) {
        let v = self.rd(|s| s.flags);
        if v & f != 0 {
            return;
        }
        self.set_combo_flags(v | f);
    }

    fn set_combo_flags(&self, f: u32) {
        let old = self.rd(|s| s.flags);
        if old == f {
            return;
        }
        self.upd_with(f, |s, v| s.flags = v);
        if (old ^ f) & flag::FIT_LIST_WIDTH != 0 {
            self.upd_with(true, |s, v| s.width_dirty = v);
        }
    }

    fn clear_combo_flag(&self, f: u32) {
        let v = self.rd(|s| s.flags);
        if v & f == 0 {
            return;
        }
        self.set_combo_flags(v & !f);
    }

    fn is_combo_flag_set(&self, f: u32) -> bool {
        self.rd(|s| s.flags) & f != 0
    }

    fn get_combo_flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }

    /// Releases the old font, keeps the new one, and passes it to the text field.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        let f = self.font.borrow().clone();
        self.with_text_edit(|te| te.set_font(f));
    }

    /// Only indices 0 to 2 are handled. The colour is stored, and an unchanged value returns true without repainting.
    /// A changed value repaints. When the text field exists, the colour is passed to it for the matching slot: text, disabled text or highlighted text.
    fn set_font_color(&self, idx: u32, color: u32) -> bool {
        if idx > 2 {
            return false;
        }
        let same = self.upd(|s| std::mem::replace(&mut s.font_colors[idx as usize], color) == color);
        if same {
            return true;
        }
        self.invalidate_self_and_parents();
        self.with_text_edit(|te| te.set_font_color_idx(idx * 2, color));
        true
    }

    fn get_font_color_value(&self, idx: u32) -> u32 {
        self.color_slot(idx)
    }

    fn get_font_color(&self, idx: u32) -> Option<u32> {
        let c = self.color_slot(idx);
        if c == COLOR_UNSET { None } else { Some(c) }
    }

    /// Clears the colour by setting it to the unset sentinel, using the same path as setting a colour.
    fn clear_font_color(&self, idx: u32) -> bool {
        WinComboInterface::set_font_color(self, idx, COLOR_UNSET)
    }

    /// Stores the highlight colour, then passes it to the text field as its highlighted background colour.
    fn set_highlight_color(&self, color: u32) -> bool {
        self.upd_with(color, |s, v| s.highlight_color = v);
        let c = self.rd(|s| s.highlight_color);
        self.with_text_edit(|te| te.set_font_color_idx(text_edit::color_idx::HIGHLIGHT_BACKGROUND, c));
        true
    }

    fn get_highlight_color(&self) -> Option<u32> {
        let c = self.rd(|s| s.highlight_color);
        if c == COLOR_UNSET { None } else { Some(c) }
    }

    /// Clamps the alpha to the range 0 to 1. A NaN passes through unchanged.
    fn set_highlight_fill_alpha(&self, alpha: f32) -> bool {
        let v = if 0.0 > alpha { 0.0 } else { alpha };
        let v = if 1.0 < v { 1.0 } else { v };
        self.upd_with(v, |s, v| s.highlight_fill_alpha = v);
        true
    }

    fn get_highlight_fill_alpha(&self) -> f32 {
        self.rd(|s| s.highlight_fill_alpha)
    }

    fn get_editable(&self) -> bool {
        self.rd(|s| s.editable)
    }

    /// Makes the text field editable or read-only to match.
    fn set_editable(&self, editable: bool) -> bool {
        self.with_text_edit(|te| {
            if editable {
                te.set_edit_flag(text_edit::flag::EDITABLE);
            } else {
                te.clear_edit_flag(text_edit::flag::EDITABLE);
            }
        });
        self.upd_with(editable, |s, v| s.editable = v);
        true
    }

    fn set_drop_down_outline_color(&self, color: u32) -> bool {
        self.upd_with(color, |s, v| s.drop_down_outline_color = v);
        true
    }

    fn get_drop_down_outline_color(&self) -> u32 {
        self.rd(|s| s.drop_down_outline_color)
    }

    /// If the string is found, its cached width is marked stale and that index is removed. Returns the result of the removal.
    fn remove_string(&self, text: &str) -> bool {
        match WinComboInterface::get_index_from_string(self, text) {
            Some(i) => {
                self.upd_with(true, |s, v| s.width_dirty = v);
                WinComboInterface::remove_string_index(self, i)
            }
            None => false,
        }
    }

    /// Returns false if the index is not below the count. Index 0 unlinks the head. Other indices walk the list, and a negative index never matches and returns false.
    /// The count goes down and the cached width is marked stale. The selection is left unchanged.
    fn remove_string_index(&self, index: i32) -> bool {
        if self.rd(|s| s.count) <= index {
            return false;
        }
        {
            let removed = self.upd(|st| {
                if index < 0 || index.wrap::<usize>() >= st.strings.len() {
                    return false;
                }
                st.strings.remove(index.wrap::<usize>());
                true
            });
            if !removed {
                return false;
            }
        }
        self.upd_with(self.rd(|s| s.count) - 1, |s, v| s.count = v);
        self.upd_with(true, |s, v| s.width_dirty = v);
        true
    }

    /// Removes every string, resets the count to zero and the selection to -1, and marks the cached width stale.
    fn remove_all_strings(&self) {
        let old = self.upd(|s| std::mem::take(&mut s.strings));
        drop(old);
        self.upd_with(0, |s, v| s.count = v);
        self.upd_with(-1, |s, v| s.selection = v);
        self.upd_with(true, |s, v| s.width_dirty = v);
    }

    fn insert_string(&self, text: &str, index: i32) -> bool {
        {
            let inserted = self.upd(|st| {
                if index == 0 {
                    st.strings.insert(0, text.to_string());
                } else if index == -2 || st.count <= index {
                    st.strings.push(text.to_string());
                } else {
                    // The walk from the head stops at the end of the list: an
                    // index the list does not reach (any negative one) fails.
                    if index < 0 || index.wrap::<usize>() >= st.strings.len() {
                        return false;
                    }
                    st.strings.insert(index.wrap::<usize>(), text.to_string());
                }
                true
            });
            if !inserted {
                return false;
            }
        }
        self.upd_with(self.rd(|s| s.count) + 1, |s, v| s.count = v);
        self.upd_with(true, |s, v| s.width_dirty = v);
        true
    }

    /// Returns false for a negative index or one not below the count. Otherwise stores the selection. If the text field exists, its text is set to the selected string, trimmed of spaces and tabs.
    /// Then invalidates the window and its parents and, if asked, sends the changed notification.
    fn set_selection(&self, index: i32, notify: bool) -> bool {
        if index < 0 || self.rd(|s| s.count) <= index {
            return false;
        }
        self.upd_with(index, |s, v| s.selection = v);
        if let Some(fw) = self.get_text_edit_child() {
            let text = self.rd(|s| s.strings.get(index.wrap::<usize>()).cloned().unwrap_or_default());
            if let Some(te) = text_edit::query_text_edit(&*fw) {
                let t = trim(text.as_bytes());
                te.set_text(t, t.len().trunc::<u32>(), false);
            }
        }
        self.invalidate_self_and_parents();
        if notify {
            self.send_combo_changed_msg();
        }
        true
    }

    fn get_selection(&self) -> i32 {
        self.rd(|s| s.selection)
    }

    /// Returns the current selection index together with its string.
    fn get_selection_and_string(&self) -> (i32, Option<String>) {
        let sel = self.rd(|s| s.selection);
        (sel, WinComboInterface::get_string_from_index(self, sel))
    }

    /// Returns a copy of the string at the given index.
    fn get_string_from_index(&self, index: i32) -> Option<String> {
        let pos = self.get_string_address_from_index(index)?;
        self.rd(|s| s.strings.get(pos).cloned())
    }

    /// Searches the list for an entry whose text equals `text`, using the library's equality comparison with its flag set to true.
    fn get_index_from_string(&self, text: &str) -> Option<i32> {
        self.rd(|st| st.strings.iter().position(|s| s == text)).map(framework::cast::IntCast::trunc::<i32>)
    }

    /// Replaces the down-arrow image, releasing the old one and keeping the new one.
    /// Without an image, the button sits at (0, 0), is 16 wide and as tall as the combo. With a rect, the button starts at the rect's top-left, is a quarter of the rect's width (rounding toward zero) and the rect's height. Without a rect, it sits at (0, 0), is a quarter of the image's width and the image's height.
    /// The combo is then grown so it is at least as large as the button in each dimension.
    fn set_combo_down_arrow(&self, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        let old = std::mem::replace(&mut *self.arrow.borrow_mut(), image);
        drop(old);
        let img = self.arrow.borrow().clone();
        let h = match (img, rect) {
            (None, _) => {
                self.upd_with(0, |s, v| s.arrow_src_left = v);
                self.upd_with(0, |s, v| s.arrow_src_top = v);
                self.upd_with(DEFAULT_BUTTON_WIDTH, |s, v| s.button_w = v);
                self.get_h()
            }
            (Some(_), Some(r)) => {
                self.upd_with(r.left, |s, v| s.arrow_src_left = v);
                self.upd_with(r.top, |s, v| s.arrow_src_top = v);
                self.upd_with(r.right.wrapping_sub(r.left) / 4, |s, v| s.button_w = v);
                r.bottom.wrapping_sub(r.top)
            }
            (Some(b), None) => {
                self.upd_with(0, |s, v| s.arrow_src_left = v);
                self.upd_with(0, |s, v| s.arrow_src_top = v);
                self.upd_with(b.width().cast_signed() / 4, |s, v| s.button_w = v);
                b.height().cast_signed()
            }
        };
        self.upd_with(h, |s, v| s.button_h = v);
        let w = self.get_w();
        let ch = self.get_h();
        let nw = if w >= self.rd(|s| s.button_w) { w } else { self.rd(|s| s.button_w) };
        let nh = if ch >= self.rd(|s| s.button_h) { ch } else { self.rd(|s| s.button_h) };
        self.set_size(nw, nh);
        true
    }

    /// Returns the down-arrow image and its rectangle, built from the stored position and size fields.
    fn get_combo_down_arrow(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        let l = self.rd(|s| s.arrow_src_left);
        let t = self.rd(|s| s.arrow_src_top);
        let r = Rect::new(
            l,
            t,
            l.wrapping_add(self.rd(|s| s.button_w).wrapping_mul(4)),
            self.rd(|s| s.button_h).wrapping_add(t),
        );
        (self.arrow.borrow().clone(), r)
    }

    /// Stores the down-arrow colour and repaints.
    fn set_combo_down_color(&self, color: u32) -> bool {
        self.upd_with(color, |s, v| s.down_color = v);
        self.invalidate_self_and_parents();
        true
    }

    fn get_combo_down_color(&self) -> u32 {
        self.rd(|s| s.down_color)
    }

    /// Stores the button gutter, then re-lays out the combo at its current size.
    fn set_btn_gutter(&self, gutter: i8) -> bool {
        self.upd_with(gutter, |s, v| s.btn_gutter = v);
        let (w, h) = (self.get_w(), self.get_h());
        self.layout(w, h);
        true
    }

    fn get_btn_gutter(&self) -> i8 {
        self.rd(|s| s.btn_gutter)
    }

    /// Stores the text gutters. If a text field exists, passes the gutters to it and resizes the combo to its current size.
    fn set_text_gutters(&self, x: i8, y: i8) -> bool {
        self.upd_with(x, |s, v| s.text_gutter_x = v);
        self.upd_with(y, |s, v| s.text_gutter_y = v);
        let done = self.with_text_edit(|te| {
            te.set_text_gutter_x(i32::from(x).cast_unsigned());
            te.set_text_gutter_y(i32::from(y).cast_unsigned());
        });
        if done.is_some() {
            let (w, h) = (self.get_w(), self.get_h());
            self.set_size(w, h);
        }
        true
    }

    fn get_text_gutters(&self) -> (i8, i8) {
        (self.rd(|s| s.text_gutter_x), self.rd(|s| s.text_gutter_y))
    }

    /// Returns the minimum and maximum size. The minimum is at least 1 by 1 and the maximum is 0x7FFFFFFF in both directions.
    /// The button size is 16 by 8 without an image. With a text field, the width grows by the button gutter plus 1, and a non-positive height becomes 1.
    fn get_min_max_info(&self) -> Rect {
        let mut r = Rect::new(0, 0, MAX_SIZE, MAX_SIZE);
        if self.arrow.borrow().is_some() {
            r.left = self.rd(|s| s.button_w);
            r.top = self.rd(|s| s.button_h);
        } else {
            r.left = DEFAULT_BUTTON_WIDTH;
            r.top = DEFAULT_BUTTON_HEIGHT;
        }
        if self.get_text_edit_child().is_some() {
            r.left = r.left.wrapping_add(i32::from(self.rd(|s| s.btn_gutter))).wrapping_add(1);
            if r.top <= 0 {
                r.top = 1;
            }
        }
        r.right = MAX_SIZE;
        r.bottom = MAX_SIZE;
        r
    }
}

/// The concrete [`WinCombo`] behind a window, when the window is one.
pub fn as_combo(w: &dyn WinInterface) -> Option<&WinCombo> {
    crate::win_class_as!(w, Combo)
}

/// Creates a new combo box, passing `1` to its constructor.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinCombo::new(true)))
}

/// AddCls(1435, `CreateWinCombo`) and, as `ControlVocabularyWinCombo`
/// does, the script interpreter under 1093461142.
pub fn register() {
    com::add_cls(CLSID_GZWIN_COMBO, create);
    script_props::register_interpreter(IID_IGZWINCOMBO, interpret_properties);
}

/// Script property IDs `InterpretPropertiesWinCombo` reads.
pub mod props {
    /// 61455 / 61456 / 61457 (colour "(r,g,b)", post pass): `SetFontColor` 0 / 1 / 2.
    pub const COLOR_NORMAL: u32 = 61455;
    pub const COLOR_DISABLED: u32 = 61456;
    pub const COLOR_HIGHLIGHT: u32 = 61457;
    /// 1032 (colour, post pass): `SetHighlightColor`.
    pub const HIGHLIGHT_COLOR: u32 = 1032;
    /// 1035 (colour, post pass): `SetDropDownOutlineColor`.
    pub const OUTLINE_COLOR: u32 = 1035;
    /// 2050 (colour, post pass): `SetComboDownColor`.
    pub const DOWN_COLOR: u32 = 2050;
    /// 1024 (uint32, post pass): SetEditable(value == 1).
    pub const EDITABLE: u32 = 1024;
    /// 1282 (string, repeatable, post pass): InsertString(text, -2).
    pub const ITEM: u32 = 1282;
    /// 1281 (uint32, post pass): SetSelection(value, true).
    pub const SELECTION: u32 = 1281;
    /// 61440 (pre pass): a system font ID (uint32, `SetFont`) or a name
    /// (string, only recorded with `SetWinFont`).
    pub const FONT: u32 = 61440;
    /// 2048 (string "{%x,%x}", pre pass): the down-arrow image.
    pub const ARROW_IMAGE: u32 = 2048;
    /// 2049 (rect, pre pass): the arrow image rect.
    pub const ARROW_RECT: u32 = 2049;
    /// 2051 (uint32, pre pass): `SetBtnGutter` (low byte, signed).
    pub const BTN_GUTTER: u32 = 2051;
    /// 61444 (coords, pre pass): `SetTextGutters` (low bytes, signed).
    pub const TEXT_GUTTERS: u32 = 61444;
}

/// Converts an RGB value to a native color using `convert_rgb_value_to_native`.
/// Unlike the original game, which dereferences a null graphic system, this returns 0
/// when there is none.
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Applies script properties to the window's combo interface.
/// The post pass (when `pre` is false) sets the three font colours, the highlight, outline and down colours, and the editable flag. It appends the string entries (string variants, 0x800E), selects entry 1281 and notifies.
/// The pre pass sets the font, the down-arrow image with its rect, the button gutter and the text gutters.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(c) = as_combo(&**win) else { return };
    let c: &dyn WinComboInterface = c;
    if !pre {
        for (prop, idx) in [(props::COLOR_NORMAL, 0), (props::COLOR_DISABLED, 1), (props::COLOR_HIGHLIGHT, 2)] {
            if let Some((r, g, b)) = script_props::get_property_color(params, prop) {
                c.set_font_color(idx, gs_native(r, g, b));
            }
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, props::HIGHLIGHT_COLOR) {
            c.set_highlight_color(gs_native(r, g, b));
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, props::OUTLINE_COLOR) {
            c.set_drop_down_outline_color(gs_native(r, g, b));
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, props::DOWN_COLOR) {
            c.set_combo_down_color(gs_native(r, g, b));
        }
        if let Some(v) = script_props::get_property_u32(params, props::EDITABLE) {
            c.set_editable(v == 1);
        }
        for (id, v) in params {
            if *id == props::ITEM {
                // The variant type 32782 (0x800E) means a string.
                if let Some(VariantValue::String(s)) = v {
                    c.insert_string(s, -2);
                }
            }
        }
        if let Some(v) = script_props::get_property_u32(params, props::SELECTION) {
            c.set_selection(v.cast_signed(), true);
        }
        return;
    }
    match script_props::get_property_u32(params, props::FONT) {
        Some(id) => {
            let font = services::wcm().and_then(|m| m.system_font(id.cast_signed()));
            c.set_font(font);
            script_props::set_gzwin_font_id(win, id, 0);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, props::FONT) {
                script_props::set_gzwin_font_name(win, name, 0);
            }
        }
    }
    if let Some(text) = script_props::get_property_string(params, props::ARROW_IMAGE) {
        let (n, group, instance) = vs::scan_hex_pair(text);
        if n == 2 {
            let buf = vs::load_buffer(group, instance);
            if let Some(b) = buf.as_ref() {
                match script_props::get_property_rect(params, props::ARROW_RECT) {
                    Some(r) => c.set_combo_down_arrow(Some(b.clone()), Some(&r)),
                    None => c.set_combo_down_arrow(Some(b.clone()), None),
                };
            }
            script_props::set_gzwin_image(win, group, instance, 0);
        }
    }
    if let Some(v) = script_props::get_property_u32(params, props::BTN_GUTTER) {
        c.set_btn_gutter((v.trunc::<u8>()).cast_signed());
    }
    if let Some((x, y)) = script_props::get_property_coords(params, props::TEXT_GUTTERS) {
        c.set_text_gutters((x.trunc::<u8>()).cast_signed(), (y.trunc::<u8>()).cast_signed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_is_spaces_and_tabs_only() {
        assert_eq!(trim(b"  a b\t "), b"a b");
        assert_eq!(trim(b"\t\t"), b"");
        assert_eq!(trim(b""), b"");
        // Trimming does not treat newlines as blanks.
        assert_eq!(trim(b"\nx\n"), b"\nx\n");
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<ComboState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = ComboState::new(true);
        assert_eq!(s.flags, 0);
        assert!(s.strings.is_empty());
        assert_eq!(s.selection, -1);
        assert!(!s.dropped);
        assert_eq!(s.count, 0);
        assert_eq!(s.font_colors, [COLOR_UNSET; 3]);
        assert_eq!(s.highlight_color, COLOR_UNSET);
        assert_eq!(s.highlight_fill_alpha, 1.0);
        assert_eq!(s.drop_down_outline_color, 0);
        assert!(s.editable);
        assert_eq!((s.button_w, s.button_h), (DEFAULT_BUTTON_WIDTH, DEFAULT_BUTTON_HEIGHT));
        assert_eq!(s.down_color, COLOR_UNSET);
        assert_eq!(s.btn_gutter, DEFAULT_BTN_GUTTER);
        assert_eq!((s.text_gutter_x, s.text_gutter_y), (DEFAULT_TEXT_GUTTER_X, DEFAULT_TEXT_GUTTER_Y));
        assert!(!s.width_dirty);
        assert_eq!(s.max_string_width, 0);
        assert!(!ComboState::new(false).editable);
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let c = WinCombo::construct(false);
        c.upd_with(7, |s, v| s.flags = v);
        assert_eq!(c.rd(|s| s.flags), 7);
        c.upd_with(c.rd(|s| s.count) + 1, |s, v| s.count = v);
        assert_eq!(c.rd(|s| s.count), 1);
        c.upd(|s| s.strings.push("a".to_string()));
        assert_eq!(c.strings(), vec!["a".to_string()]);
        assert_eq!(c.font_colors_raw(), [COLOR_UNSET; 3]);
    }
}
