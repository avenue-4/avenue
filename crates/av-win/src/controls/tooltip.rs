//! The tip manager is a message-server client: controls request tips by sending messages on the message server (`MSG_TIP_START` with a [`TooltipInfo`], `MSG_TIP_HIDE`, `MSG_TIP_HIDE_ALL`, ...). It owns the 750 ms timer that counts the show/hide delays and drives the tip window, a child of the main window (ID `TIP_WINDOW_ID`), only through messages posted to the window manager.
//! The tip info travels in [`Message::obj`] as `Rc<RefCell<TooltipInfo>>` ([`tip_info_message`]), and a message without it stands for a null pointer. The manager writes the new tip ID back into the info (`tip_id`). All other messages carry plain values in `p1`.
//! The timer is polled on the main thread (`rz::poll_timers`, called from the window manager's `on_tick`). Its callback posts `MSG_TIMER_TICK` to the message server, which delivers it on its next `on_tick`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::*;
use crate::ids;
use crate::message::Message;
use crate::rz::{CallbackTimer, MessageTarget};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

/// Class ID under which the tip manager is registered with the COM director, using the factory below.
pub const CLSID_GZWIN_TOOLTIP_MGR: u32 = ids::CLSID_GZWIN_TOOLTIP_MGR;
/// Tip manager interface ID. Its query interface also accepts 1.
pub const IID_IGZWINTOOLTIPMGR: u32 = ids::IID_IGZWINTOOLTIPMGR;
/// Tip window interface ID. Its query interface returns the secondary interface for this ID.
pub const IID_IGZWINTOOLTIP: u32 = ids::IID_IGZWINTOOLTIP;

/// ID of the tip window, set at init and used to look it up when fetching it or shutting down.
pub const TIP_WINDOW_ID: u32 = 0x82F0_121D;

// Message-server messages registered by the tip manager and dispatched in its message handler.

/// Posted by `static_tip_timer_callback` (`{0x533CCA1E, 0, 0, 0}`), handled by
/// `on_timer_ticked`.
pub const MSG_TIMER_TICK: u32 = 0x533C_CA1E;
/// `{583012560, tTipInfo*}`: `on_tip_start`.
pub const MSG_TIP_START: u32 = 583012560;
/// `{583012561, tTipInfo*}`: `on_tip_update` (only while the tip is shown).
pub const MSG_TIP_UPDATE: u32 = 583012561;
/// `{583012562, tipID}`: `hide_tip(tipID)`.
pub const MSG_TIP_HIDE: u32 = 583012562;
/// Posted by `on_timer_ticked` when the tip shows: `{583012563, tipID}`.
pub const MSG_TIP_SHOWN: u32 = 583012563;
/// Posted by `on_timer_ticked` when the tip hides after its delay:
/// `{583012564, tipID}`; the ID is read after `hide_tip` reset it, so it is
/// always 0xFFFFFFFF (original behaviour).
pub const MSG_TIP_TIMED_OUT: u32 = 583012564;
/// `{583012565, tipID}`: when the whole 64-bit p1 equals the current tip
/// ID, posts `{TIPWIN_TEXT_COLOR, p1}` to the tip window, so the tip ID
/// itself is what `translate_color` receives as the colour (original
/// behaviour, checked in the binary: rdx = p1 is passed through).
pub const MSG_TIP_TEXT_COLOR: u32 = 583012565;
/// `{583012566, tipID}`: the same with `TIPWIN_BACKGROUND_COLOR`.
pub const MSG_TIP_BACKGROUND_COLOR: u32 = 583012566;
/// Hides whatever tip is currently shown. The message handler overwrites `p1` with 0xDEADBEEF, and the button's `hide_tip` sends this one.
pub const MSG_TIP_HIDE_ALL: u32 = 583012568;
/// The ID `hide_tip` accepts for any tip (`DoMessage` case 583012568).
pub const HIDE_ALL_ID: u32 = 0xDEAD_BEEF;

/// The message types Init registers, in its order.
pub const REGISTERED_MESSAGES: [u32; 7] = [
    MSG_TIMER_TICK,
    MSG_TIP_START,
    MSG_TIP_UPDATE,
    MSG_TIP_HIDE,
    MSG_TIP_TEXT_COLOR,
    MSG_TIP_BACKGROUND_COLOR,
    MSG_TIP_HIDE_ALL,
];

// Messages posted to the tip window, dispatched on their type relative to a fixed base value.

/// `update_offscreen_buffer`, then SetFlag(0x800, 1), `PullToFront`,
/// SetFlag(0x800, 0), `ShowWindow`.
pub const TIPWIN_SHOW: u32 = 0xE2C7_C838;
/// `HideWindow`.
pub const TIPWIN_HIDE: u32 = 0xE2C7_C839;
/// Sets the text colour (`text_color`) through `translate_color`, then `update_offscreen_buffer`.
pub const TIPWIN_TEXT_COLOR: u32 = 0xE2C7_C83A;
/// Sets the background colour (`background_color`) through `translate_color`, then `update_offscreen_buffer`.
pub const TIPWIN_BACKGROUND_COLOR: u32 = 0xE2C7_C83B;
/// Sets the border colour (`border_color`) through `translate_color`, then `update_offscreen_buffer`.
pub const TIPWIN_BORDER_COLOR: u32 = 0xE2C7_C83C;

// ---------------------------------------------------------------------------
// tTipInfo flags (on_tip_start, CopyTipInfo, update_offscreen_buffer)
// ---------------------------------------------------------------------------

/// `on_tip_start`: show at once (no show delay).
pub const TIP_SHOW_NOW: u32 = 0x1;
/// `on_tip_start`: no timer (show now, never hide by itself).
pub const TIP_NO_TIMER: u32 = 0x2;
/// `update_offscreen_buffer` placement bits, tested in this order; the first
/// set one wins. Coordinates are those of the anchor rect `r`, `w`/`h` the
/// tip size.
/// (r.l, r.t)
pub const TIP_PLACE_TOP_LEFT_INSIDE: u32 = 0x1_0000;
/// left of r, top aligned
pub const TIP_PLACE_LEFT_TOP: u32 = 0x2_0000;
/// left of r, vertically centred
pub const TIP_PLACE_LEFT_CENTER: u32 = 0x4_0000;
/// left of r, bottom aligned
pub const TIP_PLACE_LEFT_BOTTOM: u32 = 0x8_0000;
/// right of r, top aligned
pub const TIP_PLACE_RIGHT_TOP: u32 = 0x10_0000;
/// right of r, vertically centred
pub const TIP_PLACE_RIGHT_CENTER: u32 = 0x20_0000;
/// right of r, bottom aligned
pub const TIP_PLACE_RIGHT_BOTTOM: u32 = 0x40_0000;
/// above r, left aligned
pub const TIP_PLACE_ABOVE_LEFT: u32 = 0x80_0000;
/// above r, centred
pub const TIP_PLACE_ABOVE_CENTER: u32 = 0x100_0000;
/// above r, right aligned
pub const TIP_PLACE_ABOVE_RIGHT: u32 = 0x200_0000;
/// below r, left aligned
pub const TIP_PLACE_BELOW_LEFT: u32 = 0x400_0000;
/// below r, centred (also what no placement bit at all gives)
pub const TIP_PLACE_BELOW_CENTER: u32 = 0x800_0000;
/// below r, right aligned (only without 0x8000000)
pub const TIP_PLACE_BELOW_RIGHT: u32 = 0x1000_0000;

// ---------------------------------------------------------------------------
// Other constants
// ---------------------------------------------------------------------------

/// The tip timer ticks every 750 ms, and its resolution is also 750 ms.
pub const TIMER_PERIOD_MS: u32 = 750;
/// `on_tip_start`: `show_ticks` = 0x300000001 → show after 1 tick, hide after 3.
pub const SHOW_DELAY_TICKS: u32 = 1;
pub const HIDE_DELAY_TICKS: u32 = 3;
/// The tip window's offscreen buffer is 256 pixels wide.
pub const TIP_BUFFER_WIDTH: u32 = 256;
pub const TIP_BUFFER_HEIGHT: u32 = 64;
/// `CopyTipInfo`: texts wider than 256 pixels are cut and end in the ellipsis.
pub const TIP_MAX_TEXT_WIDTH: i32 = 256;
/// `CopyTipInfo`: `WCM()->DefaultText(0x5377BE31)` is the ellipsis, "..."
/// when there is none.
pub const TEXT_ID_ELLIPSIS: i32 = 0x5377_BE31;
pub const DEFAULT_ELLIPSIS: &str = "...";
/// `update_offscreen_buffer`: `DrawTextParagraph`(…, 1, colour, 0x8000000, 0, 0).
pub const TIP_TEXT_ALIGN: i32 = 1;
pub const TIP_TEXT_FLAGS: u32 = 0x800_0000;
/// `update_offscreen_buffer`: Lock(0x8001) around the fill, Lock(0x8004)
/// around the outline.
pub const LOCK_FILL: u32 = 0x8001;
pub const LOCK_OUTLINE: u32 = 0x8004;

// ---------------------------------------------------------------------------
// tTipInfo
// ---------------------------------------------------------------------------

/// Tip info record a control fills in to request a tip (48 bytes), as written by the button's `show_tip`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TooltipInfo {
    /// Version field, written as 1 by the button's `show_tip`. The manager never reads it.
    pub version: u32,
    /// Show-now and no-timer bits, and the placement bits.
    pub flags: u32,
    /// The tip text (None = null).
    pub text: Option<String>,
    /// Anchor rect, in screen coordinates.
    pub rect: Rect,
    /// Text colour (packed 0xRRGGBB).
    pub text_color: u32,
    /// Background colour (button window: 0xFFFFE0).
    pub background_color: u32,
    /// Border colour.
    pub border_color: u32,
    /// Tip ID, written by `on_tip_start`.
    pub tip_id: u32,
}

/// A `{msg_type, tTipInfo*}` message (`MSG_TIP_START` / `MSG_TIP_UPDATE`).
pub fn tip_info_message(msg_type: u32, info: &Rc<RefCell<TooltipInfo>>) -> Message {
    Message::new(msg_type, 0, 0, 0).with_payload(crate::message::WinPayload::TipInfo(info.clone()))
}

/// The `tTipInfo*` of a message (None stands for a null pointer).
pub fn tip_info_of(m: &Message) -> Option<Rc<RefCell<TooltipInfo>>> {
    m.tip_info()
}

// ---------------------------------------------------------------------------
// framework helpers the tip window uses
// ---------------------------------------------------------------------------

/// DrawRectangleOutline(BufferInterface*, …) (framework BufferExtra): the shared
/// port in `draw_support`.
pub use crate::draw_support::draw_rectangle_outline_buffer as draw_rectangle_outline;
use framework::cast::*;

/// Splits off the text before `delim`. If the delimiter occurs, returns that text and removes it and the delimiter from `s`. If it does not occur, returns an empty string and leaves `s` unchanged. An empty delimiter returns a copy of `s`.
pub fn split_token(s: &mut Vec<u8>, delim: &[u8]) -> Vec<u8> {
    if delim.is_empty() {
        return s.clone();
    }
    let pos = s.windows(delim.len()).position(|w| w == delim);
    match pos {
        None => Vec::new(),
        Some(p) => {
            let token = s[..p].to_vec();
            s.drain(..p + delim.len());
            token
        }
    }
}

/// Removes trailing spaces and tabs from `s`.
pub fn rtrim(s: &mut Vec<u8>) {
    while let Some(&c) = s.last() {
        if c == b' ' || c == b'\t' {
            s.pop();
        } else {
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// WinToolTip
// ---------------------------------------------------------------------------

/// `WinToolTipInterface` (IID 583012559), the interface `WinToolTip` exposes.
pub trait WinToolTipInterface {
    /// Returns the tip as a window, via `as_igzwin`.
    fn as_igzwin(&self) -> Option<WinRef>;
    /// `set_font`: sets the font and the signed char text margins marginX and marginY.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>, margin_x: i8, margin_y: i8) -> bool;
    /// `copy_tip_info`, which copies a `TooltipInfo`.
    fn copy_tip_info(&self, info: &TooltipInfo) -> bool;
}
framework::interface_id!(dyn WinToolTipInterface = IID_IGZWINTOOLTIP);

/// A draw-root window that renders the tip into its own 256x64 buffer and blits it in `Paint`.
/// The tip text lives in the window caption.
/// The plain-data scalar state of [`WinToolTip`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct ToolTipState {
    /// Text margins, as signed chars.
    margin_x: i8,
    margin_y: i8,
    /// Text rect in the buffer (left, top, width, height after `update_offscreen_buffer`;
    /// left and top are always 0).
    text_rect: Rect,
    /// Anchor rect (screen coordinates).
    anchor: Rect,
    /// Text colour (native).
    text_color: u32,
    /// Background colour (native).
    background_color: u32,
    /// Border colour (native).
    border_color: u32,
    /// Placement flags, set by `copy_tip_info`.
    placement: u32,
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<ToolTipState>();
};

pub struct WinToolTip {
    win: Window,
    /// The font.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    st: Cell<ToolTipState>,
    /// Offscreen buffer (created by the graphics system, initialised with 256, 64, 1).
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
}

impl WinToolTip {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut ToolTipState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Constructs the tip window state with its margin and layout fields zeroed, including one field that is otherwise left uninitialised.
    pub fn new() -> Rc<WinToolTip> {
        win::finish_new(WinToolTip {
            win: Window::new(),
            font: RefCell::new(None),
            st: Cell::new(ToolTipState {
                margin_x: 0,
                margin_y: 0,
                text_rect: Rect::default(),
                anchor: Rect::default(),
                text_color: 0,
                background_color: 0,
                border_color: 0,
                placement: 0,
            }),
            buffer: RefCell::new(None),
        })
    }

    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    pub fn margins(&self) -> (i8, i8) {
        (self.st.get().margin_x, self.st.get().margin_y)
    }
    pub fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }
    pub fn text_rect(&self) -> Rect {
        self.st.get().text_rect
    }
    pub fn anchor(&self) -> Rect {
        self.st.get().anchor
    }
    /// (text, background, border), native colours.
    pub fn colors(&self) -> (u32, u32, u32) {
        (self.st.get().text_color, self.st.get().background_color, self.st.get().border_color)
    }
    pub fn placement(&self) -> u32 {
        self.st.get().placement
    }

    /// `translate_color(out, rgb)`: returns the buffer's native value (`None` without a buffer) for the red, green and
    /// blue parts of `rgb`.
    /// Callers check the buffer first, because this function uses it without checking.
    pub fn translate_color(&self, rgb: u32) -> Option<u32> {
        let buf = self.buffer.borrow().clone()?;
        Some(buf.convert_rgb_value_to_native((rgb >> 16).trunc::<u8>(), (rgb >> 8).trunc::<u8>(), rgb.trunc::<u8>()))
    }

    /// `update_offscreen_buffer`: measures the caption line by line (splitting on newlines),
    /// renders background, text and border into the buffer, places the window around the anchor
    /// rect (clamped to the main window with a 2 pixel margin) and sets its area. Returns false
    /// without text, buffer or font.
    pub fn update_offscreen_buffer(&self) -> bool {
        let caption = self.win.caption_string();
        if caption.is_empty() {
            return false;
        }
        let Some(buffer) = self.buffer.borrow().clone() else { return false };
        let Some(font) = self.font.borrow().clone() else { return false };
        // Clear `text_rect` to zero.
        let mut tr = Rect::new(0, 0, 0, 0);
        self.upd(|state| state.text_rect = tr);
        // l192: a copy of the caption, consumed a line at a time.
        let mut rest: Vec<u8> = caption.as_bytes().to_vec();
        while !rest.is_empty() {
            let mut line = split_token(&mut rest, b"\n");
            if line.is_empty() {
                // No (more) delimiter, or an empty line: the rest is the
                // last line (an empty line in the middle is not counted).
                line = rest.clone();
                rest.clear();
            }
            // The original passes an uninitialised IntRect; TextArea fills it.
            let mut area = Rect::new(0, 0, 0, 0);
            font.text_area(&line, &mut area);
            if tr.right < area.right {
                tr.right = area.right;
            }
            tr.bottom += area.bottom - area.top;
        }
        let mx = i32::from(self.st.get().margin_x);
        let my = i32::from(self.st.get().margin_y);
        tr.right += mx * 2;
        tr.bottom += my * 2;
        if tr.right > buffer.width().cast_signed() {
            tr.right = buffer.width().cast_signed();
        }
        if tr.bottom > buffer.height().cast_signed() {
            tr.bottom = buffer.height().cast_signed();
        }
        self.upd(|state| state.text_rect = tr);
        if buffer.lock(LOCK_FILL) {
            buffer.fill(self.st.get().background_color, &tr, None);
            buffer.unlock(LOCK_FILL);
        }
        let inner = Rect::new(tr.left + mx, tr.top + my, tr.right - mx, tr.bottom - my);
        font.draw_text_paragraph(
            &buffer,
            &inner,
            caption.as_bytes(),
            TIP_TEXT_ALIGN,
            self.st.get().text_color,
            TIP_TEXT_FLAGS,
            None,
            None,
        );
        if buffer.lock(LOCK_OUTLINE) {
            draw_rectangle_outline(buffer.as_ref(), &tr, self.st.get().border_color, 1);
            buffer.unlock(LOCK_OUTLINE);
        }
        let w = tr.right - tr.left;
        let h = tr.bottom - tr.top;
        let (x0, y0) = place_tip(self.st.get().placement, &self.st.get().anchor, w, h);
        let main = self.get_main_window();
        let mut x = if x0 > 1 { x0 } else { 2 };
        if let Some(m) = main.as_ref()
            && x + w > m.get_r() - 2
        {
            x = -2 - w + m.get_r();
        }
        let mut y = if y0 > 1 { y0 } else { 2 };
        if let Some(m) = main.as_ref()
            && y + h > m.get_b() - 2
        {
            y = -2 - h + m.get_b();
        }
        self.set_area(x, y, w + x, h + y);
        true
    }
}

/// The placement switch of `update_offscreen_buffer` (bits tested from
/// `0x1_0000` up; nothing set falls to the 0x8000000 case). Halves are C `/ 2`
/// (rounding toward zero).
pub fn place_tip(flags: u32, r: &Rect, w: i32, h: i32) -> (i32, i32) {
    if flags & TIP_PLACE_TOP_LEFT_INSIDE != 0 {
        (r.left, r.top)
    } else if flags & TIP_PLACE_LEFT_TOP != 0 {
        (-2 - w + r.left, r.top)
    } else if flags & TIP_PLACE_LEFT_CENTER != 0 {
        (-2 - w + r.left, (r.bottom - (r.top + h)) / 2 + r.top)
    } else if flags & TIP_PLACE_LEFT_BOTTOM != 0 {
        (-2 - w + r.left, r.bottom - h)
    } else if flags & TIP_PLACE_RIGHT_TOP != 0 {
        (r.right + 2, r.top)
    } else if flags & TIP_PLACE_RIGHT_CENTER != 0 {
        (r.right + 2, (r.bottom - (r.top + h)) / 2 + r.top)
    } else if flags & TIP_PLACE_RIGHT_BOTTOM != 0 {
        (r.right + 2, r.bottom - h)
    } else if flags & TIP_PLACE_ABOVE_LEFT != 0 {
        (r.left, -2 - h + r.top)
    } else if flags & TIP_PLACE_ABOVE_CENTER != 0 {
        ((r.right - (r.left + w)) / 2 + r.left, -2 - h + r.top)
    } else if flags & TIP_PLACE_ABOVE_RIGHT != 0 {
        (r.right - w, -2 - h + r.top)
    } else if flags & TIP_PLACE_BELOW_LEFT != 0 {
        (r.left, r.bottom + 2)
    } else if flags & TIP_PLACE_BELOW_CENTER == 0 && flags & TIP_PLACE_BELOW_RIGHT != 0 {
        (r.right - w, r.bottom + 2)
    } else {
        ((r.right - (r.left + w)) / 2 + r.left, r.bottom + 2)
    }
}

impl WinToolTipInterface for WinToolTip {
    /// Returns this window as a generic window reference.
    fn as_igzwin(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// Sets the tip font and margins. The margin check compares the stored x margin against both new margins, so with equal margins and an unchanged font nothing happens. The trailing init-flag check has no effect.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>, margin_x: i8, margin_y: i8) -> bool {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let changed = if same {
            false
        } else {
            *self.font.borrow_mut() = font;
            true
        };
        let cur = self.st.get().margin_x;
        if cur == margin_x && cur == margin_y {
            if !changed {
                return true;
            }
        } else {
            self.upd(|state| state.margin_x = margin_x);
            self.upd(|state| state.margin_y = margin_y);
        }
        let _ = self.get_flag(INITIALIZED);
        true
    }

    /// Copies the tip text (cut to 256 pixels with an ellipsis), anchor rectangle and placement into the window. If no bit at or above `0x1_0000` is set in the placement, 0x8000000 is added. With a buffer present, the three colours are translated and stored.
    fn copy_tip_info(&self, info: &TooltipInfo) -> bool {
        match info.text.as_ref() {
            None => self.set_caption(""),
            Some(text) => {
                let mut bytes: Vec<u8> = text.as_bytes().to_vec();
                // The original measures with the font unconditionally (a
                // null font would crash); without one the text is kept.
                let font = self.font.borrow().clone();
                if let Some(font) = font {
                    let mut unused = 0u32;
                    let fit = font.calculate_chars_to_fit_in_width(&bytes, TIP_MAX_TEXT_WIDTH as u32, &mut unused);
                    if fit != 0 && fit as usize != bytes.len() {
                        let ellipsis = services::wcm()
                            .and_then(|w| w.default_text(TEXT_ID_ELLIPSIS))
                            .unwrap_or_else(|| DEFAULT_ELLIPSIS.to_string());
                        let ew = font.get_string_width(ellipsis.as_bytes());
                        if ew >= TIP_MAX_TEXT_WIDTH {
                            bytes.clear();
                        } else {
                            let n = font.calculate_chars_to_fit_in_width(
                                &bytes,
                                (TIP_MAX_TEXT_WIDTH - ew).cast_unsigned(),
                                &mut unused,
                            );
                            // erase(n - 1, npos) with a 32-bit n - 1: for
                            // n == 0 the position is past the end, which
                            // throws std::out_of_range in the original; here
                            // the text is left whole in that case.
                            let pos = n.wrapping_sub(1) as usize;
                            if pos <= bytes.len() {
                                bytes.truncate(pos);
                            }
                            rtrim(&mut bytes);
                            bytes.extend_from_slice(ellipsis.as_bytes());
                        }
                    }
                }
                self.set_caption(&String::from_utf8_lossy(&bytes));
            }
        }
        self.upd(|state| state.anchor = info.rect);
        let flags = if info.flags >= 0x1_0000 { info.flags } else { info.flags | TIP_PLACE_BELOW_CENTER };
        self.upd(|state| state.placement = flags);
        if self.buffer.borrow().is_none() {
            return true;
        }
        let text = self.translate_color(info.text_color);
        let background = self.translate_color(info.background_color);
        let border = self.translate_color(info.border_color);
        self.upd(|state| {
            if let Some(c) = text {
                state.text_color = c;
            }
            if let Some(c) = background {
                state.background_color = c;
            }
            if let Some(c) = border {
                state.border_color = c;
            }
        });
        true
    }
}

impl WinInterface for WinToolTip {
    // Checks the requested interface IDs in order: the secondary tip interface for 583012559, this window for -376754345, and otherwise defers to the base window's query.
    crate::win_interface_ids! { WinToolTip { dyn WinToolTipInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::ToolTip(self))
    }
    crate::impl_win_plumbing!(win);

    /// Handles only the five tip messages. All other messages return false without reaching base window handling, so there are no filters and no mouse or key handling.
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            TIPWIN_SHOW => {
                if self.update_offscreen_buffer() {
                    self.set_flag(SORTABLE, true);
                    self.pull_to_front();
                    self.set_flag(SORTABLE, false);
                    self.show_window();
                }
                true
            }
            TIPWIN_HIDE => {
                self.hide_window();
                true
            }
            TIPWIN_TEXT_COLOR | TIPWIN_BACKGROUND_COLOR | TIPWIN_BORDER_COLOR => {
                if self.buffer.borrow().is_none() {
                    return true;
                }
                if let Some(c) = self.translate_color(m.p1.trunc::<u32>()) {
                    let kind = m.msg_type;
                    self.upd(|state| match kind {
                        TIPWIN_TEXT_COLOR => state.text_color = c,
                        TIPWIN_BACKGROUND_COLOR => state.background_color = c,
                        _ => state.border_color = c,
                    });
                }
                self.update_offscreen_buffer();
                true
            }
            _ => false,
        }
    }

    /// Sets the window to draw as a root, initialises the base window, creates the 256x64 offscreen buffer from the graphics system, and hides the window.
    fn init(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.set_flag(DRAW_ROOT, true);
        base::init(self);
        if let Some(gs) = services::gs() {
            let b = gs.create_buffer();
            *self.buffer.borrow_mut() = b.clone();
            if let Some(b) = b {
                b.init(TIP_BUFFER_WIDTH, TIP_BUFFER_HEIGHT, crate::draw::color_type::NATIVE);
            }
        }
        self.hide_window();
        true
    }

    /// Releases the buffer and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        let b = self.buffer.borrow_mut().take();
        if let Some(b) = b {
            b.shutdown();
        }
        let f = self.font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }

    /// Blits the text rectangle from the buffer to the draw area.
    fn on_paint(&self) -> bool {
        let dc = self.win.draw_context_ref();
        let buf = self.buffer.borrow().clone();
        if let (Some(dc), Some(buf)) = (dc, buf) {
            dc.blt(&buf, &self.st.get().text_rect, &self.get_area_to_draw_to());
        }
        true
    }

    /// Never hit-tested: always reports the point as outside the window.
    fn is_point_in_window_screen_coordinates(&self, _x: i32, _y: i32) -> bool {
        false
    }
    /// Never hit-tested: always reports the point as outside the window.
    fn is_point_in_window_window_coordinates(&self, _x: i32, _y: i32) -> bool {
        false
    }
    /// Never hit-tested: always reports the point as outside the window.
    fn is_point_in_window_parent_coordinates(&self, _x: i32, _y: i32) -> bool {
        false
    }
}

impl Drop for WinToolTip {
    /// Shuts the tip window down before the base window is dropped.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

/// The concrete [`WinToolTip`] behind a window, when the window is one.
pub fn as_tooltip(w: &dyn WinInterface) -> Option<&WinToolTip> {
    crate::win_class_as!(w, ToolTip)
}

// ---------------------------------------------------------------------------
// WinToolTipMgr
// ---------------------------------------------------------------------------

/// `WinToolTipMgrInterface` (IID 583012557): QI, `AddRef`, Release, `do_message`
/// (the message target method, [`MessageTarget::do_message`]), then:
pub trait WinToolTipMgrInterface: MessageTarget {
    /// `init`: takes the font and signed char margins marginX and marginY.
    fn init(&self, font: Option<Rc<dyn FontInterface>>, margin_x: i8, margin_y: i8) -> bool;
    /// Shuts the manager down, via `shutdown`.
    fn shutdown(&self) -> bool;
}
framework::interface_id!(dyn WinToolTipMgrInterface = IID_IGZWINTOOLTIPMGR);

/// WinToolTipMgr (0x60 bytes).
/// The plain-data scalar state of [`WinToolTipMgr`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct ToolTipMgrState {
    inited: bool,
    /// Ticks before the tip shows.
    show_ticks: u32,
    /// Ticks (counted from the start) before it hides.
    hide_ticks: u32,
    /// Ticks since the tip started.
    ticks: u32,
    /// Whether the tip window was told to show.
    shown: bool,
    /// Last tip ID handed out.
    last_tip_id: u32,
    /// ID of the current tip (0xFFFFFFFF = none).
    current_tip_id: u32,
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<ToolTipMgrState>();
};

pub struct WinToolTipMgr {
    self_weak: RefCell<Weak<WinToolTipMgr>>,
    st: Cell<ToolTipMgrState>,
    /// A callback timer.
    timer: CallbackTimer,
}

impl WinToolTipMgr {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut ToolTipMgrState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Creates an unregistered, uninitialised tip manager with a default timer. Its state fields start at zero, except one signed field set to -1.
    pub fn create_new_object() -> Rc<WinToolTipMgr> {
        let m = Rc::new(WinToolTipMgr {
            self_weak: RefCell::new(Weak::new()),
            st: Cell::new(ToolTipMgrState {
                inited: false,
                show_ticks: 0,
                hide_ticks: 0,
                ticks: 0,
                shown: false,
                last_tip_id: 0,
                current_tip_id: u32::MAX,
            }),
            timer: CallbackTimer::new(),
        });
        *m.self_weak.borrow_mut() = Rc::downgrade(&m);
        m
    }

    fn as_target(&self) -> Option<Rc<dyn MessageTarget>> {
        let me = self.self_weak.borrow().upgrade()?;
        Some(me)
    }

    pub fn is_inited(&self) -> bool {
        self.st.get().inited
    }
    pub fn timer(&self) -> &CallbackTimer {
        &self.timer
    }
    pub fn show_ticks(&self) -> u32 {
        self.st.get().show_ticks
    }
    pub fn hide_ticks(&self) -> u32 {
        self.st.get().hide_ticks
    }
    pub fn ticks(&self) -> u32 {
        self.st.get().ticks
    }
    pub fn is_shown(&self) -> bool {
        self.st.get().shown
    }
    pub fn last_tip_id(&self) -> u32 {
        self.st.get().last_tip_id
    }
    pub fn current_tip_id(&self) -> u32 {
        self.st.get().current_tip_id
    }

    /// Timer callback: posts the fixed message `{0x533CCA1E, 0, 0, 0}` to the message server, with the second argument false.
    pub fn static_tip_timer_callback() {
        let Some(ms) = services::ms() else { return };
        ms.message_post(Message::new(MSG_TIMER_TICK, 0, 0, 0));
    }

    /// Counts a tick. When the show delay is reached, posts a show message with the tip ID. When the hide delay is reached, hides the tip and posts a hide message carrying the ID read afterwards, which is 0xFFFFFFFF.
    pub fn on_timer_ticked(&self) -> bool {
        let Some(ms) = services::ms() else { return false };
        let t = self.st.get().ticks.wrapping_add(1);
        self.upd(|state| state.ticks = t);
        if self.st.get().shown {
            if t < self.st.get().hide_ticks {
                return true;
            }
            self.hide_tip(self.st.get().current_tip_id);
            ms.message_post(Message::new(MSG_TIP_TIMED_OUT, u64::from(self.st.get().current_tip_id), 0, 0));
        } else {
            if t < self.st.get().show_ticks {
                return true;
            }
            let id = self.st.get().current_tip_id;
            Self::post_msg_to_tipwin(TIPWIN_SHOW, 0, 0);
            self.upd(|state| state.shown = true);
            self.upd(|state| state.current_tip_id = id);
            ms.message_post(Message::new(MSG_TIP_SHOWN, u64::from(id), 0, 0));
        }
        true
    }

    /// Hides the current tip, copies the info into the tip window, assigns the next ID (written back into the info) and shows at once with `TIP_SHOW_NOW`. It then either restarts the timer (show after 1 tick, hide after 3), or with `TIP_NO_TIMER` shows and stops the timer.
    pub fn on_tip_start(&self, m: &Message) -> bool {
        let Some(info) = tip_info_of(m) else { return false };
        if services::wm().is_none() {
            return false;
        }
        let Some(tip) = Self::get_tip_win() else { return false };
        self.hide_tip(self.st.get().current_tip_id);
        let snapshot = info.borrow().clone();
        if let Some(t) = as_tooltip(&*tip) {
            t.copy_tip_info(&snapshot);
        }
        let id = self.st.get().last_tip_id.wrapping_add(1);
        self.upd(|state| state.last_tip_id = id);
        info.borrow_mut().tip_id = id;
        self.upd(|state| state.current_tip_id = id);
        let mut flags = info.borrow().flags;
        if flags & TIP_SHOW_NOW != 0 {
            let tid = info.borrow().tip_id;
            Self::post_msg_to_tipwin(TIPWIN_SHOW, 0, 0);
            self.upd(|state| state.shown = true);
            self.upd(|state| state.current_tip_id = tid);
            flags = info.borrow().flags;
        }
        if flags & TIP_NO_TIMER == 0 {
            self.upd(|state| state.ticks = 0);
            self.upd(|state| state.show_ticks = SHOW_DELAY_TICKS);
            self.upd(|state| state.hide_ticks = HIDE_DELAY_TICKS);
            self.timer.stop();
            self.timer.start_periodic(0, None);
            return true;
        }
        if !self.st.get().shown {
            let tid = info.borrow().tip_id;
            Self::post_msg_to_tipwin(TIPWIN_SHOW, 0, 0);
            self.upd(|state| state.shown = true);
            self.upd(|state| state.current_tip_id = tid);
        }
        self.timer.stop();
        true
    }

    /// Only acts while a tip is shown. Copies the new info and shows again with its tip ID.
    pub fn on_tip_update(&self, m: &Message) -> bool {
        if !self.st.get().shown {
            return false;
        }
        let Some(info) = tip_info_of(m) else { return false };
        let Some(tip) = Self::get_tip_win() else { return false };
        let snapshot = info.borrow().clone();
        if let Some(t) = as_tooltip(&*tip) {
            t.copy_tip_info(&snapshot);
        }
        let id = info.borrow().tip_id;
        Self::post_msg_to_tipwin(TIPWIN_SHOW, 0, 0);
        self.upd(|state| state.shown = true);
        self.upd(|state| state.current_tip_id = id);
        true
    }

    /// Returns the main window's child `TIP_WINDOW_ID`, if the window manager still knows it and it answers the tip interface ID 583012559.
    pub fn get_tip_win() -> Option<WinRef> {
        let wm = services::wm()?;
        let main = wm.get_main_window()?;
        let tip = main.get_child_as(TIP_WINDOW_ID, IID_IGZWINTOOLTIP)?;
        if !wm.is_window_valid(Some(&tip)) {
            return None;
        }
        Some(tip)
    }

    /// Posts a message of the given type and values to the tip window through the window manager.
    pub fn post_msg_to_tipwin(msg_type: u32, p1: u64, p2: u64) -> bool {
        let Some(tip) = Self::get_tip_win() else { return false };
        let Some(wm) = services::wm() else { return false };
        wm.post_message_to_target5(Some(&tip), msg_type, p1, p2, 0);
        true
    }

    /// If `id` is the current tip or 0xDEADBEEF, forgets the tip, stops the timer and posts a hide message to the tip window.
    pub fn hide_tip(&self, id: u32) -> bool {
        if id != HIDE_ALL_ID && self.st.get().current_tip_id != id {
            return false;
        }
        self.upd(|state| state.current_tip_id = u32::MAX);
        self.timer.stop();
        self.upd(|state| state.shown = false);
        Self::post_msg_to_tipwin(TIPWIN_HIDE, 0, 0)
    }
}

impl MessageTarget for WinToolTipMgr {
    /// Dispatches the manager's messages: tip start, update, hide and hide-all, plus the timer tick.
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            MSG_TIP_START => {
                self.on_tip_start(m);
                true
            }
            MSG_TIMER_TICK => {
                self.on_timer_ticked();
                true
            }
            MSG_TIP_UPDATE => {
                self.on_tip_update(m);
                true
            }
            MSG_TIP_HIDE => {
                self.hide_tip(m.p1.trunc::<u32>());
                true
            }
            MSG_TIP_TEXT_COLOR | MSG_TIP_BACKGROUND_COLOR => {
                // The whole 64-bit p1 is compared with the zero-extended ID,
                // and p1 (the ID) is what is forwarded as the colour.
                if m.p1 != u64::from(self.st.get().current_tip_id) {
                    return true;
                }
                let t = if m.msg_type == MSG_TIP_TEXT_COLOR { TIPWIN_TEXT_COLOR } else { TIPWIN_BACKGROUND_COLOR };
                Self::post_msg_to_tipwin(t, m.p1, 0);
                true
            }
            MSG_TIP_HIDE_ALL => {
                m.p1 = u64::from(HIDE_ALL_ID);
                self.hide_tip(HIDE_ALL_ID);
                true
            }
            _ => false,
        }
    }
}

impl WinToolTipMgrInterface for WinToolTipMgr {
    /// Registers the seven messages with the message server, creates the tip window (font, ID `TIP_WINDOW_ID`, hidden) and adds it to the main window, then sets up the 750 ms timer. Without a window manager or main window it returns true and stays uninitialised. If the main window refuses the child, it shuts down and returns false.
    fn init(&self, font: Option<Rc<dyn FontInterface>>, margin_x: i8, margin_y: i8) -> bool {
        if self.st.get().inited {
            return true;
        }
        let Some(wm) = services::wm() else { return true };
        let Some(main) = wm.get_main_window() else { return true };
        if let Some(ms) = services::ms()
            && let Some(me) = self.as_target()
        {
            for t in REGISTERED_MESSAGES {
                ms.add_notification(&me, t);
            }
        }
        let tip = WinToolTip::new();
        tip.set_font(font, margin_x, margin_y);
        let as_win = tip.as_igzwin();
        let added = match as_win {
            Some(w) => {
                w.set_id(TIP_WINDOW_ID);
                w.hide_window();
                main.child_add(&w)
            }
            None => false,
        };
        drop(tip);
        if !added {
            WinToolTipMgrInterface::shutdown(self);
            return false;
        }
        self.timer.set_period(TIMER_PERIOD_MS);
        self.timer.set_resolution(TIMER_PERIOD_MS);
        self.timer.set_callback_function(Some(Box::new(WinToolTipMgr::static_tip_timer_callback)));
        self.upd(|state| state.inited = true);
        true
    }

    /// Stops the timer, unregisters the messages and deletes the tip window child from the main window.
    fn shutdown(&self) -> bool {
        if !self.st.get().inited {
            return true;
        }
        self.timer.stop();
        if let Some(ms) = services::ms()
            && let Some(me) = self.as_target()
        {
            for t in [
                MSG_TIMER_TICK,
                MSG_TIP_START,
                MSG_TIP_HIDE,
                MSG_TIP_UPDATE,
                MSG_TIP_TEXT_COLOR,
                MSG_TIP_BACKGROUND_COLOR,
                MSG_TIP_HIDE_ALL,
            ] {
                ms.remove_notification(&me, t);
            }
        }
        if let Some(wm) = services::wm()
            && let Some(main) = wm.get_main_window()
            && let Some(w) = main.get_child_window_from_id(TIP_WINDOW_ID)
        {
            main.child_delete(&w);
        }
        self.upd(|state| state.inited = false);
        true
    }
}

/// The manager inside a class-factory result.
pub fn as_tooltip_mgr(obj: &WinObject) -> Option<Rc<WinToolTipMgr>> {
    match obj {
        WinObject::ToolTipMgr(m) => Some(m.clone()),
        _ => None,
    }
}

/// Class factory that creates a new tip manager object.
// The class-factory table takes `fn() -> Option<WinObject>`; this factory cannot fail.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_tooltip_mgr() -> Option<WinObject> {
    Some(WinObject::ToolTipMgr(WinToolTipMgr::create_new_object()))
}

/// Registers the tip manager's class factory with the COM director.
pub fn register() {
    com::add_cls(CLSID_GZWIN_TOOLTIP_MGR, create_tooltip_mgr);
}

/// Object of WinToolTipMgr. The interface lookup: 583012557 WinToolTipMgrInterface and 1 (not its
/// MessageTarget face). AddRef/Release: Unknown's, no last-release action.
impl framework::Object for WinToolTipMgr {
    framework::interfaces! { WinToolTipMgr {
        dyn WinToolTipMgrInterface,
        dyn framework::Object,
    } }
}
