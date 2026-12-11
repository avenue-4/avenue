//! Push button, toggle button and radio/check box control.
//! Holds the button flags ([`btn_flag`]), caption position, size, style and paragraph alignment, gutters, font, six font colours (0x8000000 means unset), three sound IDs (down, up, activate), style, layout mode, frame-0 image rect, current frame x, image position, image strip, tip text, tip ID, tip placement type, tip offsets, three tip colours, a flash counter and a flash timer.
//! Paragraph alignment is set only by `SetCaptionStyle` and starts at 0. One string field is unused and not ported.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::ctrl_mgr::sys;
use crate::draw::{BufferInterface, FontInterface};
use crate::draw_support;
use crate::flags::*;
use crate::ids;
use crate::message::{Message, msg, vk};
use crate::rz::CallbackTimer;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::types::Color;
use crate::win::{self, WinInterface, WinRef, Window};

/// Answers the button interface ID (34832).
pub const IID_IGZWINBTN: u32 = ids::IID_IGZWINBTN;
/// Registers the button class under its class ID (585956423) so instances can be created by that ID.
pub const CLSID_GZWINBTN: u32 = ids::CLSID_GZWIN_BTN;

/// The button flag bits in `flags`.
pub mod btn_flag {
    /// On / checked (toggle state). `set_btn_flag` posts `NOTIFY_STATE`.
    pub const ON: u32 = 0x1;
    /// Activate on mouse down (unless `RIGHT_ACTIVATES`) instead of mouse up.
    pub const ACTIVATE_ON_DOWN: u32 = 0x2;
    /// Has a caption (`SetCaption` sets it for non-empty text); paints the label.
    pub const CAPTION: u32 = 0x4;
    /// `btn_paint_flat` paints nothing (no bevel, no hover outline).
    pub const NO_FRAME: u32 = 0x10;
    /// Init calls `FitSizeToContent`; with no caption the image is never edge
    /// blitted (ctor default).
    pub const FIT_TO_CONTENT: u32 = 0x20;
    /// Multi-line caption (`DrawTextParagraph`).
    pub const MULTILINE: u32 = 0x40;
    /// The label moves one pixel right/down while pressed (ctor default;
    /// SetStyle(4) clears it).
    pub const SHIFT_LABEL_PRESSED: u32 = 0x80;
    /// The button has a tip (`SetTipText`); `show_tip` needs it.
    pub const HAS_TIP: u32 = 0x100;
    /// Bit 0 of the tip info flags (ctor default).
    pub const TIP_FLAG_1: u32 = 0x200;
    /// Bit 1 of the tip info flags (ctor default).
    pub const TIP_FLAG_2: u32 = 0x400;
    /// The right button activates (toggle + `NOTIFY_ACTIVATED`) instead of
    /// `NOTIFY_RIGHT_CLICK`; the left button no longer activates on down.
    pub const RIGHT_ACTIVATES: u32 = 0x800;
    /// Pressed (mouse or space down). `set_btn_flag` posts `NOTIFY_PRESSED`.
    pub const PRESSED: u32 = 0x1000;
    /// Mouse over. `set_btn_flag` posts `NOTIFY_HOVER`.
    pub const HOVER: u32 = 0x2000;
    /// Space is down (key repeat guard).
    pub const SPACE_DOWN: u32 = 0x4000;
    /// `set_btn_flag` only repaints (`InvalidateSelfAndParents`) for it.
    pub const REPAINT: u32 = 0x100_0000;
    /// Starts the button with flags `0x6A0` set.
    pub const DEFAULT: u32 = FIT_TO_CONTENT | SHIFT_LABEL_PRESSED | TIP_FLAG_1 | TIP_FLAG_2;
}

/// Button styles (`SetStyle` / `GetStyle`).
pub mod style {
    /// Text only (layout mode 0).
    pub const TEXT: i32 = 1;
    /// Push button, 4-frame strip (disabled, normal, pressed, highlighted).
    pub const PUSH: i32 = 2;
    /// Toggle button, 4-frame strip (pressed frame while on).
    pub const TOGGLE: i32 = 3;
    /// Radio / check box, 8-frame strip beside the caption.
    pub const RADIO_CHECK: i32 = 4;
}

/// Caption styles (`SetCaptionStyle`) and the paragraph alignment each one stores in
/// `text_align` (`0x200000001 >> (style << 4)`, truncated to a short).
pub mod caption_style {
    pub const CENTER: i32 = 0;
    pub const LEFT: i32 = 1;
    pub const RIGHT: i32 = 2;
}

/// Font colour slots (`SetFontColor` index).
pub mod font_color {
    pub const NORMAL: i32 = 0;
    pub const NORMAL_BG: i32 = 1;
    pub const HIGHLIGHT: i32 = 2;
    pub const HIGHLIGHT_BG: i32 = 3;
    pub const DISABLED: i32 = 4;
    pub const DISABLED_BG: i32 = 5;
}

/// Sound IDs for the down, up and activate events.
pub mod sound {
    /// OnMouseDownL/R.
    pub const DOWN: i32 = 0;
    /// OnMouseUpL/R while pressed.
    pub const UP: i32 = 1;
    /// Activation (toggle) by the mouse.
    pub const ACTIVATE: i32 = 2;
}

/// "No colour" marker of the font colour slots (ctor: `memset_pattern16` of
/// 0x08000000 over the six slots).
pub const NO_COLOR: u32 = 0x0800_0000;
/// Starts with a light grey fill colour (0xFFC0C0C0).
pub const DEFAULT_FILL_COLOR: Color = 0xFFC0_C0C0;
/// Default tip colours: text 0, background 0xFFFFE0, border 0.
pub const DEFAULT_TIP_COLORS: [u32; 3] = [0, 0x00FF_FFE0, 0];

/// Notification codes: PostMsg(notificationTarget, 3, code, `GetID()`, value), received as
/// OnCommand(code, id).
/// `ButtonActivated`: value = state bit (flags & 1). (0x287259F6)
pub const NOTIFY_ACTIVATED: u32 = 678582774;
/// `ButtonRightClicked`: value 0. (0x287259F0)
pub const NOTIFY_RIGHT_CLICK: u32 = 678582768;
/// `set_btn_flag(ON)`: value = new state. (0x287259F7)
pub const NOTIFY_STATE: u32 = 678582775;
/// `set_btn_flag(PRESSED)`: value = pressed. (0x287259F8)
pub const NOTIFY_PRESSED: u32 = 678582776;
/// `set_btn_flag(HOVER)`: value = hover. (0x287259F9)
pub const NOTIFY_HOVER: u32 = 678582777;
/// Posts the flash message to the button's target; the button handles it in its message handler.
pub const MSG_FLASH: u32 = (-940824690i32).cast_unsigned();

/// `show_tip`: MessageSend({583012560 (0x22C010D0), &tTipInfo, 0, 0}).
pub const MSG_TIP_START: u32 = 583012560;
/// `hide_tip`: MessageSend({583012568 (0x22C010D8), tip ID, 0, 0}).
pub const MSG_TIP_HIDE: u32 = 583012568;
/// Tip placement flag: anchor at the placement offsets (window
/// coordinates converted to screen) instead of the button's screen area.
pub const TIP_PLACE_AT_OFFSETS: i32 = 0x1_0000;

/// Tip info passed to the tooltip manager, carried as `Rc<RefCell<TooltipInfo>>` in the message's `obj` field with p1 = 0.
/// The manager writes the tip ID back into `tip_id`. The anchor is the button's screen area, or a point from the placement offsets when placing at offsets. The three colour fields are packed RGB.
pub use crate::controls::tooltip::TooltipInfo;
use framework::cast::*;

/// The WinBtn object.
/// The plain-data scalar state of [`WinBtn`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct BtnState {
    flags: u32,
    /// Caption position in the window, as two shorts.
    text_pos: (i16, i16),
    /// Caption width and height, as two shorts.
    text_size: (i16, i16),
    /// Style of the caption.
    caption_style: i32,
    /// Paragraph alignment used when drawing the caption text.
    text_align: u16,
    /// Spacing on each side: left, top, right, bottom.
    gutters: [u8; 4],
    /// System font ID.
    font_style: u32,
    /// Colours used for the font.
    font_colors: [u32; 6],
    /// Sound IDs.
    sound_ids: [u32; 3],
    /// Visual style of the button.
    style: i32,
    /// Selects the case `on_layout` switches on: 0..=4.
    layout_mode: u32,
    /// Rectangle of frame 0 in the image strip.
    image_rect: Rect,
    /// The x of the frame to draw.
    image_frame_x: i32,
    /// Image position in the window.
    image_pos: (i32, i32),
    /// Tooltip ID.
    tip_id: u32,
    /// Tooltip placement type.
    tip_placement: i32,
    /// Tooltip placement offsets.
    tip_offsets: (i16, i16),
    /// Tooltip colours.
    tip_colors: [u32; 3],
    /// Flash counter.
    flash_count: i32,
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<BtnState>();
};

pub struct WinBtn {
    /// The `Window` part.
    pub win: Window,
    st: Cell<BtnState>,
    /// The font, held as a counted reference.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The image strip, held as a counted reference.
    image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Tooltip text.
    tip_text: RefCell<String>,
    /// Flash timer.
    flash_timer: CallbackTimer,
}

/// The `WinBtnInterface` interface, method by method.
/// The reference-counting methods are the `WinInterface` ones.
/// Methods that are also `Window` methods carry an `iface_` prefix; they run the same code as the
/// `WinInterface` methods.
pub trait WinBtnInterface {
    fn as_igz_win(&self) -> Option<WinRef>;
    fn get_btn_flag(&self, mask: u32) -> bool;
    fn set_btn_flag(&self, mask: u32, on: bool) -> bool;
    fn toggle_on(&self) -> bool;
    fn toggle_off(&self) -> bool;
    fn is_on(&self) -> bool;
    fn set_checked(&self, on: bool) -> bool;
    fn is_checked(&self) -> bool;
    fn get_style(&self) -> i32;
    fn set_style(&self, style: i32, image: Option<Rc<dyn BufferInterface>>, image_rect: Option<&Rect>) -> bool;
    fn set_button_style(&self, style: i32) -> bool;
    fn get_image_w(&self) -> i32;
    fn get_image_h(&self) -> i32;
    fn get_image_area(&self) -> Rect;
    fn set_buffer(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    /// The returned buffer is not reference-counted up, unlike the original game.
    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn set_font_style(&self, font_id: u32) -> bool;
    /// Returns None when the value is 0.
    fn get_font_style(&self) -> Option<u32>;
    fn set_font_color(&self, slot: i32, native: u32) -> bool;
    /// Returns None when the color is unset.
    fn get_font_color(&self, slot: i32) -> Option<u32>;
    fn set_font_color_rgb(&self, slot: i32, color: Color) -> bool;
    /// Returns None when the color is unset.
    fn get_font_color_rgb(&self, slot: i32) -> Option<Color>;
    fn clear_font_color(&self, slot: i32) -> bool;
    fn set_caption_style(&self, style: i32) -> bool;
    fn get_caption_style(&self) -> i32;
    fn set_gutters2(&self, h: u8, v: u8) -> bool;
    /// Returns (left, top).
    fn get_gutters2(&self) -> (i32, i32);
    fn set_gutters(&self, l: u8, t: u8, r: u8, b: u8) -> bool;
    fn get_gutters(&self) -> (i32, i32, i32, i32);
    fn fit_size_to_content(&self) -> bool;
    /// Returns (min w, min h, max w, max h).
    fn get_min_max_info(&self, out: &mut Rect) -> bool;
    fn set_tip_text(&self, text: &str) -> bool;
    fn get_tip_text(&self) -> String;
    fn clear_tip_text(&self) -> bool;
    fn set_tip_placement_type(&self, t: i32) -> bool;
    fn get_tip_placement_type(&self) -> i32;
    /// Stores the offsets as shorts.
    fn set_tip_placement_offsets(&self, x: i32, y: i32) -> bool;
    fn get_tip_placement_offsets(&self) -> (i32, i32);
    fn set_tip_color(&self, slot: i32, r: u8, g: u8, b: u8) -> bool;
    fn get_tip_color(&self, slot: i32) -> (u8, u8, u8);
    fn flash(&self, count: u32, period: u32) -> bool;
    fn set_sound_id(&self, slot: i32, id: u32) -> bool;
    fn get_sound_id(&self, slot: i32) -> u32;
    /// Sets the window ID.
    fn iface_set_id(&self, id: u32);
    /// Returns the window ID.
    fn iface_get_id(&self) -> u32;
    /// Sets the caption text.
    fn iface_set_caption(&self, caption: &str);
    /// Returns the caption text.
    fn iface_get_caption(&self) -> String;
}
framework::interface_id!(dyn WinBtnInterface = IID_IGZWINBTN);

fn same_rc<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

impl WinBtn {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut BtnState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Creates a button with default field values, clears flag `0x800`, and sets the light grey fill colour through the window interface.
    pub fn new() -> Rc<WinBtn> {
        let b = win::finish_new(WinBtn {
            win: Window::new(),
            st: Cell::new(BtnState {
                flags: btn_flag::DEFAULT,
                text_pos: (0, 0),
                text_size: (0, 0),
                caption_style: caption_style::CENTER,
                text_align: 0,
                gutters: [0; 4],
                font_style: 0,
                font_colors: [NO_COLOR; 6],
                sound_ids: [0; 3],
                style: 0,
                layout_mode: 0,
                image_rect: Rect::new(0, 0, 0, 0),
                image_frame_x: 0,
                image_pos: (0, 0),
                tip_id: 0,
                tip_placement: 0,
                tip_offsets: (0, 0),
                tip_colors: DEFAULT_TIP_COLORS,
                flash_count: 0,
            }),
            font: RefCell::new(None),
            image: RefCell::new(None),
            tip_text: RefCell::new(String::new()),
            flash_timer: CallbackTimer::new(),
        });
        b.set_flag(SORTABLE, false);
        b.set_fill_color(DEFAULT_FILL_COLOR);
        b
    }

    /// The `flags` word.
    pub fn btn_flags(&self) -> u32 {
        self.st.get().flags
    }
    /// The `layout_mode` layout mode.
    pub fn layout_mode(&self) -> u32 {
        self.st.get().layout_mode
    }
    /// The `image_frame_x` frame x.
    pub fn image_frame_x(&self) -> i32 {
        self.st.get().image_frame_x
    }
    /// The image position.
    pub fn image_pos(&self) -> (i32, i32) {
        self.st.get().image_pos
    }
    /// The caption position.
    pub fn text_pos(&self) -> (i16, i16) {
        self.st.get().text_pos
    }
    /// The caption size.
    pub fn text_size(&self) -> (i16, i16) {
        self.st.get().text_size
    }
    /// The `text_align` paragraph alignment.
    pub fn text_align(&self) -> u16 {
        self.st.get().text_align
    }
    /// The `tip_id` tip ID.
    pub fn tip_id(&self) -> u32 {
        self.st.get().tip_id
    }
    /// The flash counter, stored in `flash_count`.
    pub fn flash_count(&self) -> i32 {
        self.st.get().flash_count
    }
    /// Whether the flash timer runs.
    pub fn flash_timer_running(&self) -> bool {
        self.flash_timer.is_running()
    }
    /// The font, stored in `font`.
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }

    fn this_ref(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// Reports whether the init flag (`0x4000`) is set.
    fn get_init_flag(&self) -> bool {
        self.get_flag(INITIALIZED)
    }

    /// Asks the window manager to give this window mouse capture.
    fn set_capture(&self) {
        if let (Some(m), Some(me)) = (self.win.wm(), self.this_ref()) {
            m.set_capture(Some(&me));
        }
    }

    /// Asks the window manager to release capture from this window.
    fn release_capture(&self) {
        if let (Some(m), Some(me)) = (self.win.wm(), self.this_ref()) {
            m.release_capture(Some(&me));
        }
    }

    /// True if this window currently holds capture.
    fn am_capturing(&self) -> bool {
        match self.win.wm().and_then(|m| m.get_capture()) {
            Some(c) => c.win().handle() == self.win.handle(),
            None => false,
        }
    }

    fn flags_set(&self, v: u32) {
        self.upd(|state| state.flags = v);
    }

    /// Sets or clears button flags. Does nothing if the value is unchanged.
    /// Turning on `ON`, `PRESSED` or `HOVER` posts a notification with the new state and re-lays out. `CAPTION`, `FIT_TO_CONTENT` and `MULTILINE` re-lay out. `REPAINT` repaints.
    pub fn set_btn_flag_raw(&self, mask: u32, on: bool) -> bool {
        let old = self.st.get().flags;
        let new = if on { old | mask } else { !mask & old };
        if new == old {
            return true;
        }
        self.flags_set(new);
        let code = match mask {
            btn_flag::PRESSED => Some(NOTIFY_PRESSED),
            btn_flag::ON => Some(NOTIFY_STATE),
            btn_flag::HOVER => Some(NOTIFY_HOVER),
            btn_flag::CAPTION | btn_flag::FIT_TO_CONTENT | btn_flag::MULTILINE => None,
            btn_flag::REPAINT => {
                self.invalidate_self_and_parents();
                return true;
            }
            _ => return true,
        };
        if let Some(code) = code {
            let id = WinBtnInterface::iface_get_id(self);
            self.post_msg_to_notification_target(msg::COMMAND, u64::from(code), u64::from(id), u64::from(on));
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        true
    }

    /// Hides the tip by sending a hide message with the tip ID, if a message server exists.
    pub fn hide_tip(&self) -> bool {
        if let Some(ms) = services::ms() {
            let mut m = Message::new(MSG_TIP_HIDE, u64::from(self.st.get().tip_id), 0, 0);
            ms.message_send(&mut m);
        }
        true
    }

    /// Shows the tip if the button has `HAS_TIP` and non-empty tip text.
    /// The anchor is the button's screen area, or with `TIP_PLACE_AT_OFFSETS` the offsets converted to screen coordinates. Sends the start message and keeps the tip ID the manager writes back (0 without a message server).
    pub fn show_tip(&self) -> bool {
        let f = self.st.get().flags;
        if f & btn_flag::HAS_TIP == 0 {
            return false;
        }
        let text = self.tip_text.borrow().clone();
        if text.is_empty() {
            return false;
        }
        let place = self.st.get().tip_placement;
        let tip_flags = ((f & 0x600) >> 9) | place.cast_unsigned();
        let area = if place & TIP_PLACE_AT_OFFSETS == 0 {
            self.win.abs_area()
        } else {
            let (ox, oy) = self.st.get().tip_offsets;
            let (mut x, mut y) = (i32::from(ox), i32::from(oy));
            self.window_to_screen_coordinates(&mut x, &mut y);
            Rect::new(x, y, x, y)
        };
        let info = Rc::new(RefCell::new(TooltipInfo {
            version: 1,
            flags: tip_flags,
            text: Some(text),
            rect: area,
            text_color: self.st.get().tip_colors[0],
            background_color: self.st.get().tip_colors[1],
            border_color: self.st.get().tip_colors[2],
            tip_id: 0,
        }));
        if let Some(ms) = services::ms() {
            let mut m =
                Message::new(MSG_TIP_START, 0, 0, 0).with_payload(crate::message::WinPayload::TipInfo(info.clone()));
            ms.message_send(&mut m);
        }
        self.upd(|state| state.tip_id = info.borrow().tip_id);
        true
    }

    /// Plays the sound with this ID. Does nothing for ID 0 or when the sound service is unavailable.
    /// Otherwise creates a sound event for the ID and runs it.
    pub fn play_sound(&self, slot: i32) {
        let id = self.get_sound_id(slot);
        if id == 0 {
            return;
        }
        let Some(ss) = services::ss() else { return };
        if let Some(ev) = ss.event_create(services::SND_EVENT_CLASS_UI, services::IID_SND_EVENT, id, 0, 0, 0) {
            ss.do_event(&ev);
        }
    }

    /// Posts an activated notification with the button's ID and its on state (flag 1) to the notification target. Nothing overrides this.
    pub fn button_activated(&self) -> bool {
        let id = WinBtnInterface::iface_get_id(self);
        let state = self.st.get().flags & btn_flag::ON;
        self.post_msg_to_notification_target(
            msg::COMMAND,
            u64::from(NOTIFY_ACTIVATED),
            u64::from(id),
            u64::from(state),
        );
        true
    }

    /// Posts a right-click notification with the button's ID to the notification target. Nothing overrides this.
    pub fn button_right_clicked(&self) -> bool {
        let id = WinBtnInterface::iface_get_id(self);
        self.post_msg_to_notification_target(msg::COMMAND, u64::from(NOTIFY_RIGHT_CLICK), u64::from(id), 0);
        true
    }

    /// The toggle the mouse paths do: `play_sound(ACTIVATE)`,
    /// `set_btn_flag(ON`, !on), `ButtonActivated()`.
    fn activate_toggle(&self) {
        self.play_sound(sound::ACTIVATE);
        let off = self.st.get().flags & btn_flag::ON == 0;
        self.set_btn_flag_raw(btn_flag::ON, off);
        self.button_activated();
    }

    /// Lays out the button for the given width and height: repaints, updates the text size, then places the image frame, image and caption for the layout mode.
    /// Returns false for a layout mode above 4, or a caption style above 2 in modes 2 and 4.
    pub fn on_layout(&self, w: i32, h: i32) -> bool {
        self.invalidate_self_and_parents();
        self.update_text_size();
        let mode = self.st.get().layout_mode;
        if mode > 4 {
            return false;
        }
        let ir = self.st.get().image_rect;
        let img_w = ir.right.wrapping_sub(ir.left);
        let img_h = ir.bottom.wrapping_sub(ir.top);
        let flash = self.st.get().flash_count;
        let g = self.st.get().gutters;
        let (gl, gt, gr, gb) = (i32::from(g[0]), i32::from(g[1]), i32::from(g[2]), i32::from(g[3]));
        let half = |v: i32| v / 2;
        match mode {
            1 => {
                // 4-frame strip: 0 disabled, 1 normal, 2 pressed (or on for
                // toggles), 3 highlighted (hover or flash).
                self.upd(|state| state.image_frame_x = ir.left);
                let st = self.st.get().style;
                let enabled = self.get_flag(ENABLED);
                if enabled {
                    let f = self.st.get().flags;
                    let add = if flash & 1 != 0 {
                        img_w.wrapping_mul(3)
                    } else {
                        let pressed = if st == style::PUSH {
                            f & btn_flag::PRESSED != 0
                        } else {
                            f & (btn_flag::PRESSED | btn_flag::ON) != 0
                        };
                        if pressed {
                            img_w.wrapping_mul(2)
                        } else if f & btn_flag::HOVER != 0 {
                            img_w.wrapping_mul(3)
                        } else {
                            img_w
                        }
                    };
                    self.upd(|state| state.image_frame_x = self.st.get().image_frame_x.wrapping_add(add));
                }
                self.upd(|state| state.image_pos = (0, 0));
                if self.st.get().flags & btn_flag::CAPTION == 0 {
                    return true;
                }
                let r = Rect::new(gl, gt, w.wrapping_sub(gr), h.wrapping_sub(gb));
                self.update_text_pos(&r);
                true
            }
            4 => {
                // Unreachable through SetStyle (it only sets modes 0..=2).
                self.upd(|state| state.image_frame_x = ir.left);
                if self.get_flag(ENABLED) {
                    let f = self.st.get().flags;
                    let add = if f & btn_flag::PRESSED != 0 {
                        img_w.wrapping_mul(2)
                    } else if f & btn_flag::ON != 0 {
                        img_w.wrapping_mul(3)
                    } else {
                        img_w
                    };
                    self.upd(|state| state.image_frame_x = self.st.get().image_frame_x.wrapping_add(add));
                }
                self.layout_beside_image(w, h, img_w, img_h, gl, gt)
            }
            2 => {
                // 8-frame strip: 0/1 normal on/off, 2/3 highlighted on/off,
                // 4/5 pressed on/off, 6/7 disabled on/off.
                self.upd(|state| state.image_frame_x = ir.left);
                let enabled = self.get_flag(ENABLED);
                let f = self.st.get().flags;
                let on = f & btn_flag::ON != 0;
                let add = if !enabled {
                    (((f & 1) ^ 7).cast_signed()).wrapping_mul(img_w)
                } else if flash & 1 != 0 {
                    if on { img_w.wrapping_mul(2) } else { img_w.wrapping_mul(3) }
                } else if f & btn_flag::PRESSED != 0 {
                    if on { img_w.wrapping_mul(4) } else { img_w.wrapping_mul(5) }
                } else if f & btn_flag::HOVER != 0 {
                    if on { img_w.wrapping_mul(2) } else { img_w.wrapping_mul(3) }
                } else if on {
                    0
                } else {
                    img_w
                };
                self.upd(|state| state.image_frame_x = self.st.get().image_frame_x.wrapping_add(add));
                self.layout_beside_image(w, h, img_w, img_h, gl, gt)
            }
            3 | 0 => {
                if mode == 3 {
                    // Unreachable through SetStyle; falls into mode 0.
                    self.upd(|state| state.image_frame_x = ir.left);
                    if self.get_flag(ENABLED) {
                        let mut add = img_w;
                        if flash & 1 == 0 {
                            add = add.wrapping_shl((self.st.get().flags >> 12) & 1);
                        }
                        self.upd(|state| state.image_frame_x = self.st.get().image_frame_x.wrapping_add(add));
                    }
                    self.upd(|state| state.image_pos = (0, half(h.wrapping_sub(img_h))));
                }
                if self.st.get().flags & btn_flag::CAPTION == 0 {
                    return true;
                }
                let r = Rect::new(gl, gt, self.get_w().wrapping_sub(gr), self.get_h().wrapping_sub(gb));
                self.update_text_pos(&r);
                true
            }
            _ => false,
        }
    }

    /// Modes 2 and 4 of `on_layout`: the image left of the caption (caption
    /// style 0 or 2) or at the right edge (style 1), vertically centred.
    fn layout_beside_image(&self, w: i32, h: i32, img_w: i32, img_h: i32, gl: i32, gt: i32) -> bool {
        let cs = self.st.get().caption_style;
        let (tw, th) = self.st.get().text_size;
        let r = match cs {
            0 | 2 => {
                self.upd(|state| state.image_pos = (0, h.wrapping_sub(img_h) / 2));
                if self.st.get().flags & btn_flag::CAPTION == 0 {
                    return true;
                }
                let l = img_w.wrapping_add(gl);
                Rect::new(l, gt, (i32::from(tw)).wrapping_add(l), (i32::from(th)).wrapping_add(gt))
            }
            1 => {
                self.upd(|state| state.image_pos = (w.wrapping_sub(img_w), h.wrapping_sub(img_h) / 2));
                if self.st.get().flags & btn_flag::CAPTION == 0 {
                    return true;
                }
                Rect::new(gl, gt, (i32::from(tw)).wrapping_add(gl), (i32::from(th)).wrapping_add(gt))
            }
            _ => return false,
        };
        self.update_text_pos(&r);
        true
    }

    /// Places the caption inside `r` by caption style: centred, left or right horizontally, always centred vertically. Other styles place it at (0, 0).
    pub fn update_text_pos(&self, r: &Rect) {
        let (tw, th) = self.st.get().text_size;
        let x = match self.st.get().caption_style {
            0 => (r.right.wrapping_sub(r.left).wrapping_sub(i32::from(tw)) / 2).wrapping_add(r.left),
            2 => r.right.wrapping_sub(i32::from(tw)),
            1 => r.left,
            _ => {
                self.upd(|state| state.text_pos = (0, 0));
                return;
            }
        };
        // `shrl` (logical) in the binary; only the low 16 bits are kept.
        let dy = r.bottom.wrapping_sub(r.top).wrapping_sub(i32::from(th)).cast_unsigned();
        let y = (dy.wrapping_add(dy >> 31) >> 1).wrapping_add(r.top.cast_unsigned());
        self.upd(|state| state.text_pos = (x.trunc::<i16>(), (y.trunc::<u16>()).cast_signed()));
    }

    /// Assigns the font slot the way the inline AutoRefCount assignments
    /// of `update_text_size` do (only when the pointer changes).
    fn assign_font(&self, f: Option<Rc<dyn FontInterface>>) {
        let same = same_rc(self.font.borrow().as_ref(), f.as_ref());
        if !same {
            let old = std::mem::replace(&mut *self.font.borrow_mut(), f);
            drop(old);
        }
    }

    /// Updates the caption size. With no font set, picks one from the widget manager by font style, falling back to 1754676308, then 1754676300.
    /// Size is (0, 0) without a font or caption. One line uses the text area. Multiple lines use line count times character height. For more than one line, the width is computed from the lines using that height as the width argument, not the available width.
    pub fn update_text_size(&self) {
        if self.font.borrow().is_none()
            && let Some(wcm) = services::wcm()
        {
            let fs = self.st.get().font_style;
            if fs != 0 {
                let f = wcm.system_font(fs.cast_signed());
                self.assign_font(f);
            }
            if self.font.borrow().is_none() {
                let f = wcm.system_font(sys::FONT_BUTTON);
                self.assign_font(f);
            }
            if self.font.borrow().is_none() {
                let f = wcm.system_font(sys::FONT_DEFAULT);
                self.assign_font(f);
            }
        }
        let font = self.font.borrow().clone();
        let f = self.st.get().flags;
        let Some(font) = font.filter(|_| f & btn_flag::CAPTION != 0) else {
            // A 32-bit store over both shorts.
            self.upd(|state| state.text_size = (0, 0));
            return;
        };
        let caption = self.win.caption_string();
        let text = caption.as_bytes();
        if f & btn_flag::MULTILINE == 0 {
            let mut r = Rect::new(0, 0, 0, 0);
            font.text_area(text, &mut r);
            let size = (r.right.wrapping_sub(r.left).trunc::<i16>(), r.bottom.wrapping_sub(r.top).trunc::<i16>());
            self.upd(|state| state.text_size = size);
            return;
        }
        let st = self.st.get().style;
        let w = self.get_w();
        let g = self.st.get().gutters;
        let left = if st == style::RADIO_CHECK {
            let ir = self.st.get().image_rect;
            ir.right.wrapping_sub(ir.left).wrapping_add(i32::from(g[0]))
        } else {
            i32::from(g[0])
        };
        let avail = w.wrapping_sub(left).wrapping_sub(i32::from(g[2]));
        let lines = font.calculate_number_of_lines(text, avail.cast_unsigned());
        let line_h = font.char_height(&[]);
        let height = ((line_h.cast_unsigned()).wrapping_mul(lines).trunc::<u16>()).cast_signed();
        self.upd(|state| state.text_size = (self.st.get().text_size.0, height));
        let width = if lines == 1 {
            let mut r = Rect::new(0, 0, 0, 0);
            font.text_area(text, &mut r);
            r.right.wrapping_sub(r.left).trunc::<i16>()
        } else {
            (font.calculate_width_of_lines(text, i32::from(height).cast_unsigned()).trunc::<u16>()).cast_signed()
        };
        self.upd(|state| state.text_size = (width, height));
    }

    /// Paints the current frame of the image strip at the image position.
    /// If the window is narrower than one frame (unless it is `FIT_TO_CONTENT` with no caption, or style 4), the frame is drawn as a 3x3 grid stretched over the whole area.
    fn btn_paint_bmp(&self) -> bool {
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let Some(img) = self.image.borrow().clone() else { return true };
        let ir = self.st.get().image_rect;
        let img_w = ir.right.wrapping_sub(ir.left);
        let img_h = ir.bottom.wrapping_sub(ir.top);
        let fx = self.st.get().image_frame_x;
        let src = Rect::new(fx, ir.top, fx.wrapping_add(img_w), ir.bottom);
        let atd = WinInterface::get_area_to_draw_to(&self.win);
        let direct = self.st.get().flags & (btn_flag::CAPTION | btn_flag::FIT_TO_CONTENT) == btn_flag::FIT_TO_CONTENT
            || atd.right.wrapping_sub(atd.left) == img_w
            || self.st.get().style == style::RADIO_CHECK;
        if direct {
            let (px, py) = self.st.get().image_pos;
            let l = px.wrapping_add(atd.left);
            let t = py.wrapping_add(atd.top);
            let dst = Rect::new(l, t, l.wrapping_add(img_w), t.wrapping_add(img_h));
            dc.blt(&img, &src, &dst);
            return true;
        }
        let edge = Rect::new(fx, ir.top, (img_w / 3).wrapping_add(fx), (img_h / 3).wrapping_add(ir.top));
        draw_support::draw_blt_edge(dc.as_ref(), &img, &edge, &atd, true);
        true
    }

    /// Paints a flat button. Draws nothing with `NO_FRAME`.
    /// Otherwise draws a raised rectangle in the fill colour, sunken while pressed or, for styles 3 and 4, while on. While hovered, draws a white outline one pixel inside.
    fn btn_paint_flat(&self) -> bool {
        let f = self.st.get().flags;
        if f & btn_flag::NO_FRAME != 0 {
            return false;
        }
        let st = self.st.get().style;
        let raised = if (st.wrapping_sub(3).cast_unsigned()) < 2 {
            if f & btn_flag::PRESSED != 0 { false } else { f & btn_flag::ON == 0 }
        } else if st == style::PUSH {
            f & btn_flag::PRESSED == 0
        } else {
            true
        };
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let atd = WinInterface::get_area_to_draw_to(&self.win);
        let color = self.get_fill_color_rgb();
        draw_support::draw_raised_rect(dc.as_ref(), &atd, color, raised, true);
        if self.st.get().flags & btn_flag::HOVER == 0 {
            return true;
        }
        let r = Rect::new(
            atd.left.wrapping_add(1),
            atd.top.wrapping_add(1),
            atd.right.wrapping_sub(1),
            atd.bottom.wrapping_sub(1),
        );
        draw_support::draw_rectangle_outline(dc.as_ref(), &r, 0xFFFF_FFFF, 1);
        true
    }

    /// Paints the caption with a font, using the disabled, highlight or normal colour, at the caption position. With `SHIFT_LABEL_PRESSED` it moves one pixel down and right while pressed.
    /// A single line draws one line. Multiline draws a paragraph whose top is clamped to the area. Both are clipped to the drawing area.
    fn btn_paint_label(&self) {
        let f = self.st.get().flags;
        if f & btn_flag::CAPTION == 0 {
            return;
        }
        let Some(font) = self.font.borrow().clone() else { return };
        let colors = self.st.get().font_colors;
        let (fg, bg) = if !self.get_flag(ENABLED) {
            (colors[4], colors[5])
        } else if self.st.get().flags & btn_flag::HOVER != 0 {
            (colors[2], colors[3])
        } else {
            (colors[0], colors[1])
        };
        let f = self.st.get().flags;
        let shift = if (f.trunc::<u8>().cast_signed()) < 0 { ((f >> 12) & 1).cast_signed() } else { 0 };
        let atd = WinInterface::get_area_to_draw_to(&self.win);
        let Some(target) = self.win.buffer_to_draw_to_ref() else { return };
        let (tx, ty) = self.st.get().text_pos;
        let caption = self.win.caption_string();
        let x = (i32::from(tx)).wrapping_add(atd.left.wrapping_add(shift));
        let y = (i32::from(ty)).wrapping_add(shift.wrapping_add(atd.top));
        if f & btn_flag::MULTILINE == 0 {
            font.draw_text_line(&target, x, y, caption.as_bytes(), fg, bg, Some(&atd), None);
        } else {
            let (tw, th) = self.st.get().text_size;
            let mut r = Rect::new(x, y, (i32::from(tw)).wrapping_add(x), (i32::from(th)).wrapping_add(y));
            if y < atd.top {
                r.top = atd.top;
            }
            font.draw_text_paragraph(
                &target,
                &r,
                caption.as_bytes(),
                i32::from(self.st.get().text_align),
                fg,
                bg,
                Some(&atd),
                None,
            );
        }
    }
}

impl WinBtnInterface for WinBtn {
    /// Returns the window part of this button.
    fn as_igz_win(&self) -> Option<WinRef> {
        self.this_ref()
    }

    /// Returns whether the flag mask is set.
    fn get_btn_flag(&self, mask: u32) -> bool {
        self.st.get().flags & mask != 0
    }

    /// Sets or clears the flag mask and returns true.
    fn set_btn_flag(&self, mask: u32, on: bool) -> bool {
        self.set_btn_flag_raw(mask, on);
        true
    }

    /// Turns the `ON` flag on.
    fn toggle_on(&self) -> bool {
        self.set_btn_flag_raw(btn_flag::ON, true);
        true
    }

    /// Turns the `ON` flag off.
    fn toggle_off(&self) -> bool {
        self.set_btn_flag_raw(btn_flag::ON, false);
        true
    }

    /// True if the `ON` flag is set.
    fn is_on(&self) -> bool {
        self.st.get().flags & btn_flag::ON != 0
    }

    /// Sets the `ON` flag to the given state.
    fn set_checked(&self, on: bool) -> bool {
        self.set_btn_flag_raw(btn_flag::ON, on);
        true
    }

    /// True if the button is checked (`ON` flag).
    fn is_checked(&self) -> bool {
        self.st.get().flags & btn_flag::ON != 0
    }

    /// Returns the style.
    fn get_style(&self) -> i32 {
        self.st.get().style
    }

    /// Sets the style and its image. Returns false for style 0.
    /// Style 1 uses layout mode 0 and returns true, leaving the image alone. Styles 2 and 3 use mode 1 (four frames). Style 4 uses mode 2 (eight frames) and clears `SHIFT_LABEL_PRESSED`. Other styles return false but are still stored.
    /// Holds a reference to the image. Frame 0's rect comes from the given rect, with width divided by the frame count, or else from the full image width divided by the frame count, with the image height. With neither, uses mode 0 and returns false.
    /// Returns the result of `on_layout` at the current size.
    fn set_style(&self, st: i32, image: Option<Rc<dyn BufferInterface>>, image_rect: Option<&Rect>) -> bool {
        if st == 0 {
            return false;
        }
        self.upd(|state| state.style = st);
        let frames: i32 = if (st.wrapping_sub(2).cast_unsigned()) < 2 {
            self.upd(|state| state.layout_mode = 1);
            4
        } else if st == style::RADIO_CHECK {
            self.upd(|state| state.layout_mode = 2);
            self.set_btn_flag(btn_flag::SHIFT_LABEL_PRESSED, false);
            8
        } else if st == style::TEXT {
            self.upd(|state| state.layout_mode = 0);
            return true;
        } else {
            return false;
        };
        let same = same_rc(self.image.borrow().as_ref(), image.as_ref());
        if !same {
            let old = std::mem::replace(&mut *self.image.borrow_mut(), image.clone());
            drop(old);
        }
        match (image_rect, image.as_ref()) {
            (Some(r), _) => {
                let right = r.right.wrapping_sub(r.left).wrapping_div(frames).wrapping_add(r.left);
                let bottom = r.top.wrapping_add(r.bottom).wrapping_sub(r.top);
                self.upd(|state| state.image_rect = Rect::new(r.left, r.top, right, bottom));
            }
            (None, Some(img)) => {
                let right = (img.width() / frames.cast_unsigned()).cast_signed();
                let bottom = img.height().cast_signed();
                self.upd(|state| state.image_rect = Rect::new(0, 0, right, bottom));
            }
            (None, None) => {
                self.upd(|state| state.layout_mode = 0);
                return false;
            }
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h)
    }

    /// Rebuilds the whole strip rect from frame 0 using `r = (r - l) * frames(current style) + l`, where frames is 4 for styles 2 and 3, 8 for style 4, and 1 otherwise.
    /// Then applies the style with the current image and this rect, and invalidates self and parents.
    fn set_button_style(&self, st: i32) -> bool {
        let mut r = self.st.get().image_rect;
        let idx = self.st.get().style.wrapping_sub(2);
        let mult = if (idx.cast_unsigned()) <= 2 { [4, 4, 8][idx.wrap::<usize>()] } else { 1 };
        r.right = r.right.wrapping_sub(r.left).wrapping_mul(mult).wrapping_add(r.left);
        let img = self.image.borrow().clone();
        self.set_style(st, img, Some(&r));
        self.invalidate_self_and_parents();
        true
    }

    /// Frame width.
    fn get_image_w(&self) -> i32 {
        let r = self.st.get().image_rect;
        r.right.wrapping_sub(r.left)
    }

    fn get_image_h(&self) -> i32 {
        let r = self.st.get().image_rect;
        r.bottom.wrapping_sub(r.top)
    }

    /// The frame-0 rect.
    fn get_image_area(&self) -> Rect {
        self.st.get().image_rect
    }

    /// Applies the style with the given image and no rect, then invalidates self and parents.
    fn set_buffer(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        self.set_style(self.st.get().style, image, None);
        self.invalidate_self_and_parents();
        true
    }

    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.image.borrow().clone()
    }

    /// Does nothing if the font is unchanged. Otherwise installs the new font and fills every unset colour slot: even slots take the font's colour, odd slots take its background colour.
    /// Then re-lays out using the current width and height.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        if same_rc(self.font.borrow().as_ref(), font.as_ref()) {
            return true;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        let font = self.font.borrow().clone();
        if let Some(font) = font {
            let fg = font.get_font_color();
            let bg = font.get_font_background_color();
            let mut c = self.st.get().font_colors;
            for (i, slot) in c.iter_mut().enumerate() {
                if *slot == NO_COLOR {
                    *slot = if i % 2 == 0 { fg } else { bg };
                }
            }
            self.upd(|state| state.font_colors = c);
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        true
    }

    /// Stores the font ID. When initialised or when a font is set, applies the system font for that ID, or for `1754676300` if the ID is 0.
    /// If no manager is available, the font is cleared.
    fn set_font_style(&self, font_id: u32) -> bool {
        self.upd(|state| state.font_style = font_id);
        if !self.get_init_flag() && self.font.borrow().is_none() {
            return true;
        }
        let id = if font_id != 0 { font_id.cast_signed() } else { sys::FONT_DEFAULT };
        let f = services::wcm().and_then(|w| w.system_font(id));
        self.set_font(f);
        true
    }

    /// Returns nothing when the stored ID is 0.
    fn get_font_style(&self) -> Option<u32> {
        let v = self.st.get().font_style;
        (v != 0).then_some(v)
    }

    /// Sets the colour for a font slot and repaints if it changed. Slots outside 0..=5 are ignored.
    fn set_font_color(&self, slot: i32, native: u32) -> bool {
        let Ok(i) = usize::try_from(slot) else { return true };
        let mut c = self.st.get().font_colors;
        let Some(v) = c.get_mut(i) else { return true };
        if *v == native {
            return true;
        }
        *v = native;
        self.upd(|state| state.font_colors = c);
        self.invalidate_self_and_parents();
        true
    }

    /// Returns the colour for a slot, or nothing if it is unset.
    fn get_font_color(&self, slot: i32) -> Option<u32> {
        let v = *self.st.get().font_colors.get(usize::try_from(slot).ok()?)?;
        (v != NO_COLOR).then_some(v)
    }

    /// Converts the packed RGB colour to native format, then sets it as above (repainting if it changed).
    fn set_font_color_rgb(&self, slot: i32, color: Color) -> bool {
        let native = self.convert_packed_rgb_to_native(color);
        let Ok(i) = usize::try_from(slot) else { return true };
        let mut c = self.st.get().font_colors;
        let Some(v) = c.get_mut(i) else { return true };
        if *v == native {
            return true;
        }
        *v = native;
        self.upd(|state| state.font_colors = c);
        self.invalidate_self_and_parents();
        true
    }

    /// Returns the slot's colour converted to packed RGB, or nothing if it is unset.
    fn get_font_color_rgb(&self, slot: i32) -> Option<Color> {
        let v = *self.st.get().font_colors.get(usize::try_from(slot).ok()?)?;
        if v == NO_COLOR {
            return None;
        }
        Some(self.convert_native_to_packed_rgb(v))
    }

    /// Clears a slot by setting it to the sentinel value `0x8000000`.
    fn clear_font_color(&self, slot: i32) -> bool {
        self.set_font_color(slot, NO_COLOR);
        true
    }

    /// Stores the caption style. For styles 0..=2 the paragraph alignment is set to 1, 0 and 2 respectively.
    /// Then re-lays out using the current width and height.
    fn set_caption_style(&self, cs: i32) -> bool {
        self.upd(|state| state.caption_style = cs);
        if (cs.cast_unsigned()) <= 2 {
            let shift = u32::from((cs.trunc::<u8>()) << 4);
            self.upd(|state| state.text_align = (0x2_0000_0001u64 >> shift).trunc::<u16>());
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        true
    }

    fn get_caption_style(&self) -> i32 {
        self.st.get().caption_style
    }

    /// Sets horizontal and vertical gutters, using the horizontal value for left and right and the vertical value for top and bottom.
    fn set_gutters2(&self, h: u8, v: u8) -> bool {
        self.set_gutters(h, v, h, v)
    }

    /// Returns the left and top gutters.
    fn get_gutters2(&self) -> (i32, i32) {
        let g = self.st.get().gutters;
        (i32::from(g[0]), i32::from(g[1]))
    }

    /// Sets all four gutters, then re-lays out using the current width and height.
    fn set_gutters(&self, l: u8, t: u8, r: u8, b: u8) -> bool {
        self.upd(|state| state.gutters = [l, t, r, b]);
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        true
    }

    /// Returns the four gutters.
    fn get_gutters(&self) -> (i32, i32, i32, i32) {
        let g = self.st.get().gutters;
        (i32::from(g[0]), i32::from(g[1]), i32::from(g[2]), i32::from(g[3]))
    }

    /// Queries the min/max size. If the minimum is not (0, 0), resizes the window to the minimum width and height.
    fn fit_size_to_content(&self) -> bool {
        let mut r = Rect::new(0, 0, 0, 0);
        if !self.get_min_max_info(&mut r) {
            return false;
        }
        if r.left | r.top == 0 {
            return true;
        }
        self.set_size(r.left, r.top);
        true
    }

    /// Returns min width, min height, max width and max height for the current style. An unbounded maximum is `0x7FFFFFFF`.
    fn get_min_max_info(&self, out: &mut Rect) -> bool {
        const MAX: i32 = 0x7FFF_FFFF;
        let st = self.st.get().style;
        let ir = self.st.get().image_rect;
        let img_w = ir.right.wrapping_sub(ir.left);
        let img_h = ir.bottom.wrapping_sub(ir.top);
        let (tw, th) = self.st.get().text_size;
        let (tw, th) = (i32::from(tw), i32::from(th));
        let g = self.st.get().gutters;
        let gutters_h = i32::from(g[0]) + i32::from(g[2]);
        let content_w = gutters_h.wrapping_add(tw);
        let content_h = th.wrapping_add(i32::from(g[1])).wrapping_add(i32::from(g[3]));
        let f = self.st.get().flags;
        let atd = WinInterface::get_area_to_draw_to(&self.win);
        if (st.wrapping_sub(2).cast_unsigned()) < 2 {
            if f & btn_flag::CAPTION == 0 {
                out.left = img_w;
                out.top = img_h;
            } else {
                if f & btn_flag::MULTILINE != 0 {
                    out.left = atd.right.wrapping_sub(atd.left);
                } else {
                    out.left = content_w;
                    if content_w < img_w {
                        out.left = img_w;
                    }
                }
                out.top = content_h;
                if content_h < img_h {
                    out.top = img_h;
                }
            }
            out.right = MAX;
            out.bottom = MAX;
            return true;
        }
        if st == style::RADIO_CHECK {
            if f & btn_flag::CAPTION != 0 {
                out.left = img_w.wrapping_add(tw).wrapping_add(gutters_h);
                let h = if img_h < content_h { content_h } else { img_h };
                out.top = h;
                out.right = MAX;
                out.bottom = if h <= 0 { MAX } else { h };
                return true;
            }
            out.left = img_w;
            out.top = img_h;
            out.right = if img_w <= 0 { MAX } else { img_w };
            out.bottom = if img_h <= 0 { MAX } else { img_h };
            return true;
        }
        if st == style::TEXT {
            out.left = content_w;
            out.top = content_h;
            out.right = MAX;
            out.bottom = MAX;
            return true;
        }
        let (min_w, min_h);
        if self.image.borrow().is_some() {
            out.left = img_w;
            out.top = img_h;
            let mut w = img_w;
            let mut h = img_h;
            if f & btn_flag::CAPTION != 0 {
                if img_w < tw {
                    out.left = tw;
                    w = tw;
                }
                if img_h < th {
                    out.top = th;
                    h = th;
                }
            }
            min_w = w;
            min_h = h;
        } else if f & btn_flag::CAPTION != 0 {
            out.left = tw;
            out.top = th;
            min_w = tw;
            min_h = th;
        } else {
            min_w = atd.right.wrapping_sub(atd.left);
            min_h = atd.bottom.wrapping_sub(atd.top);
            out.left = min_w;
            out.top = min_h;
        }
        out.right = if min_w <= 0 { MAX } else { min_w };
        out.bottom = if min_h > 0 { min_h } else { MAX };
        true
    }

    /// Empty text clears the tip flag and removes the tip. Otherwise stores a copy of the text and sets the tip flag.
    fn set_tip_text(&self, text: &str) -> bool {
        if text.is_empty() {
            self.set_btn_flag(btn_flag::HAS_TIP, false);
            self.clear_tip_text();
            return true;
        }
        *self.tip_text.borrow_mut() = text.to_string();
        self.set_btn_flag(btn_flag::HAS_TIP, true);
        true
    }

    fn get_tip_text(&self) -> String {
        self.tip_text.borrow().clone()
    }

    /// Hides the tip, then erases the text.
    fn clear_tip_text(&self) -> bool {
        self.hide_tip();
        self.tip_text.borrow_mut().clear();
        true
    }

    fn set_tip_placement_type(&self, t: i32) -> bool {
        self.upd(|state| state.tip_placement = t);
        true
    }

    fn get_tip_placement_type(&self) -> i32 {
        self.st.get().tip_placement
    }

    /// Stores the tip placement offsets as 16-bit values.
    fn set_tip_placement_offsets(&self, x: i32, y: i32) -> bool {
        self.upd(|state| state.tip_offsets = (x.trunc::<i16>(), y.trunc::<i16>()));
        true
    }

    /// Returns the tip placement offsets, sign-extended from 16 bits.
    fn get_tip_placement_offsets(&self) -> (i32, i32) {
        let (x, y) = self.st.get().tip_offsets;
        (i32::from(x), i32::from(y))
    }

    /// Stores the colour in slot 0..=2 as packed `r << 16 | g << 8 | b`. Other slots are ignored.
    fn set_tip_color(&self, slot: i32, r: u8, g: u8, b: u8) -> bool {
        let mut c = self.st.get().tip_colors;
        if let Some(v) = usize::try_from(slot).ok().and_then(|i| c.get_mut(i)) {
            *v = crate::types::pack_rgb(r, g, b);
            self.upd(|state| state.tip_colors = c);
        }
        true
    }

    /// Returns the slot's colour as (r, g, b), unpacked from its bytes.
    fn get_tip_color(&self, slot: i32) -> (u8, u8, u8) {
        let c = self.st.get().tip_colors;
        let v = usize::try_from(slot).ok().and_then(|i| c.get(i).copied()).unwrap_or(0);
        crate::types::unpack_rgb(v)
    }

    /// Stops any running flash timer, stores the count, re-lays out using the current width and height, and installs the flash callback.
    /// Starts a periodic timer with the given period and returns whether it started.
    fn flash(&self, count: u32, period: u32) -> bool {
        if self.flash_timer.is_running() {
            self.flash_timer.stop();
        }
        self.upd(|state| state.flash_count = count.cast_signed());
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        let me: Option<Weak<dyn WinInterface>> = self.this_ref().map(|r| Rc::downgrade(&r));
        self.flash_timer.set_callback_function(Some(Box::new(move || flash_timer_callback(me.as_ref()))));
        self.flash_timer.start_periodic(period, None)
    }

    /// Sets the sound ID for slot 0..=2. Other slots are ignored.
    fn set_sound_id(&self, slot: i32, id: u32) -> bool {
        let mut ids = self.st.get().sound_ids;
        if let Some(v) = usize::try_from(slot).ok().and_then(|i| ids.get_mut(i)) {
            *v = id;
            self.upd(|state| state.sound_ids = ids);
        }
        true
    }

    /// Returns the sound ID for the slot.
    fn get_sound_id(&self, slot: i32) -> u32 {
        let s = self.st.get().sound_ids;
        usize::try_from(slot).ok().and_then(|i| s.get(i).copied()).unwrap_or(0)
    }

    /// Delegates to the base window's set-ID.
    fn iface_set_id(&self, id: u32) {
        self.set_id(id);
    }

    /// Delegates to the base window's get-ID.
    fn iface_get_id(&self) -> u32 {
        self.get_id()
    }

    fn iface_set_caption(&self, caption: &str) {
        WinInterface::set_caption(self, caption);
    }

    /// Delegates to the base window's get-caption.
    fn iface_get_caption(&self) -> String {
        self.get_caption()
    }
}

/// Timer callback: posts message `0xC7EC278E` with no parameters to the button's window as its target.
fn flash_timer_callback(btn: Option<&Weak<dyn WinInterface>>) {
    let Some(w) = btn.and_then(std::rc::Weak::upgrade) else { return };
    if let Some(m) = services::wm() {
        m.post_message_to_target5(Some(&w), MSG_FLASH, 0, 0, 0);
    }
}

impl WinInterface for WinBtn {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Btn(self))
    }
    crate::impl_win_plumbing!(win);

    // Answers queries for interface ID 34832 as this button's interface. Other queries are passed to the base window.
    crate::win_interface_ids! { WinBtn { dyn WinBtnInterface } }

    /// Handles window messages. Anything other than the flash tick is passed to the base window.
    /// On a flash tick, re-runs layout at the current width and height, then steps the counter: 0 stops the timer; -1 and -2 both settle at -1; any other value is decremented.
    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type != MSG_FLASH {
            return win::base::do_message(self, m);
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
        let (v, step) = match self.st.get().flash_count {
            0 => {
                if self.flash_timer.is_running() {
                    self.flash_timer.stop();
                }
                return true;
            }
            -1 => {
                self.upd(|state| state.flash_count = -2);
                (-2, 1)
            }
            -2 => (-2, 1),
            v => (v, -1),
        };
        self.upd(|state| state.flash_count = v.wrapping_add(step));
        true
    }

    /// Done once initialised.
    /// Initialises the base window first. With a caption and no font set, applies the system font (the style's font, or font ID 1754676300). With no style set, applies system bitmap -392806671 with its buffer area. `FIT_TO_CONTENT` sizes the window to its content. Every sound ID left at 0 is replaced with the window manager's system sound ID.
    fn init(&self) -> bool {
        if self.get_init_flag() {
            return true;
        }
        win::base::init(self);
        let wcm = services::wcm();
        if self.st.get().flags & btn_flag::CAPTION != 0
            && self.font.borrow().is_none()
            && let Some(wcm) = wcm.as_ref()
        {
            let fs = self.st.get().font_style;
            let id = if fs != 0 { fs.cast_signed() } else { sys::FONT_DEFAULT };
            let f = wcm.system_font(id);
            self.set_font(f);
        }
        if self.st.get().style == 0 {
            let bmp = wcm.as_ref().and_then(|w| w.system_bmp(sys::BMP_BUTTON));
            match bmp {
                Some(b) => {
                    let area = b.get_buffer_area();
                    self.set_style(style::PUSH, Some(b), Some(&area));
                }
                None => {
                    self.set_style(style::PUSH, None, None);
                }
            }
        }
        if self.st.get().flags & btn_flag::FIT_TO_CONTENT != 0 {
            self.fit_size_to_content();
        }
        let Some(wcm) = wcm else { return true };
        for i in 0..3 {
            if self.get_sound_id(i) == 0 {
                let id = wcm.system_snd_id(i);
                self.set_sound_id(i, id);
            }
        }
        true
    }

    /// Done when not initialised.
    /// Stops the flash timer, hides the tip, hides the window, releases the image and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        if !self.get_init_flag() {
            return true;
        }
        if self.flash_timer.is_running() {
            self.flash_timer.stop();
        }
        self.hide_tip();
        self.hide_window();
        let img = self.image.borrow_mut().take();
        drop(img);
        let font = self.font.borrow_mut().take();
        drop(font);
        win::base::shutdown(self);
        true
    }

    /// Negative sizes are clamped to 0. Sets the base area from (l, t) to (l + w, t + h), then re-lays out at the new width and height.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let w = r.wrapping_sub(l);
        let w = if w < 0 { 0 } else { w };
        let h = b.wrapping_sub(t);
        let h = if h < 0 { 0 } else { h };
        win::base::set_area(self, l, t, w.wrapping_add(l), h.wrapping_add(t));
        self.on_layout(w, h);
    }

    /// Sets the flag on the base window. A VISIBLE change repaints. An ENABLED change re-lays out at the current size and repaints. Returns the base window's result.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        let r = win::base::set_flag(self, mask, on);
        if mask == VISIBLE {
            self.invalidate_self_and_parents();
        } else if mask == ENABLED {
            let (w, h) = (self.get_w(), self.get_h());
            self.on_layout(w, h);
            self.invalidate_self_and_parents();
        }
        r
    }

    /// Sets the caption on the base window. The CAPTION flag is set when the caption is non-empty, and the text size is updated when it is non-empty. Then re-lays out at the current size.
    fn set_caption(&self, caption: &str) {
        WinInterface::set_caption(&self.win, caption);
        if caption.is_empty() {
            self.set_btn_flag(btn_flag::CAPTION, false);
        } else {
            self.set_btn_flag(btn_flag::CAPTION, true);
            self.update_text_size();
        }
        let (w, h) = (self.get_w(), self.get_h());
        self.on_layout(w, h);
    }

    /// Sets the key equivalent on the base window, then re-applies the current caption.
    fn set_key_equivalent(&self, k: u32) {
        WinInterface::set_key_equivalent(&self.win, k);
        let c = self.iface_get_caption();
        self.iface_set_caption(&c);
    }

    /// Paints the bitmap if an image is set, otherwise paints the flat background. Paints the label when CAPTION is set.
    fn on_paint(&self) -> bool {
        if self.image.borrow().is_some() {
            self.btn_paint_bmp();
        } else {
            self.btn_paint_flat();
        }
        if self.st.get().flags & btn_flag::CAPTION != 0 {
            self.btn_paint_label();
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the flags (pressed, on, hover,
    /// caption, frame, multiline, label shift), the style, the image strip with its frame rectangle, frame and
    /// position, the fill colour, the font and its colours, the caption with its position, size and alignment.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let st = self.st.get();
        (st.flags, st.style, st.text_pos, st.text_size, st.text_align, st.font_colors).hash(h);
        paint_hash::rect(&st.image_rect, h);
        (st.image_frame_x, st.image_pos).hash(h);
        paint_hash::buffer(self.image.borrow().as_ref(), h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        self.win.caption_string().hash(h);
        true
    }

    /// Return activates the button. Space sends a left button down at (1, 1) to this button, but only once until released (tracked by `SPACE_DOWN`). Other keys are forwarded to the notification target as key down, and its result is returned.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        if key == vk::RETURN {
            self.button_activated();
            return true;
        }
        if key != vk::SPACE {
            return match self.get_notification_target() {
                Some(nt) => self.send_msg5(&nt, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
                None => false,
            };
        }
        let f = self.st.get().flags;
        if f & btn_flag::SPACE_DOWN != 0 {
            return true;
        }
        self.flags_set(f | btn_flag::SPACE_DOWN);
        if let Some(me) = self.this_ref() {
            self.send_msg5(&me, msg::MOUSE_DOWN_L, 1, 1, u64::from(flags));
        }
        true
    }

    /// Space clears `SPACE_DOWN` and sends a left button up at (1, 1) to this button, returning that result. Other keys are forwarded to the notification target as key up, and its result is returned.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        if key != vk::SPACE {
            return match self.get_notification_target() {
                Some(nt) => self.send_msg5(&nt, msg::KEY_UP, u64::from(key), u64::from(flags), 0),
                None => false,
            };
        }
        let f = self.st.get().flags;
        self.flags_set(f & !btn_flag::SPACE_DOWN);
        match self.this_ref() {
            Some(me) => self.send_msg5(&me, msg::MOUSE_UP_L, 1, 1, u64::from(flags)),
            None => false,
        }
    }

    /// Ignored while pressed. Plays the down sound, captures the mouse, hides the tip, and sets PRESSED. With `ACTIVATE_ON_DOWN` and not `RIGHT_ACTIVATES`, toggles and activates immediately. Repaints.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if self.st.get().flags & btn_flag::PRESSED != 0 {
            return true;
        }
        self.play_sound(sound::DOWN);
        self.set_capture();
        self.hide_tip();
        self.set_btn_flag_raw(btn_flag::PRESSED, true);
        if self.st.get().flags & (btn_flag::RIGHT_ACTIVATES | btn_flag::ACTIVATE_ON_DOWN) == btn_flag::ACTIVATE_ON_DOWN
        {
            self.activate_toggle();
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Same as the left button. With `ACTIVATE_ON_DOWN`: `RIGHT_ACTIVATES` toggles and activates, otherwise a right-click notification is sent.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if self.st.get().flags & btn_flag::PRESSED != 0 {
            return true;
        }
        self.play_sound(sound::DOWN);
        self.set_capture();
        self.hide_tip();
        self.set_btn_flag_raw(btn_flag::PRESSED, true);
        let f = self.st.get().flags;
        if f & btn_flag::ACTIVATE_ON_DOWN != 0 {
            if f & btn_flag::RIGHT_ACTIVATES == 0 {
                self.button_right_clicked();
            } else {
                self.activate_toggle();
            }
        }
        self.invalidate_self_and_parents();
        true
    }

    /// When pressed, plays the up sound and clears PRESSED. When capturing and `ACTIVATE_ON_DOWN` is not set: if it was pressed and the point is inside the window, toggles and activates. Then releases capture. Repaints if it was pressed.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let was = self.st.get().flags;
        if was & btn_flag::PRESSED != 0 {
            self.play_sound(sound::UP);
            self.set_btn_flag_raw(btn_flag::PRESSED, false);
        }
        if self.am_capturing() {
            if self.st.get().flags & btn_flag::ACTIVATE_ON_DOWN == 0 {
                let inside = self.is_point_in_window_window_coordinates(x, y);
                if was & btn_flag::PRESSED != 0 && inside {
                    self.activate_toggle();
                }
            }
            self.release_capture();
        }
        if was & btn_flag::PRESSED == 0 {
            return true;
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Same as the left button. The activation is `RIGHT_ACTIVATES` toggling and activating, otherwise a right-click notification.
    fn on_mouse_up_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        let was = self.st.get().flags;
        if was & btn_flag::PRESSED != 0 {
            self.play_sound(sound::UP);
            self.set_btn_flag_raw(btn_flag::PRESSED, false);
        }
        if self.am_capturing() {
            if self.st.get().flags & btn_flag::ACTIVATE_ON_DOWN == 0 {
                let inside = self.is_point_in_window_window_coordinates(x, y);
                if was & btn_flag::PRESSED != 0 && inside {
                    if self.st.get().flags & btn_flag::RIGHT_ACTIVATES == 0 {
                        self.button_right_clicked();
                    } else {
                        self.activate_toggle();
                    }
                }
            }
            self.release_capture();
        }
        if was & btn_flag::PRESSED == 0 {
            return true;
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Always handled.
    fn on_mouse_move(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        true
    }

    /// Unless this button is the new capture holder, clears HOVER and PRESSED and hides the tip.
    fn on_capture_changed(&self, _old: Option<&WinRef>, new: Option<&WinRef>) -> bool {
        if new.is_some_and(|n| n.win().handle() == self.win.handle()) {
            return true;
        }
        self.set_btn_flag_raw(btn_flag::HOVER, false);
        self.set_btn_flag_raw(btn_flag::PRESSED, false);
        self.hide_tip();
        true
    }

    /// Unless pressed, sets HOVER and shows the tip.
    fn on_mouse_enter(&self, _previous: Option<&WinRef>) -> bool {
        if self.st.get().flags & btn_flag::PRESSED != 0 {
            return true;
        }
        self.set_btn_flag_raw(btn_flag::HOVER, true);
        self.show_tip();
        true
    }

    /// Clears HOVER and hides the tip.
    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        self.set_btn_flag_raw(btn_flag::HOVER, false);
        self.hide_tip();
        true
    }
}

impl Drop for WinBtn {
    /// Shuts the button down, then releases the timer, strings, image and font before the base window is dropped.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

/// The concrete [`WinBtn`] behind a window, when the window is one.
pub fn as_btn(w: &dyn WinInterface) -> Option<&WinBtn> {
    crate::win_class_as!(w, Btn)
}

// The factory signature handed to `com::add_cls` returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinBtn::new()))
}

/// Registers the button class under ID 585956423 with the window director, using the create function above.
pub fn register() {
    com::add_cls(CLSID_GZWINBTN, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINBTN, interpret_properties);
}

/// Property IDs used when interpreting button properties from legacy scripts.
pub mod prop {
    /// uint32: SetBtnFlag(ON, v != 0).
    pub const STATE: u32 = 2560;
    /// uint32: `SetBtnFlag(ACTIVATE_ON_DOWN`, v != 0).
    pub const ACTIVATE_ON_DOWN: u32 = 2561;
    /// uint32: SetBtnFlag(CAPTION, v != 0) (the only property of the post pass).
    pub const SHOW_CAPTION: u32 = 2562;
    /// uint32: `SetBtnFlag(NO_FRAME`, v == 0).
    pub const FRAME: u32 = 61453;
    /// uint32: `SetBtnFlag(FIT_TO_CONTENT`, v != 0).
    pub const FIT_TO_CONTENT: u32 = 2563;
    /// uint32: SetBtnFlag(MULTILINE, v != 0).
    pub const MULTILINE: u32 = 2564;
    /// uint32: `SetBtnFlag(SHIFT_LABEL_PRESSED`, v != 0).
    pub const SHIFT_LABEL: u32 = 2565;
    /// uint32: `SetBtnFlag(HAS_TIP`, v != 0).
    pub const HAS_TIP: u32 = 2566;
    /// uint32: `SetBtnFlag(TIP_FLAG_1`, v == 0).
    pub const TIP_FLAG_1: u32 = 2567;
    /// uint32: `SetBtnFlag(TIP_FLAG_2`, v == 0).
    pub const TIP_FLAG_2: u32 = 2568;
    /// uint32: the style word (2569 → 1; 2570, 2571 → 2; 2560, 2572,
    /// 2573 → 3; 2574, 2575, 2587 → 4; else 0).
    pub const STYLE: u32 = 61445;
    /// uint32 font ID (`SetFontStyle` + font param) or string font name (font
    /// param); else the font mapped to "main9".
    pub const FONT: u32 = 61440;
    /// "(r,g,b)" font colours → slots 0, 4, 2, 1, 5, 3.
    pub const COLOR_NORMAL: u32 = 61455;
    pub const COLOR_DISABLED: u32 = 61456;
    pub const COLOR_HIGHLIGHT: u32 = 61457;
    pub const COLOR_NORMAL_BG: u32 = 61458;
    pub const COLOR_DISABLED_BG: u32 = 61459;
    pub const COLOR_HIGHLIGHT_BG: u32 = 61460;
    /// "(l,t,r,b)" or "(h,v)" gutters (chosen by the comma count).
    pub const GUTTERS: u32 = 61444;
    /// "{group,instance}" hex: the image strip.
    pub const IMAGE: u32 = 61462;
    /// uint32 caption alignment: 61448 → 0, 61447 → 2, 61446 → 1.
    pub const CAPTION_ALIGN: u32 = 61461;
    /// string: `SetTipText`.
    pub const TIP_TEXT: u32 = 2576;
    /// "{group,instance}" hex: tip text resource.
    pub const TIP_TEXT_KEY: u32 = 2578;
    /// "(x,y)": `SetTipPlacementOffsets`.
    pub const TIP_OFFSETS: u32 = 2577;
    /// uint32 tip placement type, set via `SetTipPlacementType` (default `0x100_0000`).
    pub const TIP_PLACEMENT: u32 = 2584;
    /// "{group,instance}" hex: sound slot 0 = instance; param 173794205.
    pub const SOUND_DOWN: u32 = 2585;
    /// "{group,instance}" hex: sound slot 1 = instance; param 1247535864.
    pub const SOUND_UP: u32 = 2586;
    /// The font name mapped when FONT is absent.
    pub const DEFAULT_FONT_NAME: &str = "main9";
    /// `SetResourceKeyParam` ID for the image key (0x2B343BEC).
    pub const PARAM_IMAGE_KEY: u32 = 724843500;
    /// `SetResourceKeyParam` ID for the tip text key (0x2B340FFE).
    pub const PARAM_TIP_TEXT_KEY: u32 = 724832254;
    /// `SetParam` ID for the `SOUND_DOWN` key (0x0A5BE39D).
    pub const PARAM_SOUND_DOWN_KEY: u32 = 173794205;
    /// `SetParam` ID for the `SOUND_UP` key (0x4A5BE2F8).
    pub const PARAM_SOUND_UP_KEY: u32 = 1247535864;
    /// `TIP_TEXT_KEY` that the Mac build replaces with the bundle's localized
    /// "`ImportTooltipReplacement`" string.
    pub const IMPORT_TIP_GROUP: u32 = 0x6A23_1EAA;
    pub const IMPORT_TIP_INSTANCE: u32 = 0x0A6C_F0D3;
    pub const IMPORT_TIP_BUNDLE_KEY: &str = "ImportTooltipReplacement";
}

/// Builds the style word from property values. Covers IDs 2569 to 2587; ID 2560 is handled separately.
fn style_from_property(v: u32) -> i32 {
    match v {
        2569 => 1,
        2570 | 2571 => 2,
        2560 | 2572 | 2573 => 3,
        2574 | 2575 | 2587 => 4,
        _ => 0,
    }
}

/// Applies button properties from the script parameters. Only the post pass (pre false) handles `SHOW_CAPTION`. Values that fail to parse are 0.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    use script_props::*;
    let Some(btn) = as_btn(win.as_win()) else { return };
    if !pre {
        if let Some(v) = get_property_u32(params, prop::SHOW_CAPTION) {
            btn.set_btn_flag(btn_flag::CAPTION, v != 0);
        }
        return;
    }
    let flag_props: [(u32, u32, bool); 10] = [
        (prop::STATE, btn_flag::ON, true),
        (prop::ACTIVATE_ON_DOWN, btn_flag::ACTIVATE_ON_DOWN, true),
        (prop::SHOW_CAPTION, btn_flag::CAPTION, true),
        (prop::FRAME, btn_flag::NO_FRAME, false),
        (prop::FIT_TO_CONTENT, btn_flag::FIT_TO_CONTENT, true),
        (prop::MULTILINE, btn_flag::MULTILINE, true),
        (prop::SHIFT_LABEL, btn_flag::SHIFT_LABEL_PRESSED, true),
        (prop::HAS_TIP, btn_flag::HAS_TIP, true),
        (prop::TIP_FLAG_1, btn_flag::TIP_FLAG_1, false),
        (prop::TIP_FLAG_2, btn_flag::TIP_FLAG_2, false),
    ];
    for (id, mask, when_nonzero) in flag_props {
        if let Some(v) = get_property_u32(params, id) {
            btn.set_btn_flag(mask, (v != 0) == when_nonzero);
        }
    }
    let st = get_property_u32(params, prop::STYLE).map_or(0, style_from_property);
    // Font.
    if let Some(id) = get_property_u32(params, prop::FONT) {
        btn.set_font_style(id);
        set_gzwin_font_id(win, id, 0);
    } else if let Some(name) = get_property_string(params, prop::FONT) {
        set_gzwin_font_name(win, name, 0);
    } else if let Some(wcm) = services::wcm() {
        let id = wcm.get_font_mapping_id(prop::DEFAULT_FONT_NAME);
        btn.set_font(wcm.system_font(id));
    }
    // Font colours, converted with GS()->ConvertRGBValueToNative.
    for (id, slot) in [
        (prop::COLOR_NORMAL, 0),
        (prop::COLOR_DISABLED, 4),
        (prop::COLOR_HIGHLIGHT, 2),
        (prop::COLOR_NORMAL_BG, 1),
        (prop::COLOR_DISABLED_BG, 5),
        (prop::COLOR_HIGHLIGHT_BG, 3),
    ] {
        if let Some((r, g, b)) = get_property_color(params, id) {
            let native = services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b));
            btn.set_font_color(slot, native);
        }
    }
    // Gutters: the comma count picks the format.
    if let Some(s) = get_property_string(params, prop::GUTTERS)
        && !s.is_empty()
    {
        let commas = s.bytes().filter(|&c| c == b',').count();
        let v = scan_ints(s);
        let at = |i: usize| v.get(i).copied().unwrap_or(0).trunc::<u8>();
        if commas == 3 {
            btn.set_gutters(at(0), at(1), at(2), at(3));
        } else if commas == 1 {
            btn.set_gutters2(at(0), at(1));
        }
    }
    // Image strip.
    match get_property_string(params, prop::IMAGE) {
        None => {
            btn.set_style(st, None, None);
        }
        Some(s) => {
            let (group, instance) = scan_hex_pair(s);
            let img = load_buffer(group, instance);
            match img.as_ref() {
                Some(b) => {
                    let area = b.get_buffer_area();
                    btn.set_style(st, Some(b.clone()), Some(&area));
                }
                None => {
                    btn.set_style(st, None, None);
                }
            }
            set_resource_key_param(win, prop::PARAM_IMAGE_KEY, &ResKey::new(RES_TYPE_IMAGE, group, instance));
            set_gzwin_image(win, group, instance, 0);
        }
    }
    if let Some(v) = get_property_u32(params, prop::CAPTION_ALIGN) {
        match v {
            61448 => {
                btn.set_caption_style(caption_style::CENTER);
            }
            61447 => {
                btn.set_caption_style(caption_style::RIGHT);
            }
            61446 => {
                btn.set_caption_style(caption_style::LEFT);
            }
            _ => {}
        }
    }
    if let Some(s) = get_property_string(params, prop::TIP_TEXT) {
        btn.set_tip_text(s);
    }
    if let Some(s) = get_property_string(params, prop::TIP_TEXT_KEY) {
        let (group, instance) = scan_hex_pair(s);
        if let Some(mut text) = load_string_a(group, instance) {
            if group == prop::IMPORT_TIP_GROUP
                && instance == prop::IMPORT_TIP_INSTANCE
                && let Some(t) = bundle_localized_string(prop::IMPORT_TIP_BUNDLE_KEY)
            {
                text = t;
            }
            btn.set_tip_text(&text);
        }
        set_resource_key_param(win, prop::PARAM_TIP_TEXT_KEY, &ResKey::new(RES_TYPE_TEXT, group, instance));
    }
    if let Some((x, y)) = get_property_coords(params, prop::TIP_OFFSETS) {
        btn.set_tip_placement_offsets(x, y);
    }
    match get_property_u32(params, prop::TIP_PLACEMENT) {
        Some(v) => btn.set_tip_placement_type(v.cast_signed()),
        None => btn.set_tip_placement_type(0x100_0000),
    };
    for (id, slot, param) in
        [(prop::SOUND_DOWN, 0, prop::PARAM_SOUND_DOWN_KEY), (prop::SOUND_UP, 1, prop::PARAM_SOUND_UP_KEY)]
    {
        match get_property_string(params, id) {
            Some(s) => {
                let (group, instance) = scan_hex_pair(s);
                win.set_param(param, Some(crate::rz::variant(void_bytes(&[group, instance]))));
                btn.set_sound_id(slot, instance);
            }
            None => {
                btn.set_sound_id(slot, 0);
            }
        }
    }
}
