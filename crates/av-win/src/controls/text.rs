//! Text label: a caption drawn with a font into a text rectangle that follows a 3x3 alignment grid, with gutters, optional word wrap, an optional opaque background fill, an optional 1-pixel outline, and two text colours (foreground at index 0, background at index 1).
//! Object model: the data lives in [`WinTextData`], and its behaviour is implemented on that struct. Methods that make virtual calls take `this: &dyn WinTextInterface`, the most derived object.
//! [`WinTextInterface`] is the text-window interface and a sub-trait of [`WinInterface`], so `this` reaches both the window slots and the text slots. [`WinText`] is the concrete class. A derived class embeds `Window` and `WinTextData`, forwards the `WinInterface` slots it overrides to the `WinTextData` methods, implements `WinTextInterface`, and registers itself with [`register_text_class`] so [`query_text`] can find it.
//! Fields: font, font style, horizontal and vertical gutters, text offsets, text rect, window text flags, outline colour, alignment, text colours (foreground and background), and paragraph alignment.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::VariantValue;
use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::FontInterface;
use crate::flags::*;
use crate::ids;
use crate::message::{Message, msg};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::types::Color;
use crate::win::{self, WinInterface, WinRef, Window, base};

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(1426, `CreateWinText`).
pub const CLSID_GZWIN_TEXT: u32 = ids::CLSID_GZWIN_TEXT;
/// IID 556588063 (0x212CDC1F) maps to the `WinTextInterface` interface.
pub const IID_IGZWINTEXT: u32 = ids::IID_IGZWINTEXT;

/// The win text flag word (`flags`), read by `get_win_text_flag` and written by
/// `set_win_text_flag`.
pub mod text_flag {
    /// `DoMessage` hands every non-key message to the parent window, mouse
    /// coordinates moved by the window origin (`DoMessage`). Script `notify`.
    pub const NOTIFY_PARENT: u32 = 0x1;
    /// Word wrap: the minimal text area is measured in lines
    /// (`get_min_text_area`); SetWinTextFlag(2) recalculates the text rect.
    /// Script `wrapped`.
    pub const WRAP: u32 = 0x2;
    /// Opaque background: `Paint` fills the area with the fill colour;
    /// SetWinTextFlag(4, on) sets window flag 0x20000 to `!on` and 0x40000
    /// to 0x20000. Script `opaque`.
    pub const OPAQUE: u32 = 0x4;
    /// Draw a 1-pixel outline in the outline colour (`SetOutlineUse`).
    pub const OUTLINE: u32 = 0x8;
    /// Both text colours equal the font's own (SetTextColor(idx, Color)
    /// keeps it current); `Paint` then passes 0x8000000 for both colours.
    pub const FONT_COLORS: u32 = 0x1000_0000;
}

/// Default text flags are wrap and opaque (6).
pub const DEFAULT_WIN_TEXT_FLAGS: u32 = text_flag::WRAP | text_flag::OPAQUE;
/// The default text rect is (0, 0, 8, 8).
pub const DEFAULT_TEXT_RECT: Rect = Rect { left: 0, top: 0, right: 8, bottom: 8 };
/// WinText ctor: `movw $0x202, 0x164` → gutters (2, 2).
pub const DEFAULT_GUTTERS: (i8, i8) = (2, 2);
/// Text colours start as an unset sentinel (0xDEADBEEF). Lookups treat it as unset, and the font's colours are used instead.
pub const TEXT_COLOR_UNSET: u32 = 0xDEAD_BEEF;
/// `Paint`: both colour arguments of `DrawTextParagraph` when `FONT_COLORS` is set.
pub const FONT_OWN_COLOR: u32 = 0x0800_0000;
/// When the font style is 0, the system font for the default id 1754676300 is used.
pub const FONT_DEFAULT: i32 = 1754676300;
/// `SetAlignment`: `d_100a1bd30`, the `DrawTextParagraph` alignment per alignment
/// index (0 left, 1 centre, 2 right).
pub const PARAGRAPH_ALIGN: [i32; 9] = [0, 0, 0, 1, 1, 1, 2, 2, 2];
/// `get_min_text_area`(…, true, false): the width cap is 60 line heights.
pub const AUTOFIT_WIDTH_IN_LINES: i32 = 60;
/// Without a font, the minimum text area is (0, 0, 1, 1).
pub const NO_FONT_TEXT_AREA: Rect = Rect { left: 0, top: 0, right: 1, bottom: 1 };

/// Text colour index: 0 is the foreground colour, 1 is the background colour.
pub mod color_idx {
    /// The text colour.
    pub const FOREGROUND: u32 = 0;
    /// The background colour.
    pub const BACKGROUND: u32 = 1;
}

/// Alignment indices (`SetAlignment`; the UI script vocabulary of
/// `ControlVocabularyWinText`: lefttop … rightbottom). Horizontal = idx / 3,
/// vertical = idx % 3 (`calc_text_pos` tests the masks 0x49 / 0x92).
pub mod align {
    pub const LEFT_TOP: u32 = 0;
    pub const LEFT_CENTER: u32 = 1;
    pub const LEFT_BOTTOM: u32 = 2;
    pub const CENTER_TOP: u32 = 3;
    pub const CENTER: u32 = 4;
    pub const CENTER_BOTTOM: u32 = 5;
    pub const RIGHT_TOP: u32 = 6;
    pub const RIGHT_CENTER: u32 = 7;
    pub const RIGHT_BOTTOM: u32 = 8;
}

/// Script property IDs for text-label controls.
pub mod prop {
    /// 0xF000 `font`: a system font ID (uint32) or a font name (string).
    pub const FONT: u32 = 61440;
    /// 0xF001 `bkgcolor` "(r,g,b)" → SetTextColor(1, …).
    pub const BKG_COLOR: u32 = 61441;
    /// 0xF002 `forecolor` "(r,g,b)" → SetTextColor(0, …).
    pub const FORE_COLOR: u32 = 61442;
    /// 0xF003 `notify` → SetWinTextFlag(1, v != 0).
    pub const NOTIFY: u32 = 61443;
    /// 0xF004 `gutters` "(x,y)" → `SetGutters`; absent → SetGutters(0, 0).
    pub const GUTTERS: u32 = 61444;
    /// 0xF008 `center`: the one alignment keyword mapped (to 4).
    pub const CENTER: u32 = 61448;
    /// 0xF015 `align` (applied in the post pass).
    pub const ALIGN: u32 = 61461;
    /// 0x300 `wrapped` → SetWinTextFlag(2, v != 0).
    pub const WRAPPED: u32 = 768;
    /// 0x301 `opaque` → SetWinTextFlag(4, v != 0); 0 also sets window flag 0x20000.
    pub const OPAQUE: u32 = 769;
    /// 0x302 `defcolor` (in the vocabulary, not read by `InterpretProperties`).
    pub const DEFCOLOR: u32 = 770;
    /// 0x303 `dbgdrawarea` (in the vocabulary, not read by `InterpretProperties`).
    pub const DBGDRAWAREA: u32 = 771;
    /// 0x304 `autofit`: present → FitWindowToText(false, false).
    pub const AUTOFIT: u32 = 772;
    /// 0x305 `textoffsets` "(x,y)" → `SetTextOffsets`.
    pub const TEXT_OFFSETS: u32 = 773;
}

/// Window parameter the script's font property is recorded under. The parameter is 0 in every call, so the value is this constant.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PARAM_SCRIPT_FONT: u32 = (-89932155i32) as u32;
/// `InterpretPropertiesWinText`: SetParam(-623931492 (0xDACF8F9C),
/// VariantValue(bool autofit)).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PARAM_SCRIPT_AUTOFIT: u32 = (-623931492i32) as u32;

// ---------------------------------------------------------------------------
// WinTextInterface
// ---------------------------------------------------------------------------

/// `WinTextInterface` is the text interface, layered on the window interface.
/// Setting the caption is [`WinInterface::set_caption`].
pub trait WinTextInterface: WinInterface {
    /// The WinText data of the object.
    fn text_data(&self) -> &WinTextData;
    /// `this` as the interface (what the methods of [`WinTextData`] take).
    fn as_igz_win_text(&self) -> &dyn WinTextInterface;

    /// Returns this control as the window interface (`as_igz_win`).
    fn as_igz_win(&self) -> &dyn WinInterface {
        self.as_win()
    }
    /// Resizes the window to fit its text, taking two booleans (`fit_window_to_text`).
    fn fit_window_to_text(&self, a: bool, b: bool) -> bool {
        self.text_data().fit_window_to_text(self.as_igz_win_text(), a, b)
    }
    /// Reports whether a text flag is set (`get_win_text_flag`).
    fn get_win_text_flag(&self, text_flag: u32) -> bool {
        self.text_data().get_win_text_flag(text_flag)
    }
    /// Sets or clears a text flag (`set_win_text_flag`).
    fn set_win_text_flag(&self, text_flag: u32, on: bool) -> bool {
        self.text_data().set_win_text_flag(self.as_igz_win_text(), text_flag, on)
    }
    /// Sets the text colour for index 0 from a native colour value (`set_text_color_native`).
    fn set_text_color_native(&self, native: u32) -> bool {
        self.text_data().set_text_color_native(self.as_igz_win_text(), native)
    }
    /// Gets the native text colour for index 0 (`get_text_color_native`).
    fn get_text_color_native(&self) -> Option<u32> {
        self.text_data().get_text_color_native(self.as_igz_win_text())
    }
    /// Clears the text colour for index 0 (`clear_text_color`).
    fn clear_text_color(&self) -> bool {
        self.text_data().clear_text_color(self.as_igz_win_text())
    }
    /// Sets the text colour for the given index from a native colour value
    /// (`set_text_color_idx_native`).
    fn set_text_color_idx_native(&self, idx: u32, native: u32) -> bool {
        self.text_data().set_text_color_idx_native(self.as_igz_win_text(), idx, native)
    }
    /// Gets the native text colour for the given index (`get_text_color_idx_native`).
    fn get_text_color_idx_native(&self, idx: u32) -> Option<u32> {
        self.text_data().get_text_color_idx_native(self.as_igz_win_text(), idx)
    }
    /// Sets the text colour for the given index from a colour (`set_text_color_idx`).
    fn set_text_color_idx(&self, idx: u32, color: Color) -> bool {
        self.text_data().set_text_color_idx(self.as_igz_win_text(), idx, color)
    }
    /// Gets the text colour for the given index as a colour (`get_text_color_idx`).
    fn get_text_color_idx(&self, idx: u32) -> Option<Color> {
        self.text_data().get_text_color_idx(idx)
    }
    /// Clears the text colour for the given index (`clear_text_color_idx`).
    fn clear_text_color_idx(&self, idx: u32) -> bool {
        self.text_data().clear_text_color_idx(self.as_igz_win_text(), idx)
    }
    /// Sets whether the background is opaque (`set_background_opaque`).
    fn set_background_opaque(&self, on: bool) -> bool {
        self.text_data().set_background_opaque(self.as_igz_win_text(), on)
    }
    /// Reports whether the background is opaque (`is_background_opaque`).
    fn is_background_opaque(&self) -> bool {
        self.text_data().is_background_opaque(self.as_igz_win_text())
    }
    /// Sets the font (`set_font`).
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.text_data().set_font(self.as_igz_win_text(), font)
    }
    /// Sets the font style (`set_font_style`).
    fn set_font_style(&self, style: u32) -> bool {
        self.text_data().set_font_style(self.as_igz_win_text(), style)
    }
    /// Gets the font style (`get_font_style`), None for style 0.
    fn get_font_style(&self) -> Option<u32> {
        self.text_data().get_font_style()
    }
    /// Sets the alignment (`set_alignment`).
    fn set_alignment(&self, alignment: u32) -> bool {
        self.text_data().set_alignment(self.as_igz_win_text(), alignment)
    }
    /// Gets the alignment (`get_alignment`).
    fn get_alignment(&self) -> u32 {
        self.text_data().get_alignment()
    }
    /// Sets the horizontal and vertical gutters (`set_gutters`).
    fn set_gutters(&self, h: i8, v: i8) -> bool {
        self.text_data().set_gutters(self.as_igz_win_text(), h, v)
    }
    framework::delegate! { to self.text_data();
        /// Gets the horizontal and vertical gutters (`get_gutters`).
        fn get_gutters(&self) -> (i8, i8);
        /// Sets the text offsets (`set_text_offsets`).
        fn set_text_offsets(&self, x: i8, y: i8) -> bool;
        /// Gets the text offsets (`get_text_offsets`).
        fn get_text_offsets(&self) -> (i8, i8);
        /// Sets whether the outline is used, with its colour (`set_outline_use`).
        fn set_outline_use(&self, on: bool, color: u32);
        /// Gets whether the outline is used and its colour (`get_outline_use`).
        fn get_outline_use(&self) -> (bool, u32);
    }
}
framework::interface_id!(dyn WinTextInterface = IID_IGZWINTEXT);

/// Implements the two plumbing methods of [`WinTextInterface`] for a type whose
/// [`WinTextData`] is reachable through the given field path.
#[macro_export]
macro_rules! impl_text_plumbing {
    ($($field:ident).+) => {
        fn text_data(&self) -> &$crate::controls::text::WinTextData {
            &self.$($field).+
        }
        fn as_igz_win_text(&self) -> &dyn $crate::controls::text::WinTextInterface {
            self
        }
    };
}

// ---------------------------------------------------------------------------
// WinText data and behaviour
// ---------------------------------------------------------------------------

/// The text fields that follow the window part of the control.
pub struct WinTextData {
    /// The font, held as a counted reference.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The system font ID that setting the font style and initialising ask the window manager for
    /// (0 = 1754676300)
    font_style: Cell<u32>,
    /// Horizontal / vertical gutters.
    gutters: Cell<(i8, i8)>,
    /// Text offsets (stored and returned; nothing reads them).
    text_offsets: Cell<(i8, i8)>,
    /// The rectangle the caption is drawn in, window coordinates
    /// (`calc_text_pos`)
    text_rect: Cell<Rect>,
    /// Win text flags ([`text_flag`]).
    flags: Cell<u32>,
    /// Outline colour, passed to the outline drawing call unchanged.
    outline_color: Cell<u32>,
    /// Alignment index 0..8 ([`align`]).
    alignment: Cell<u32>,
    /// Text colours, packed 0xAARRGGBB as the native-to-packed conversion makes them;
    /// 0xDEADBEEF = not set
    text_colors: Cell<[u32; 2]>,
    /// Paragraph alignment used when drawing text (`PARAGRAPH_ALIGN`[alignment]).
    paragraph_align: Cell<i32>,
}

impl WinTextData {
    /// Sets the field defaults, then clears the `ACCEPT_FOCUS` bit (0x8000) with a direct byte write rather than the flag setter.
    pub fn new(win: &Window) -> WinTextData {
        win.set_flags_raw(win.flags() & !ACCEPT_FOCUS);
        WinTextData {
            font: RefCell::new(None),
            font_style: Cell::new(0),
            gutters: Cell::new(DEFAULT_GUTTERS),
            text_offsets: Cell::new((0, 0)),
            text_rect: Cell::new(DEFAULT_TEXT_RECT),
            flags: Cell::new(DEFAULT_WIN_TEXT_FLAGS),
            outline_color: Cell::new(0),
            alignment: Cell::new(0),
            text_colors: Cell::new([TEXT_COLOR_UNSET; 2]),
            paragraph_align: Cell::new(0),
        }
    }

    /// The font.
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    /// The font style word.
    pub fn font_style_raw(&self) -> u32 {
        self.font_style.get()
    }
    /// The text rect.
    pub fn text_rect(&self) -> Rect {
        self.text_rect.get()
    }
    /// The win text flag word.
    pub fn win_text_flags(&self) -> u32 {
        self.flags.get()
    }
    /// The two text colours as stored.
    pub fn text_colors(&self) -> [u32; 2] {
        self.text_colors.get()
    }
    /// The `DrawTextParagraph` alignment.
    pub fn paragraph_align(&self) -> i32 {
        self.paragraph_align.get()
    }

    /// Answers the `WinTextInterface` IID (556588063). Anything else defers to the base window's query.
    /// This is the IID table for the class's [`win_interface_ids!`](crate::win_interface_ids) list, used by derived classes whose query chains through here.
    pub fn query_interface(iid: u32) -> bool {
        <WinText as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// If already initialised, does nothing. Otherwise initialises the base window. If no font is set, takes the system font for the style (or for default id 1754676300 when the style is 0), falls back to the default id's system font if that is missing, and sets it even when it is null.
    pub fn init(&self, this: &dyn WinTextInterface) -> bool {
        if this.get_flag(INITIALIZED) {
            return true;
        }
        base::init(this.as_win());
        if self.font.borrow().is_some() {
            return true;
        }
        let Some(wcm) = services::wcm() else { return true };
        let style = self.font_style.get();
        let mut font = wcm.system_font(if style != 0 { style.cast_signed() } else { FONT_DEFAULT });
        if font.is_none() {
            font = wcm.system_font(FONT_DEFAULT);
        }
        this.set_font(font);
        true
    }

    /// If not initialised, does nothing. Otherwise releases and clears the font, then shuts down the base window.
    pub fn shutdown(&self, this: &dyn WinTextInterface) -> bool {
        if !this.get_flag(INITIALIZED) {
            return true;
        }
        let old = self.font.borrow_mut().take();
        drop(old);
        base::shutdown(this.as_win())
    }

    /// Drop: shuts down the window, then releases the font if shutdown left it set (for windows that were never initialised).
    pub fn destroy(&self, this: &dyn WinTextInterface) {
        self.shutdown(this);
        let old = self.font.borrow_mut().take();
        drop(old);
    }

    /// Key messages (5, 6) are handled by the base window. Other messages are only forwarded when `NOTIFY_PARENT` is set and a parent exists. Mouse messages (7..14) have the window's relative origin added to their coordinates; the 32-bit sum is stored zero-extended in the 64-bit field. The message then goes to the parent.
    /// The text window itself never handles non-key messages: it has no filters and no `On` handlers.
    pub fn do_message(&self, this: &dyn WinTextInterface, m: &mut Message) -> bool {
        if m.msg_type.wrapping_sub(msg::KEY_DOWN) <= 1 {
            return base::do_message(this.as_win(), m);
        }
        if !this.get_win_text_flag(text_flag::NOTIFY_PARENT) {
            return false;
        }
        let Some(parent) = this.win().parent() else { return false };
        if m.msg_type.wrapping_sub(msg::MOUSE_DOWN_L) <= 7 {
            let x = m.p1.trunc::<u32>();
            m.p1 = u64::from((this.get_l().cast_unsigned()).wrapping_add(x));
            let y = m.p2.trunc::<u32>();
            m.p2 = u64::from((this.get_t().cast_unsigned()).wrapping_add(y));
        }
        parent.do_message(m)
    }

    /// Key-down notification: sends message 5 with the key and flags to the notification target. Without a target, returns false because the send is rejected as invalid.
    pub fn on_key_down(&self, this: &dyn WinTextInterface, key: u32, flags: u32) -> bool {
        match this.win().notification_target() {
            Some(t) => this.send_msg5(&t, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// Key-up notification: sends message 6 with the key and flags to the notification target.
    pub fn on_key_up(&self, this: &dyn WinTextInterface, key: u32, flags: u32) -> bool {
        match this.win().notification_target() {
            Some(t) => this.send_msg5(&t, msg::KEY_UP, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// Returns whether the given flag bits are set.
    pub fn get_win_text_flag(&self, flag_bits: u32) -> bool {
        self.flags.get() & flag_bits != 0
    }

    /// Sets or clears a text flag. Setting the opaque flag (4) also sets window flag 0x20000 to !on and 0x40000 to the new 0x20000 value. The wrap flag (2) recalculates the text rect. Both then invalidate self and parents. Other values only change the flag word. Always returns true.
    pub fn set_win_text_flag(&self, this: &dyn WinTextInterface, text_flag: u32, on: bool) -> bool {
        if on {
            self.flags.set(self.flags.get() | text_flag);
        } else {
            self.flags.set(self.flags.get() & !text_flag);
        }
        if text_flag == text_flag::OPAQUE {
            this.set_flag(PRIVATE_BUFFER_TRANSPARENT, !on);
            let t = this.get_flag(PRIVATE_BUFFER_TRANSPARENT);
            this.set_flag(PRIVATE_BUFFER_ERASE, t);
        } else if text_flag == text_flag::WRAP {
            self.calc_text_pos(this);
        } else {
            return true;
        }
        this.invalidate_self_and_parents();
        true
    }

    /// Computes the text rect from the alignment. Does nothing without a caption or if the alignment is above 8.
    /// Top row (0, 3, 6): the full area inside the gutters. Middle row (1, 4, 7): the minimal text area, centred vertically with (H - minH) / 2 truncated. Bottom row (2, 5, 8): bottom-aligned above the vertical gutter.
    /// Horizontally the rect always spans the width inside the horizontal gutter, since the paragraph draw aligns within it.
    pub fn calc_text_pos(&self, this: &dyn WinTextInterface) {
        if this.win().caption_string().is_empty() {
            return;
        }
        let a = self.alignment.get();
        if a > 8 {
            return;
        }
        if (0x49u32 >> a) & 1 != 0 {
            // Read the area with `get_area` into `text_rect`, then rebase it.
            let r = this.get_area();
            let (gx, gy) = self.gutters.get();
            let (gx, gy) = (i32::from(gx), i32::from(gy));
            let right = r.right.wrapping_sub(gx).wrapping_sub(r.left);
            let bottom = r.bottom.wrapping_sub(gy).wrapping_sub(r.top);
            self.text_rect.set(Rect::new(gx, gy, right, bottom));
            return;
        }
        let mut min = Rect::default();

        let top: i32 = if (0x92u32 >> a) & 1 != 0 {
            self.get_min_text_area(this, &mut min, false, false);
            let h = this.get_h();
            h.wrapping_sub(min.bottom).wrapping_add(min.top) / 2
        } else {
            self.get_min_text_area(this, &mut min, false, false);
            let h = this.get_h();
            let gy = i32::from(self.gutters.get().1);
            h.wrapping_sub(min.bottom).wrapping_add(min.top).wrapping_sub(gy)
        };
        let left = i32::from(self.gutters.get().0);
        let w = this.get_w();
        let right = w.wrapping_sub(i32::from(self.gutters.get().0));
        let bottom = min.bottom.wrapping_add(top).wrapping_sub(min.top);
        self.text_rect.set(Rect::new(left, top, right, bottom));
    }

    /// Sets the fill colour from a native value, then invalidates self and parents.
    pub fn set_fill_color_native(&self, this: &dyn WinTextInterface, native: u32) {
        base::set_fill_color_native(this.as_win(), native);
        this.invalidate_self_and_parents();
    }

    /// Sets the foreground (index 0) text colour from a native value.
    pub fn set_text_color_native(&self, this: &dyn WinTextInterface, native: u32) -> bool {
        this.set_text_color_idx_native(color_idx::FOREGROUND, native)
    }

    /// Gets the foreground text colour as a native value.
    pub fn get_text_color_native(&self, this: &dyn WinTextInterface) -> Option<u32> {
        this.get_text_color_idx_native(color_idx::FOREGROUND)
    }

    /// Clears the foreground text colour back to the font's colour.
    pub fn clear_text_color(&self, this: &dyn WinTextInterface) -> bool {
        this.clear_text_color_idx(color_idx::FOREGROUND)
    }

    /// Sets the text colour for the given index from a native value, converted to packed RGB first.
    pub fn set_text_color_idx_native(&self, this: &dyn WinTextInterface, idx: u32, native: u32) -> bool {
        let packed = this.convert_native_to_packed_rgb(native);
        this.set_text_color_idx(idx, packed)
    }

    /// Stores the colour for index 0 or 1 (false for other indices). Then sets `FONT_COLORS` to whether both colours equal the font's own colours (false without a font), via the flag setter, and invalidates self and parents.
    pub fn set_text_color_idx(&self, this: &dyn WinTextInterface, idx: u32, color: Color) -> bool {
        let mut c = self.text_colors.get();
        match idx {
            0 => c[0] = color,
            1 => c[1] = color,
            _ => return false,
        }
        self.text_colors.set(c);
        let font = self.font.borrow().clone();
        let same = match font {
            None => false,
            Some(f) => {
                let c0 = self.text_colors.get()[0];
                if c0 == this.convert_native_to_packed_rgb(f.get_font_color()) {
                    let c1 = self.text_colors.get()[1];
                    let f = self.font.borrow().clone();
                    match f {
                        Some(f) => c1 == this.convert_native_to_packed_rgb(f.get_font_background_color()),
                        None => false,
                    }
                } else {
                    false
                }
            }
        };
        this.set_win_text_flag(text_flag::FONT_COLORS, same);
        this.invalidate_self_and_parents();
        true
    }

    /// Returns the colour for index 0 or 1 as a native value. Returns None for other indices or an unset colour.
    pub fn get_text_color_idx_native(&self, this: &dyn WinTextInterface, idx: u32) -> Option<u32> {
        if idx > 1 {
            return None;
        }
        let c = self.text_colors.get()[idx as usize];
        if c == TEXT_COLOR_UNSET {
            return None;
        }
        Some(this.convert_packed_rgb_to_native(c))
    }

    /// Returns the stored colour for index 0 or 1. Returns None for other indices or an unset colour.
    pub fn get_text_color_idx(&self, idx: u32) -> Option<Color> {
        if idx > 1 {
            return None;
        }
        let c = self.text_colors.get()[idx as usize];
        if c == TEXT_COLOR_UNSET { None } else { Some(c) }
    }

    /// Resets the colour for index 0 to the font's foreground colour, or index 1 to the font's background colour. Returns false for other indices.
    /// Without a font, returns false.
    pub fn clear_text_color_idx(&self, this: &dyn WinTextInterface, idx: u32) -> bool {
        let font = self.font.borrow().clone();
        match idx {
            0 => {
                let Some(f) = font else { return false };
                let c = f.get_font_color();
                this.set_text_color_idx_native(0, c)
            }
            1 => {
                let Some(f) = font else { return false };
                let c = f.get_font_background_color();
                this.set_text_color_idx_native(1, c)
            }
            _ => false,
        }
    }

    /// Sets whether the background is opaque (the opaque text flag).
    pub fn set_background_opaque(&self, this: &dyn WinTextInterface, on: bool) -> bool {
        this.set_win_text_flag(text_flag::OPAQUE, on)
    }

    /// Returns whether the background is opaque.
    pub fn is_background_opaque(&self, this: &dyn WinTextInterface) -> bool {
        this.get_win_text_flag(text_flag::OPAQUE)
    }

    /// Does nothing if the font is already current. Otherwise replaces the font, taking a reference to the new one and releasing the old. With a font, any unset colours take the font's colours. Both colours are then re-applied, which refreshes `FONT_COLORS`, recalculates the text position, and invalidates self and parents.
    pub fn set_font(&self, this: &dyn WinTextInterface, font: Option<Rc<dyn FontInterface>>) -> bool {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        let old = self.font.replace(font);
        drop(old);
        let cur = self.font.borrow().clone();
        if let Some(f) = cur {
            if self.text_colors.get()[0] == TEXT_COLOR_UNSET {
                let c = f.get_font_color();
                this.set_text_color_idx_native(0, c);
            }
            if self.text_colors.get()[1] == TEXT_COLOR_UNSET {
                let f = self.font.borrow().clone();
                if let Some(f) = f {
                    let c = f.get_font_background_color();
                    this.set_text_color_idx_native(1, c);
                }
            }
        }
        let c0 = self.text_colors.get()[0];
        this.set_text_color_idx(0, c0);
        let c1 = self.text_colors.get()[1];
        this.set_text_color_idx(1, c1);
        self.calc_text_pos(this);
        this.invalidate_self_and_parents();
        true
    }

    /// Stores the style. Once initialised, if the system font for that style exists (or the default id 1754676300 for style 0), it becomes the font. Always returns true.
    /// The window manager is used here without checking that it is present.
    pub fn set_font_style(&self, this: &dyn WinTextInterface, style: u32) -> bool {
        self.font_style.set(style);
        if !this.get_flag(INITIALIZED) {
            return true;
        }
        let Some(wcm) = services::wcm() else { return true };
        let s = self.font_style.get();
        let font = wcm.system_font(if s != 0 { s.cast_signed() } else { FONT_DEFAULT });
        if font.is_some() {
            this.set_font(font);
        }
        true
    }

    /// Returns the font style, or None when it is 0.
    pub fn get_font_style(&self) -> Option<u32> {
        match self.font_style.get() {
            0 => None,
            s => Some(s),
        }
    }

    /// Stores the gutters and recalculates the text rect. Does not invalidate.
    pub fn set_gutters(&self, this: &dyn WinTextInterface, h: i8, v: i8) -> bool {
        self.gutters.set((h, v));
        self.calc_text_pos(this);
        true
    }

    /// Returns the current gutters.
    pub fn get_gutters(&self) -> (i8, i8) {
        self.gutters.get()
    }

    /// Stores the text offsets. Nothing else reads them yet.
    pub fn set_text_offsets(&self, x: i8, y: i8) -> bool {
        self.text_offsets.set((x, y));
        true
    }

    /// Returns the text offsets.
    pub fn get_text_offsets(&self) -> (i8, i8) {
        self.text_offsets.get()
    }

    /// Turns the outline on or off and sets its colour. Does not invalidate.
    pub fn set_outline_use(&self, on: bool, color: u32) {
        let f = self.flags.get();
        self.flags.set(if on { f | text_flag::OUTLINE } else { f & !text_flag::OUTLINE });
        self.outline_color.set(color);
    }

    /// Returns the outline flag, read from bit 3 of the flag byte, together with the outline colour.
    pub fn get_outline_use(&self) -> (bool, u32) {
        ((self.flags.get().trunc::<u8>() >> 3) & 1 != 0, self.outline_color.get())
    }

    /// Sets the caption on the base window, then recalculates the text position and invalidates this window and its parents.
    pub fn set_caption(&self, this: &dyn WinTextInterface, caption: &str) {
        base::set_caption(this.as_win(), caption);
        self.calc_text_pos(this);
        this.invalidate_self_and_parents();
    }

    /// Negative extents are treated as 0. The old and new sizes are compared around the base area update, and the text position is recalculated only if the size changed.
    pub fn set_area(&self, this: &dyn WinTextInterface, l: i32, t: i32, r: i32, b: i32) {
        let nw = r.wrapping_sub(l);
        let nw = if nw < 0 { 0 } else { nw };
        let nh = b.wrapping_sub(t);
        let nh = if nh < 0 { 0 } else { nh };
        let ow = this.get_w();
        let oh = this.get_h();
        base::set_area(this.as_win(), l, t, r, b);
        if nw == ow && nh == oh {
            return;
        }
        self.calc_text_pos(this);
    }

    /// Paints in order:
    /// 1. Opaque: sets the draw context colour to the fill colour and fills the area being drawn to.
    /// 2. With a font and a caption: the text rect, offset by the draw-to area's origin (text offsets are not applied), is drawn as a paragraph with the caption, the paragraph alignment and colours 0 and 1 converted with `ConvertPackedRGBToNative`; with `FONT_COLORS` both colours are 0x8000000.
    /// 3. Outline: draws a width-1 outline rectangle around the draw-to area in the outline colour.
    ///    A missing draw context or buffer is skipped rather than dereferenced.
    pub fn on_paint(&self, this: &dyn WinTextInterface) -> bool {
        let w = this.win();
        if self.flags.get() & text_flag::OPAQUE != 0 {
            let dc = w.draw_context_ref();
            let color = this.get_fill_color_rgb();
            if let Some(dc) = dc {
                dc.set_color(color);
                dc.fill(&w.area_to_draw_to());
            }
        }
        let font = self.font.borrow().clone();
        if let Some(font) = font {
            let caption = w.caption_string();
            if !caption.is_empty() {
                let atd = w.area_to_draw_to();
                let tr = self.text_rect.get();
                let rect = Rect::new(
                    tr.left.wrapping_add(atd.left),
                    tr.top.wrapping_add(atd.top),
                    tr.right.wrapping_add(atd.left),
                    tr.bottom.wrapping_add(atd.top),
                );
                let buffer = w.buffer_to_draw_to_ref();
                let align = self.paragraph_align.get();
                let (c0, c1) = if self.flags.get() & text_flag::FONT_COLORS == 0 {
                    let colors = self.text_colors.get();
                    (this.convert_packed_rgb_to_native(colors[0]), this.convert_packed_rgb_to_native(colors[1]))
                } else {
                    (FONT_OWN_COLOR, FONT_OWN_COLOR)
                };
                // The caption's bytes go to paragraph drawing, with or without a buffer; the font rewrites the "2003 Electronic Arts" notice in them.
                let mut bytes = caption.clone().into_bytes();
                font.draw_text_paragraph_in_place(buffer.as_ref(), &rect, &mut bytes, align, c0, c1, None, None);
                if bytes != caption.as_bytes()
                    && let Ok(s) = String::from_utf8(bytes)
                {
                    crate::win::base::set_caption(this.as_win(), &s);
                }
            }
        }
        if self.flags.get() & text_flag::OUTLINE != 0
            && let Some(dc) = w.draw_context_ref()
        {
            draw_rectangle_outline(dc.as_ref(), &w.area_to_draw_to(), self.outline_color.get(), 1);
        }
        true
    }

    /// Only in Avenue (live play): [`WinTextData::on_paint`] is pure. Hashes everything it reads: the flags
    /// (opaque, own font colours, outline), the fill colour, the font, the caption, the text rectangle, the
    /// paragraph alignment, both text colours and the outline colour.
    pub fn paint_state(&self, this: &dyn WinTextInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        (self.flags.get(), self.paragraph_align.get(), self.text_colors.get(), self.outline_color.get()).hash(h);
        paint_hash::rect(&self.text_rect.get(), h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        this.get_fill_color_rgb().hash(h);
        this.win().caption_string().hash(h);
        true
    }

    /// Sizes the window to fit the text: the minimum text area for `a` and `b`, grown by twice the gutters, is applied with `SetSize`. Always returns true.
    pub fn fit_window_to_text(&self, this: &dyn WinTextInterface, a: bool, b: bool) -> bool {
        let mut r = Rect::default();
        self.get_min_text_area(this, &mut r, a, b);
        let (gx, gy) = self.gutters.get();
        r.right = r.right.wrapping_add((i32::from(gx)).wrapping_mul(2));
        r.bottom = r.bottom.wrapping_add((i32::from(gy)).wrapping_mul(2));
        this.set_size(r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        true
    }

    /// Computes the area the caption needs, returned in `r`.
    /// No font: (0, 0, 1, 1).
    /// No wrap: the font's text area for the caption.
    /// Wrap, `!a`: width is the window width minus twice the gutter (at least 1); height is the number of lines at that width times the character height.
    /// Wrap, `a`, `!b`: width is capped at 60 character heights and lines are counted at that cap; width is the cap when there is more than one line, otherwise the smaller of the cap and the caption's string width.
    /// Wrap, `a` and `b`: width is the widest '\n'-separated line (at least 1; each line after the first is measured from its '\n', which is included), or the whole caption's string width when there is no '\n'; height is the line count at that width times the character height.
    /// Search positions are truncated to 32 bits before being compared with the length.
    pub fn get_min_text_area(&self, this: &dyn WinTextInterface, r: &mut Rect, a: bool, b: bool) {
        let font = self.font.borrow().clone();
        let Some(font) = font else {
            *r = NO_FONT_TEXT_AREA;
            return;
        };
        let caption = this.win().caption_string();
        let s = caption.as_bytes();
        if self.flags.get() & text_flag::WRAP == 0 {
            font.text_area(s, r);
            return;
        }
        if !a {
            let w = this.get_w();
            let g2 = (i32::from(self.gutters.get().0)).wrapping_mul(2);
            let width = if w > g2 { w.wrapping_sub(g2) } else { 1 };
            let lines = font.calculate_number_of_lines(s, width.cast_unsigned()).cast_signed();
            let lh = font.char_height(&[]);
            *r = Rect::new(0, 0, width, lines.wrapping_mul(lh));
            return;
        }
        if !b {
            let lh = font.char_height(&[]);
            let cap = lh.wrapping_mul(AUTOFIT_WIDTH_IN_LINES);
            let lines = font.calculate_number_of_lines(s, cap.cast_unsigned()).cast_signed();
            let height = lh.wrapping_mul(lines);
            let sw = font.get_string_width(s);
            let mut width = if cap <= sw { cap } else { sw };
            if lines > 1 {
                width = cap;
            }
            *r = Rect::new(0, 0, width, height);
            return;
        }
        let size = s.len() as u64;
        let find_nl = |from: u64| -> u64 {
            if from >= size {
                return u64::MAX;
            }
            match s[from.wrap::<usize>()..].iter().position(|&c| c == b'\n') {
                Some(p) => from + p as u64,
                None => u64::MAX,
            }
        };
        let first = find_nl(0);

        let max_w: i32 = if (u64::from(first.trunc::<u32>())) >= size {
            font.get_string_width(s)
        } else {
            let mut widest: i32 = 1;
            let mut start: u32 = 0;
            let mut pos = first;
            while size > (u64::from(pos.trunc::<u32>())) {
                let p32 = pos.trunc::<u32>();
                let seg = &s[start as usize..start as usize + p32.wrapping_sub(start) as usize];
                let w = font.get_string_width(seg);
                if widest < w {
                    widest = w;
                }
                let next = find_nl(u64::from(p32.wrapping_add(1)));
                if (u64::from(next.trunc::<u32>())) < size {
                    start = p32;
                    pos = next;
                    continue;
                }
                let w = font.get_string_width(&s[p32 as usize..]);
                if widest < w {
                    widest = w;
                }
                start = p32;
                pos = next;
            }
            widest
        };
        let lines = font.calculate_number_of_lines(s, max_w.cast_unsigned()).cast_signed();
        let lh = font.char_height(&[]);
        *r = Rect::new(0, 0, max_w, lines.wrapping_mul(lh));
    }

    /// Sets the alignment. Returns true without change if it matches the current alignment, and false for values above 8. Otherwise stores the alignment and its paragraph alignment, recalculates the text position and invalidates this window and its parents.
    pub fn set_alignment(&self, this: &dyn WinTextInterface, alignment: u32) -> bool {
        if self.alignment.get() == alignment {
            return true;
        }
        if alignment > 8 {
            return false;
        }
        self.paragraph_align.set(PARAGRAPH_ALIGN[alignment as usize]);
        self.alignment.set(alignment);
        self.calc_text_pos(this);
        this.invalidate_self_and_parents();
        true
    }

    pub fn get_alignment(&self) -> u32 {
        self.alignment.get()
    }
}

/// DrawRectangleOutline(DrawContextInterface*, const IntRect&, color, thickness):
/// the shared port in `draw_support` (both ports were read from the machine
/// code independently and agreed).
pub use crate::draw_support::draw_rectangle_outline;
use framework::cast::*;

// ---------------------------------------------------------------------------
// The concrete class
// ---------------------------------------------------------------------------

/// WinText (CLSID 1426).
pub struct WinText {
    pub win: Window,
    pub text: WinTextData,
}

impl WinText {
    pub fn new() -> WinText {
        let win = Window::new();
        let text = WinTextData::new(&win);
        WinText { win, text }
    }
}

impl Default for WinText {
    fn default() -> Self {
        Self::new()
    }
}

/// `new WinText()`.
pub fn new_text() -> Rc<WinText> {
    win::finish_new(WinText::new())
}

impl WinInterface for WinText {
    // The interface lookup in its compare order (tools/sc4skel.py WinText --faces), then Window's.
    crate::win_interface_ids! { WinText { dyn WinTextInterface } }
    fn as_text_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinTextInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Text(self))
    }
    crate::impl_win_plumbing!(win);

    framework::delegate! { to self.text, hooks self;
        fn do_message(&self, m: &mut Message) -> bool;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32);
        fn set_caption(&self, caption: &str);
        fn on_paint(&self) -> bool;
        fn set_fill_color_native(&self, native: u32);
        fn on_key_down(&self, key: u32, flags: u32) -> bool;
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
    }

    /// Only in Avenue (live play): see [`WinTextData::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        self.text.paint_state(self, h)
    }
}

impl WinTextInterface for WinText {
    crate::impl_text_plumbing!(text);
}

impl Drop for WinText {
    /// `WinText::`~WinText (before Window's): Shutdown, font release.
    fn drop(&mut self) {
        let this: &WinText = self;
        this.text.destroy(this);
    }
}

// ---------------------------------------------------------------------------
// The interface lookup helpers
// ---------------------------------------------------------------------------

/// The interface lookup (556588063) as the interface: WinText or a derived class that declares the
/// face ([`win_interface_ids!`](crate::win_interface_ids)).
pub fn query_text(w: &dyn WinInterface) -> Option<Rc<dyn WinTextInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_text_win())
}

/// The concrete [`WinText`] behind a window, when the window is one.
pub fn as_text(w: &dyn WinInterface) -> Option<&WinText> {
    crate::win_class_as!(w, Text)
}

// ---------------------------------------------------------------------------
// COM registration
// ---------------------------------------------------------------------------

/// Creates a new text window object.
// The class factory table requires this `Option`-returning signature.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_text() -> Option<WinObject> {
    Some(WinObject::Win(new_text()))
}

/// Registers the text class under id 1426 with its creator, and maps the vocabulary key 556588063 to the text property interpreter.
pub fn register() {
    com::add_cls(CLSID_GZWIN_TEXT, create_text);
    script_props::register_interpreter(IID_IGZWINTEXT, interpret_properties);
}

// ---------------------------------------------------------------------------
// UI script properties
// ---------------------------------------------------------------------------

/// Sets the window parameter at key `a3 - 89932155` to a variant holding `id`.
pub fn set_gz_win_font_id(win: &dyn WinInterface, id: u32, param_offset: u32) {
    win.set_param(param_offset.wrapping_add(PARAM_SCRIPT_FONT), Some(crate::rz::variant(VariantValue::Uint32(id))));
}

/// SetWinFont(WinInterface*, const StringInterface& name, unsigned a3):
/// `win->SetParam(a3 - 89932155, new VariantValue(name))`.
pub fn set_gz_win_font_name(win: &dyn WinInterface, name: &str, param_offset: u32) {
    win.set_param(
        param_offset.wrapping_add(PARAM_SCRIPT_FONT),
        Some(crate::rz::variant(VariantValue::String(name.to_string()))),
    );
}

/// `GS()->ConvertRGBValueToNative(r`, g, b) (0 without a graphic system,
/// as the core's other GS conversions).
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Applies the text properties to `win`, which must support the text interface; `pre` selects the pass.
/// Pre pass: `notify`, `wrapped`, `opaque` (0 also sets window flag 0x20000), `font` (uint: sets font style and font id; string: sets font id only), `forecolor` / `bkgcolor` (sets the text colour at the index, converted to native), `gutters` (absent means gutters are set to 0, 0), `textoffsets`.
/// Post pass: `align` (`center` becomes 4; any other value is used as is).
/// Both passes: if `autofit` is present, sets the autofit parameter to true and fits the window to the text with both flags false; otherwise sets the autofit parameter to false.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(text) = query_text(win.as_win()) else { return };
    if pre {
        if let Some(v) = script_props::get_property_u32(params, prop::NOTIFY) {
            text.set_win_text_flag(text_flag::NOTIFY_PARENT, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, prop::WRAPPED) {
            text.set_win_text_flag(text_flag::WRAP, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, prop::OPAQUE) {
            text.set_win_text_flag(text_flag::OPAQUE, v != 0);
            if v == 0 {
                win.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
            }
        }
        if let Some(id) = script_props::get_property_u32(params, prop::FONT) {
            text.set_font_style(id);
            set_gz_win_font_id(win.as_win(), id, 0);
        } else if let Some(name) = script_props::get_property_string(params, prop::FONT) {
            set_gz_win_font_name(win.as_win(), name, 0);
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, prop::FORE_COLOR) {
            text.set_text_color_idx_native(color_idx::FOREGROUND, gs_native(r, g, b));
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, prop::BKG_COLOR) {
            text.set_text_color_idx_native(color_idx::BACKGROUND, gs_native(r, g, b));
        }
        match script_props::get_property_coords(params, prop::GUTTERS) {
            Some((x, y)) => text.set_gutters(x.trunc::<i8>(), y.trunc::<i8>()),
            None => text.set_gutters(0, 0),
        };
        if let Some((x, y)) = script_props::get_property_coords(params, prop::TEXT_OFFSETS) {
            text.set_text_offsets(x.trunc::<i8>(), y.trunc::<i8>());
        }
    } else if let Some(a) = script_props::get_property_u32(params, prop::ALIGN) {
        if a == prop::CENTER {
            text.set_alignment(align::CENTER);
        } else {
            text.set_alignment(a);
        }
    }
    if params.iter().any(|(id, _)| *id == prop::AUTOFIT) {
        win.set_param(PARAM_SCRIPT_AUTOFIT, Some(crate::rz::variant(VariantValue::Bool(true))));
        text.fit_window_to_text(false, false);
    } else {
        win.set_param(PARAM_SCRIPT_AUTOFIT, Some(crate::rz::variant(VariantValue::Bool(false))));
    }
}
