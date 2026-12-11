//! The message box behind the message-box factory (CLSID 1427, interface IID 1404).
//! A dialog with a title label, a centred, wrapped message label and one to three buttons whose IDs are the dialog result: a button activation (or Return / ESC / Alt+F4) posts EndModal(this, button ID), which ends the modal loop that runs the box. The box can be dragged around by its frame.
//! Fields: the message, style, title fill colour, default and cancel button IDs, title and message labels, an optional background bitmap (nothing sets it), and the frame outline colours.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::{self, WinObject};
use crate::controls::btn::{self, WinBtnInterface, btn_flag};
use crate::controls::dlg::{self, WinDlgInterface};
use crate::controls::text;
use crate::draw::BufferInterface;
use crate::draw_support;
use crate::flags::*;
use crate::ids;
use crate::message::{key_flags, msg, vk};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector: AddCls(1427, `CreateWinMsgBox`).
pub const CLSID_GZWINMSGBOX: u32 = ids::CLSID_GZWIN_MSG_BOX;
/// The interface lookup: the message-box interface ID (1404) returns the message-box interface; anything else defers to the dialog's the interface lookup.
pub const IID_IGZWINMSGBOX: u32 = ids::IID_IGZWINMSGBOX;
/// Init: SetID(-1449543850) (0xA999B756).
pub const ID_MSG_BOX: u32 = 0xA999_B756;

/// The button IDs (`create_and_add_button`; the dialog result).
pub mod button {
    /// "Abort" (0x53018146)
    pub const ABORT: u32 = 0x5301_8146;
    /// "Cancel" (0x53018147)
    pub const CANCEL: u32 = 0x5301_8147;
    /// "Ignore" (0x53018148)
    pub const IGNORE: u32 = 0x5301_8148;
    /// "No" (0x53018149)
    pub const NO: u32 = 0x5301_8149;
    /// "OK" (0x5301814A)
    pub const OK: u32 = 0x5301_814A;
    /// "Retry" (0x5301814B)
    pub const RETRY: u32 = 0x5301_814B;
    /// "Yes" (0x5301814C)
    pub const YES: u32 = 0x5301_814C;
}

/// The styles (`style`; Init reads its low 16 bits) and their buttons.
pub mod style {
    /// OK (default and cancel).
    pub const OK: u32 = 0;
    /// OK (default), Cancel.
    pub const OK_CANCEL: u32 = 1;
    /// Retry (default), Cancel.
    pub const RETRY_CANCEL: u32 = 2;
    /// Yes (default), No (cancel).
    pub const YES_NO: u32 = 3;
    /// Yes (default), No, Cancel.
    pub const YES_NO_CANCEL: u32 = 4;
    /// Abort (default), Retry, Ignore (cancel).
    pub const ABORT_RETRY_IGNORE: u32 = 5;
}

/// Init: the starting width and the width the buttons are centred in, per
/// style: 1..=3 → 208, 208; 4, 5 → 316, 316; 0 → 200, 100; others 200, 200.
pub fn base_widths(style: u32) -> (i32, i32) {
    match style.trunc::<u16>() {
        1..=3 => (208, 208),
        4 | 5 => (316, 316),
        0 => (200, 100),
        _ => (200, 200),
    }
}

/// Sets the title and window fill colour to RGB (124, 144, 255).
pub const FILL_RGB: (u8, u8, u8) = (124, 144, 255);
/// Init: `f1b8 = 0xFF808080FFFFFFFF`: the light and dark frame colours of
/// `Paint`'s `Draw3DRectangleOutline`.
pub const OUTLINE_LIGHT: u32 = 0xFFFF_FFFF;
pub const OUTLINE_DARK: u32 = 0xFF80_8080;
/// `create_and_add_button`: `MakeFillColor` of Abort / Cancel / No (192, 0, 0),
/// OK / Retry / Yes (0, 192, 0), Ignore (192, 192, 0).
pub const RED_RGB: (u8, u8, u8) = (192, 0, 0);
pub const GREEN_RGB: (u8, u8, u8) = (0, 192, 0);
pub const YELLOW_RGB: (u8, u8, u8) = (192, 192, 0);
/// `create_and_add_button`: SetW(100) after `FitSizeToContent`.
pub const BUTTON_WIDTH: i32 = 100;
/// `OnCommand`: a button activation (0x287259F6).
pub const NOTIFY_BUTTON_ACTIVATED: u32 = btn::NOTIFY_ACTIVATED;
/// `OnMouseDownL` / Up / Move: the window flag set while dragged.
pub const DRAGGING: u32 = FLAG_0X400;

/// The default caption of a button (`create_and_add_button`'s inlined short
/// strings, used when the WCM has no DefaultText(id)).
pub fn default_caption(id: u32) -> Option<&'static str> {
    Some(match id {
        button::ABORT => "Abort",
        button::CANCEL => "Cancel",
        button::IGNORE => "Ignore",
        button::NO => "No",
        button::OK => "OK",
        button::RETRY => "Retry",
        button::YES => "Yes",
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// WinMsgBox
// ---------------------------------------------------------------------------

/// The WinMsgBox object.
pub struct WinMsgBox {
    pub win: Window,
    /// The text shown in the box.
    message: RefCell<String>,
    style: Cell<u32>,
    /// Fill colour of the title, in native form.
    title_fill_color: Cell<u32>,
    /// Button used as the default.
    default_button: RefCell<Option<WinRef>>,
    /// The button used to cancel.
    cancel_button: RefCell<Option<WinRef>>,
    /// Label for the title, a text window.
    title_text: RefCell<Option<WinRef>>,
    /// The label for the message.
    message_text: RefCell<Option<WinRef>>,
    /// Bitmap: `Paint` tiles it when set; no method sets it.
    background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Frame colours (set by Init; the constructor leaves them uninitialised,
    /// 0 here).
    outline_colors: Cell<(u32, u32)>,
}

pub trait WinMsgBoxInterface: WinInterface {
    /// Returns the dialog as a window (`as_igz_win`).
    fn as_igz_win(&self) -> Option<WinRef>;
    /// Creates the dialog from the text, the caption and the style (`create_dlg`).
    fn create_dlg(&self, text: &str, caption: &str, style: u32) -> bool;
    /// Creates a dialog from only a text and a style (`create_dlg_text`).
    fn create_dlg_text(&self, text: &str, style: u32) -> bool;
    /// Destroys the dialog (`destroy_dlg`).
    fn destroy_dlg(&self) -> bool;
    /// Sets the title fill colour from a native value (`set_title_fill_color`).
    fn set_title_fill_color(&self, native: u32);
    /// Sets the title fill colour from red, green and blue values (`set_title_fill_color_rgb`).
    fn set_title_fill_color_rgb(&self, r: u8, g: u8, b: u8);
    /// Returns the default button (not `AddRef`'d), as `get_default_button`.
    fn get_default_button(&self) -> Option<WinRef>;
    /// Returns the cancel button (`get_cancel_button`).
    fn get_cancel_button(&self) -> Option<WinRef>;
    /// Returns the title text (`get_title_text`).
    fn get_title_text(&self) -> Option<WinRef>;
    /// Returns the message text (`get_message_text`).
    fn get_message_text(&self) -> Option<WinRef>;
}
framework::interface_id!(dyn WinMsgBoxInterface = IID_IGZWINMSGBOX);

impl WinMsgBox {
    /// Creates the box with an empty message, cleared pointer fields and the title fill colour (124, 144, 255).
    pub fn new() -> Rc<WinMsgBox> {
        let b = win::finish_new(WinMsgBox {
            win: Window::new(),
            message: RefCell::new(String::new()),
            style: Cell::new(0),
            title_fill_color: Cell::new(0),
            default_button: RefCell::new(None),
            cancel_button: RefCell::new(None),
            title_text: RefCell::new(None),
            message_text: RefCell::new(None),
            background: RefCell::new(None),
            outline_colors: Cell::new((0, 0)),
        });
        let (r, g, bl) = FILL_RGB;
        let c = win::base::make_fill_color(&*b, r, g, bl);
        b.title_fill_color.set(c);
        b
    }

    /// The message.
    pub fn message(&self) -> String {
        self.message.borrow().clone()
    }
    /// The style word.
    pub fn style(&self) -> u32 {
        self.style.get()
    }
    /// The title fill colour.
    pub fn title_fill_color(&self) -> u32 {
        self.title_fill_color.get()
    }
    /// The frame colours.
    pub fn outline_colors(&self) -> (u32, u32) {
        self.outline_colors.get()
    }

    /// Done when initialised.
    /// With a caption: a title label is created through the window manager, or as a plain text window without one. It gets an opaque background, the title fill, text flag 1, is added as a child (on failure the window is destroyed and false returned) and is fitted to its text. The box is at least its width plus 16 wide.
    /// The message label is made the same way from the message, with alignment 4, text flag 2 set and flag 4 cleared. The width then grows by 16 until the fitted message is less than half as high as the box is wide.
    /// Buttons sit at y = title height + message height + 24, starting at x = (width - group width) / 2 + 8: the first is the default button, the next ones 16 and then 8 pixels further right, and the last is the cancel button (one button serves both). The width covers them. Styles above 5 fail.
    /// The area is (0, 0, width + 8, button bottom + 8). The labels are 16 narrower than the box, at (8, 8) and below the title. Private buffer is enabled. Fails without a main window. The box is centred in it, filled with (124, 144, 255), given the frame colours and ID 0xA999B756, and returns the base window's init result.
    fn init_impl(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        let style = u32::from(self.style.get().trunc::<u16>());
        let wcm = services::wcm();
        let (mut width, group_w) = base_widths(style);
        let caption = self.get_caption();
        let mut title_w = 0;
        let mut title_win: Option<WinRef> = None;
        if !caption.is_empty() {
            // The title label is only stored when a window manager is present; otherwise the label from an earlier init is reused.
            if let Some(w) = wcm.as_ref() {
                *self.title_text.borrow_mut() = w.create_label(0, &caption);
            }
            if self.title_text.borrow().is_none() {
                let t = text::new_text();
                WinInterface::set_caption(&*t, &caption);
                *self.title_text.borrow_mut() = Some(t);
            }
            let tw = self.title_text.borrow().clone().expect("title label");
            if let Some(t) = text::query_text(&*tw) {
                t.set_background_opaque(true);
            }
            tw.set_fill_color_native(self.title_fill_color.get());
            if let Some(t) = text::query_text(&*tw) {
                t.set_win_text_flag(text::text_flag::NOTIFY_PARENT, true);
            }
            if !self.child_add(&tw) {
                if let Some(m) = self.get_window_manager() {
                    m.destroy_window(&tw);
                }
                return false;
            }
            if let Some(t) = text::query_text(&*tw) {
                t.fit_window_to_text(false, false);
            }
            title_w = tw.get_w() + 16;
            title_win = Some(tw);
        }
        if width < title_w {
            width = title_w;
        }
        let message = self.message.borrow().clone();
        if let Some(w) = wcm.as_ref() {
            *self.message_text.borrow_mut() = w.create_label(0, &message);
        }
        if self.message_text.borrow().is_none() {
            let t = text::new_text();
            WinInterface::set_caption(&*t, &message);
            *self.message_text.borrow_mut() = Some(t);
        }
        let mw = self.message_text.borrow().clone().expect("message label");
        if let Some(t) = text::query_text(&*mw) {
            t.set_alignment(text::align::CENTER);
            t.set_win_text_flag(text::text_flag::WRAP, true);
            t.set_win_text_flag(text::text_flag::OPAQUE, false);
        }
        if !self.child_add(&mw) {
            if let Some(m) = self.get_window_manager() {
                m.destroy_window(&mw);
            }
            return false;
        }
        loop {
            mw.set_w(width);
            if let Some(t) = text::query_text(&*mw) {
                t.fit_window_to_text(false, false);
            }
            if mw.get_h() * 2 < width {
                break;
            }
            width += 16;
        }
        let y = match title_win.as_ref() {
            Some(tw) if !self.get_caption().is_empty() => tw.get_h() + mw.get_h() + 24,
            _ => mw.get_h() + 24,
        };
        if style > 5 {
            return false;
        }
        let x0 = (width - group_w) / 2;
        let x = x0 + 8;
        let bottom: i32;
        // The last button: moved, the cancel button, the box covers it.
        let finish = |b: &WinRef, bx: i32, width: &mut i32| -> i32 {
            b.win_move_to(bx, y);
            *self.cancel_button.borrow_mut() = Some(b.clone());
            let bottom = b.get_h() + y;
            if *width < b.get_w() + bx {
                *width = b.get_w() + bx;
            }
            bottom
        };
        match style {
            style::OK => {
                let Some(b) = self.create_and_add_button(button::OK) else { return false };
                b.win_move_to(x, y);
                *self.default_button.borrow_mut() = Some(b.clone());
                *self.cancel_button.borrow_mut() = Some(b.clone());
                bottom = b.get_h() + y;
                if width < b.get_w() + x {
                    width = b.get_w() + x;
                }
            }
            style::OK_CANCEL | style::RETRY_CANCEL | style::YES_NO => {
                let (first, second) = match style {
                    style::OK_CANCEL => (button::OK, button::CANCEL),
                    style::RETRY_CANCEL => (button::RETRY, button::CANCEL),
                    _ => (button::YES, button::NO),
                };
                let Some(b) = self.create_and_add_button(first) else { return false };
                b.win_move_to(x, y);
                *self.default_button.borrow_mut() = Some(b.clone());
                let fw = b.get_w();
                let Some(c) = self.create_and_add_button(second) else { return false };
                bottom = finish(&c, x0 + fw + 16, &mut width);
            }
            _ => {
                let (first, mid, last) = if style == style::YES_NO_CANCEL {
                    (button::YES, button::NO, button::CANCEL)
                } else {
                    (button::ABORT, button::RETRY, button::IGNORE)
                };
                let Some(b) = self.create_and_add_button(first) else { return false };
                b.win_move_to(x, y);
                *self.default_button.borrow_mut() = Some(b.clone());
                let fw = b.get_w();
                let Some(m) = self.create_and_add_button(mid) else { return false };
                let mx = x0 + fw + 16;
                m.win_move_to(mx, y);
                let mwid = m.get_w();
                // The middle button's reference is released (it lives on as
                // a child).
                drop(m);
                let Some(c) = self.create_and_add_button(last) else { return false };
                bottom = finish(&c, mx + mwid + 8, &mut width);
            }
        }
        let width = width + 8;
        let bottom = bottom + 8;
        self.set_area(0, 0, width, bottom);
        if !self.get_caption().is_empty()
            && let Some(tw) = title_win.as_ref()
        {
            tw.set_w(self.get_w() - 16);
            tw.win_move_to(8, 8);
        }
        mw.set_w(self.get_w() - 16);
        match title_win.as_ref() {
            Some(tw) if !self.get_caption().is_empty() => mw.win_move_to(8, tw.get_b() + 8),
            _ => mw.win_move_to(8, 8),
        }
        self.private_buffer(true);
        let Some(main) = self.get_main_window() else { return false };
        let cx = (main.get_w() - self.get_w()) / 2;
        let cy = (main.get_h() - self.get_h()) / 2;
        self.win_move_to(cx, cy);
        let (r, g, b) = FILL_RGB;
        let c = self.make_fill_color(r, g, b);
        self.set_fill_color_native(c);
        self.outline_colors.set((OUTLINE_LIGHT, OUTLINE_DARK));
        self.set_id(ID_MSG_BOX);
        win::base::init(self)
    }

    /// Creates the button for `id`, filled red, green or yellow depending on the ID. Its caption is the window manager's default text for the ID when available. Uses the window manager's button factory when present, else a plain button with style 2 and the ID set. An ID that is not one of the seven destroys nothing and returns nothing.
    /// Otherwise the caption comes from the window manager text or the English default, the fill colour is applied, the button is fitted to its content with that flag cleared, its width is 100, and it is added as a child (on failure it is destroyed and nothing is returned).
    pub fn create_and_add_button(&self, id: u32) -> Option<WinRef> {
        let red = self.make_fill_color(RED_RGB.0, RED_RGB.1, RED_RGB.2);
        let green = self.make_fill_color(GREEN_RGB.0, GREEN_RGB.1, GREEN_RGB.2);
        let yellow = self.make_fill_color(YELLOW_RGB.0, YELLOW_RGB.1, YELLOW_RGB.2);
        let wcm = services::wcm();
        let wcm_text = wcm.as_ref().and_then(|w| w.default_text(id.cast_signed()));
        let created = wcm.as_ref().and_then(|w| w.create_button(id, "", None, None, 0));
        let b: WinRef = if let Some(b) = created {
            b
        } else {
            let nb = btn::WinBtn::new();
            WinBtnInterface::set_style(&*nb, btn::style::PUSH, None, None);
            nb.set_id(id);
            nb
        };
        let color = match id {
            button::ABORT | button::CANCEL | button::NO => red,
            button::IGNORE => yellow,
            button::OK | button::RETRY | button::YES => green,
            _ => {
                if let Some(m) = self.get_window_manager() {
                    m.destroy_window(&b);
                }
                return None;
            }
        };
        let caption = match wcm_text {
            Some(t) => t,
            None => default_caption(id).unwrap_or_default().to_string(),
        };
        b.set_caption(&caption);
        b.set_fill_color_native(color);
        if let Some(bi) = btn::as_btn(&*b) {
            bi.fit_size_to_content();
            bi.set_btn_flag(btn_flag::FIT_TO_CONTENT, false);
        }
        b.set_w(BUTTON_WIDTH);
        if !self.child_add(&b) {
            if let Some(m) = self.get_window_manager() {
                m.destroy_window(&b);
            }
            return None;
        }
        Some(b)
    }

    /// Releases the buttons and labels, clears flag 1, disables the private buffer and returns the base shutdown result. Does not check initialisation.
    fn shutdown_impl(&self) -> bool {
        for slot in [&self.default_button, &self.cancel_button, &self.title_text, &self.message_text] {
            let w = slot.borrow_mut().take();
            drop(w);
        }
        self.set_flag(VISIBLE, false);
        self.private_buffer(false);
        win::base::shutdown(self)
    }

    fn clear_refs(&self, with_title_color: bool) {
        if with_title_color {
            self.title_fill_color.set(0);
        }
        for slot in [&self.default_button, &self.cancel_button, &self.title_text, &self.message_text] {
            let w = slot.borrow_mut().take();
            drop(w);
        }
        let b = self.background.borrow_mut().take();
        drop(b);
    }
}

impl WinMsgBoxInterface for WinMsgBox {
    /// Returns this box as a window.
    fn as_igz_win(&self) -> Option<WinRef> {
        self.win.this()
    }
    /// Sets the message to text and the caption through the caption setter, and sets the style. Clears the button, label and bitmap references, releasing them rather than leaking them. Returns true.
    fn create_dlg(&self, text: &str, caption: &str, style: u32) -> bool {
        *self.message.borrow_mut() = text.to_string();
        self.set_caption(caption);
        self.style.set(style);
        self.clear_refs(false);
        true
    }
    /// Sets the message and style, and clears the 44 bytes of state starting at the title fill colour. Returns true.
    fn create_dlg_text(&self, text: &str, style: u32) -> bool {
        *self.message.borrow_mut() = text.to_string();
        self.style.set(style);
        self.clear_refs(true);
        true
    }
    /// Destroys the dialog by shutting it down.
    fn destroy_dlg(&self) -> bool {
        self.shutdown()
    }
    fn set_title_fill_color(&self, native: u32) {
        self.title_fill_color.set(native);
    }
    /// Sets the title fill colour from the given RGB components.
    fn set_title_fill_color_rgb(&self, r: u8, g: u8, b: u8) {
        let c = self.make_fill_color(r, g, b);
        self.title_fill_color.set(c);
    }
    fn get_default_button(&self) -> Option<WinRef> {
        self.default_button.borrow().clone()
    }
    fn get_cancel_button(&self) -> Option<WinRef> {
        self.cancel_button.borrow().clone()
    }
    fn get_title_text(&self) -> Option<WinRef> {
        self.title_text.borrow().clone()
    }
    fn get_message_text(&self) -> Option<WinRef> {
        self.message_text.borrow().clone()
    }
}

impl WinDlgInterface for WinMsgBox {}

impl WinInterface for WinMsgBox {
    // Interfaces are listed in query order: the message-box interface (1404) first, then the inherited window interfaces.
    crate::win_interface_ids! { WinMsgBox { dyn WinMsgBoxInterface, dyn crate::controls::dlg::WinDlgInterface } }
    fn as_dlg_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn crate::controls::dlg::WinDlgInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::MsgBox(self))
    }
    crate::impl_win_plumbing!(win);

    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Paints the box: tiles the background bitmap over the area if one is set, otherwise fills the area with the fill colour. Then draws a 3D outline in the light and dark frame colours. Returns true.
    fn on_paint(&self) -> bool {
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let area = self.win.area_to_draw_to();
        let bg = self.background.borrow().clone();
        if let Some(b) = bg {
            let src = b.get_buffer_area();
            dc.blt_tiled(&b, &src, &area, 0, 0);
        } else {
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&area);
        }
        let (light, dark) = self.outline_colors.get();
        draw_support::draw_3d_rectangle_outline(dc.as_ref(), &area, light, dark);
        true
    }
    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the tiled background, the fill
    /// colour and both frame colours (and the title fill colour, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        paint_hash::buffer(self.background.borrow().as_ref(), h);
        (self.outline_colors.get(), self.title_fill_color.get()).hash(h);
        self.get_fill_color_rgb().hash(h);
        true
    }
    /// Character input is consumed and returns true.
    fn on_character(&self, ch: i8) -> bool {
        dlg::on_character(self, ch)
    }
    /// Return activates the OK button; ESC or Alt+F4 activates Cancel. Returns true for every key.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let id = match key {
            vk::RETURN => button::OK,
            vk::F4 if flags & key_flags::ALT == 0 => return true,
            vk::F4 | vk::ESCAPE => button::CANCEL,
            _ => return true,
        };
        self.on_command(NOTIFY_BUTTON_ACTIVATED, u64::from(id));
        true
    }
    /// Key release events are consumed and return true.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        true
    }
    /// Records the mouse-down offset, starts dragging and captures the mouse. Returns true.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.win.set_mouse_down_offset(x, y);
        self.set_flag(DRAGGING, true);
        if let (Some(m), Some(me)) = (self.win.wm(), self.win.this()) {
            m.set_capture(Some(&me));
        }
        true
    }
    /// Returns false unless dragging. Otherwise releases mouse capture, stops dragging and returns true.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.get_flag(DRAGGING) {
            return false;
        }
        if let (Some(m), Some(me)) = (self.win.wm(), self.win.this()) {
            m.release_capture(Some(&me));
        }
        self.set_flag(DRAGGING, false);
        true
    }
    /// While dragging, moves the box by the mouse movement from the recorded down offset. Returns true.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.get_flag(DRAGGING) {
            let (ox, oy) = self.win.mouse_down_offset();
            self.win_offset(x.wrapping_sub(ox), y.wrapping_sub(oy));
        }
        true
    }
    /// A button activation posts an `EndModal` message to the window manager with the button ID and returns true. Otherwise returns false.
    fn on_command(&self, code: u32, p: u64) -> bool {
        if code != NOTIFY_BUTTON_ACTIVATED {
            return false;
        }
        if let Some(m) = self.get_window_manager() {
            m.win_msg_post(msg::END_MODAL, self.win.handle(), p);
        }
        true
    }
}

impl Drop for WinMsgBox {
    /// Shuts the box down, then releases the message string and the base dialog and window state.
    fn drop(&mut self) {
        self.shutdown_impl();
        win::base::shutdown(self);
    }
}

/// The concrete [`WinMsgBox`] behind a window, when the window is one.
pub fn as_msg_box(w: &dyn WinInterface) -> Option<&WinMsgBox> {
    crate::win_class_as!(w, MsgBox)
}

/// The WinMsgBoxInterface `MsgBox` holds: the window, reached through
/// The interface lookup (1404) for the two slots the manager calls.
struct MsgBoxRef(WinRef);

impl com::WinMsgBoxInterface for MsgBoxRef {
    fn as_win_ref(&self) -> Option<WinRef> {
        as_msg_box(&*self.0).and_then(WinMsgBoxInterface::as_igz_win)
    }
    /// `MsgBox`'s CreateDlg(p2, p3, style): p2 is the message, p3 the
    /// caption.
    fn create_dlg(&self, text: &str, caption: &str, style: u32) -> bool {
        match as_msg_box(&*self.0) {
            Some(m) => WinMsgBoxInterface::create_dlg(m, text, caption, style),
            None => false,
        }
    }
}

/// Gets the message-box class object (CLSID 1427, interface IID 1404), or creates a new box if there is none.
// Registered through `set_msg_box_factory`, whose function-pointer type returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn msg_box_factory() -> Option<Rc<dyn com::WinMsgBoxInterface>> {
    let w = com::get_class_object(CLSID_GZWINMSGBOX, IID_IGZWINMSGBOX).and_then(|o| o.as_win());
    let w: WinRef = match w {
        Some(w) => w,
        None => WinMsgBox::new(),
    };
    Some(Rc::new(MsgBoxRef(w)))
}

// Registered through `add_cls`, whose function-pointer type returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinMsgBox::new()))
}

/// WinCOMDirector: AddCls(1427, `CreateWinMsgBox`); `MsgBox`'s
/// factory; the WinDlgInterface cast.
pub fn register() {
    com::add_cls(CLSID_GZWINMSGBOX, create);
    com::set_msg_box_factory(Some(msg_box_factory));
}
