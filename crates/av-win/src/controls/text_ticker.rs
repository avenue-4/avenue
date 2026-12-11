//! A news ticker. Messages wait in a queue; one at a time becomes the current message and is typed, character by character, into the right edge of an offscreen buffer that scrolls left by `speed` pixels per step. A step ([`do_draw`]) runs from [`on_paint`] when more than `frequency` ms have passed on the ticker's timer. Every paint blits the buffer and invalidates the window, so the ticker keeps repainting. Messages on screen are tracked as spans (left and right in window coordinates) for clicks: a click runs the message's callback and posts its message. When the current message is fully typed, the next queued one becomes current; with an empty queue the last one repeats.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use framework::VariantValue;
use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::*;
use crate::ids;
use crate::message::{Message, msg};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

use super::text::{set_gz_win_font_id, set_gz_win_font_name};

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(-483456207, `CreateWinTextTicker`).
pub const CLSID_GZWIN_TEXT_TICKER: u32 = ids::CLSID_GZWIN_TEXT_TICKER;
/// Queries for interface ID `53414716` return `self`, since the ticker interface is the primary base.
pub const IID_IGZWINTEXTTICKER: u32 = ids::IID_IGZWINTEXTTICKER;

/// WinTextTicker ctor: `movabsq $0x3200000002, 0x1e8` → speed 2 px per step.
pub const DEFAULT_SPEED: u32 = 2;
/// … and frequency (`frequency`) 50 ms between steps.
pub const DEFAULT_FREQUENCY: u32 = 50;
/// Initialises the buffer with colour type 3.
pub const BUFFER_COLOR_TYPE: u32 = 3;
/// Sets the cursor to cursor 18 from the cursor manager, with `false` passed as the flag.
pub const CURSOR_ID: u32 = 18;
/// `AddMessageInternal` / advanceMessage: a span starts this far right of the
/// window (`GetW() + 20`); advanceMessage sets the pending pixels to -20, the
/// gap before the first character.
pub const SPAN_GAP: i32 = 20;
/// `TickerMessage` ctor: left (`left`) = 0xFFFE, right (`right`) = 0xFFFF.
pub const SPAN_LEFT_INIT: i32 = 0xFFFE;
pub const SPAN_RIGHT_INIT: i32 = 0xFFFF;
/// `TickerMessage` flags (`flags`) bit 0: `DoDraw` underlines the text (a line at
/// the buffer's last row in the text colour).
pub const MESSAGE_FLAG_UNDERLINE: u32 = 0x1;
/// `DoDraw`: Lock(0x8010) around the scrolling self-Blt.
pub const LOCK_BLT: u32 = 0x8010;
/// Init / `ClearQueue` / `DoDraw`: Lock(0x8001) around the fills.
pub const LOCK_FILL: u32 = 0x8001;
/// `DoDraw`: Lock(0x8004) around the underline `DrawLine`.
pub const LOCK_LINE: u32 = 0x8004;
/// `GetCurrentFrameworkCodePage()` returns 8 (UTF-8) on the Mac (`movl $8, %eax`).
pub const FRAMEWORK_CODE_PAGE: i32 = 8;
/// Timer units are milliseconds (4).
pub const TIMER_UNITS_MS: u32 = 4;

/// UI script property IDs (`ControlVocabularyWinTextTicker` and the common
/// vocabulary) read by `InterpretPropertiesWinTextTicker`.
pub mod prop {
    /// 0x1200 `speed` → `SetSpeed`.
    pub const SPEED: u32 = 4608;
    /// 0x1201 `frequency` → `SetFrequency`.
    pub const FREQUENCY: u32 = 4609;
    /// 0x1202 `message` (string) → `AddMessage` with the colours read so far.
    pub const MESSAGE: u32 = 4610;
    /// 0xF000 `font`
    pub const FONT: u32 = 61440;
    /// 0xF001 `bkgcolor` "(r,g,b)": background of the following messages.
    pub const BKG_COLOR: u32 = 61441;
    /// 0xF002 `forecolor` "(r,g,b)": text colour of the following messages.
    pub const FORE_COLOR: u32 = 61442;
}

/// `InterpretPropertiesWinTextTicker`: without a `font` property the font is
/// SystemFont(GetFontMappingID("main9")) (a short EngineString built inline:
/// size 5, "main", '9').
pub const DEFAULT_FONT_MAPPING: &str = "main9";

/// A function taking the message id and a context pointer, with its context
/// (`TickerMessage` `callback` and its context), as one closure.
pub type TickerCallback = Rc<dyn Fn(u32)>;

// ---------------------------------------------------------------------------
// TickerMessage
// ---------------------------------------------------------------------------

/// `TickerMessage`: one message, queued or on screen.
pub struct TickerMessage {
    /// ID handed out by `AddMessage` (`++lastID`)
    pub id: u32,
    /// style flags (bit 0 underline)
    pub flags: u32,
    /// the text, in the framework code page
    pub text: Vec<u8>,
    /// the ticker's font when added
    pub font: Option<Rc<dyn FontInterface>>,
    /// left edge of the span on screen, window coordinates
    pub left: Cell<i32>,
    /// right edge
    pub right: Cell<i32>,
    /// text colour (`DrawTextLine` colour, underline colour)
    pub color: u32,
    /// background colour (filled behind the text unless it is the
    /// buffer's transparent colour; `DrawTextLine`'s second colour)
    pub bg_color: u32,
    /// unused (`AddMessage` always passes 0)
    pub unused_38: u32,
    pub unused_3c: u32,
    /// the Message posted to `MS()` on click (type 0 = none)
    pub message: Message,
    /// the click callback and its context
    pub callback: Option<TickerCallback>,
}

impl TickerMessage {
    /// `TickerMessage::new(id, text, font, color, bg_color, flags, unused, unused,
    /// message, callback, context)`: `color` is the text colour (`color`), `bg_color`
    /// is the background (`bg_color`), `flags` sets the style flags (`flags`), and the
    /// unused arguments fill the two unused fields; the span is (0xFFFE, 0xFFFF);
    /// the message is copied when given, else zeroed.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u32,
        text: &str,
        font: Option<Rc<dyn FontInterface>>,
        color: u32,
        bg_color: u32,
        flags: u32,
        unused_a: u32,
        unused_b: u32,
        message: Option<&Message>,
        callback: Option<TickerCallback>,
    ) -> TickerMessage {
        TickerMessage {
            id,
            flags,
            text: text.as_bytes().to_vec(),
            font,
            left: Cell::new(SPAN_LEFT_INIT),
            right: Cell::new(SPAN_RIGHT_INIT),
            color,
            bg_color,
            unused_38: unused_a,
            unused_3c: unused_b,
            message: message.cloned().unwrap_or_default(),
            callback,
        }
    }
}

// ---------------------------------------------------------------------------
// Timer
// ---------------------------------------------------------------------------

/// The timer (part of the framework; ported here because the ticker is its only `Window`
/// user): `units` holds the units, `start` holds the start tick (0 = not running), and
/// `accumulated` holds the accumulated ticks. Ticks are milliseconds, here
/// [`crate::rz::clock_ms`].
pub struct Timer {
    units: Cell<u32>,
    start: Cell<u64>,
    accumulated: Cell<u64>,
}

impl Timer {
    /// A new timer starts stopped with nothing accumulated.
    pub fn new(units: u32) -> Timer {
        Timer { units: Cell::new(units), start: Cell::new(0), accumulated: Cell::new(0) }
    }

    fn ticks() -> u64 {
        u64::from(crate::rz::ticks_ms())
    }

    /// `GetUnits`
    pub fn get_units(&self) -> u32 {
        self.units.get()
    }

    /// `SetUnits`: also resets.
    pub fn set_units(&self, units: u32) {
        self.units.set(units);
        self.start.set(0);
        self.accumulated.set(0);
    }

    /// Reset
    pub fn reset(&self) {
        self.start.set(0);
        self.accumulated.set(0);
    }

    /// `IsTimerRunning`: start != 0
    pub fn is_timer_running(&self) -> bool {
        self.start.get() != 0
    }

    /// `GetElapsedTime()`: accumulated (+ now - start while running), in the
    /// units: 3 → ×1000, 4 → as is, 5 → /1000, 6 → /60000, others 0; the low
    /// 32 bits.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut t = self.accumulated.get();
        if self.start.get() != 0 {
            t = t.wrapping_sub(self.start.get()).wrapping_add(Self::ticks());
        }
        let v = match self.units.get() {
            3 => t.wrapping_mul(1000),
            4 => t,
            5 => t / 1000,
            6 => t / 60000,
            _ => 0,
        };
        v.trunc::<u32>()
    }

    /// Restart: start = now, accumulated = 0.
    pub fn restart(&self) {
        self.start.set(Self::ticks());
        self.accumulated.set(0);
    }

    /// Start: start = now.
    pub fn start(&self) {
        self.start.set(Self::ticks());
    }

    /// Stop: accumulated += now - start; not running.
    pub fn stop(&self) {
        if self.start.get() != 0 {
            let d = Self::ticks().wrapping_sub(self.start.get());
            self.accumulated.set(self.accumulated.get().wrapping_add(d));
            self.start.set(0);
        }
    }
}

// ---------------------------------------------------------------------------
// Character lengths (string utilities the ticker calls)
// ---------------------------------------------------------------------------

/// `GetCurrentFrameworkCodePage()`: 8 (UTF-8) on the Mac.
pub fn get_current_framework_code_page() -> i32 {
    FRAMEWORK_CODE_PAGE
}

/// `GetCurrentSystemCodePage()`: `atoi` of what follows '.' in the C library
/// locale (`setlocale(LC_ALL`, "") when it was "C"), cached. The Mac's locale
/// codesets ("UTF-8", "ISO8859-1", …) start with a letter, so the result is
/// always 0 there; without a '.' the cache keeps its 0.
pub fn get_current_system_code_page() -> i32 {
    0
}

/// MBCSIsLeadByte(char, codePage): 932 → 0x81..0x9F or 0xE0..0xFC; 936 →
/// 0xA1..0xFC; 949 → 0xB0..0xC8; 950 → 0x81..0xFE; others false.
pub fn mbcs_is_lead_byte(c: u8, code_page: i32) -> bool {
    match code_page {
        932 => c.wrapping_add(0x7F) < 0x1F || c.wrapping_add(0x20) < 0x1D,
        936 => c.wrapping_add(0x5F) < 0x5C,
        949 => c.wrapping_add(0x50) < 0x19,
        950 => c > 0x80 && c != 0xFF,
        _ => false,
    }
}

/// The UTF-8 branch of `GetCharLength`: 1 for ASCII, a non-lead byte
/// (outside 0xC0..0xFD) or a second byte that is not a continuation byte;
/// else 2..6 by the lead byte. The original reads the second byte even when
/// `len` is 1; a missing byte reads as 0 here.
fn utf8_char_length(text: &[u8]) -> u32 {
    let c = text.first().copied().unwrap_or(0);
    if c < 0x80 {
        return 1;
    }
    if c.wrapping_add(0x40) > 0x3D {
        return 1;
    }
    let d = text.get(1).copied().unwrap_or(0);
    if !(0x80..=0xBF).contains(&d) {
        return 1;
    }
    if c < 0xE0 {
        2
    } else if c < 0xF0 {
        3
    } else if c < 0xF8 {
        4
    } else if c < 0xFC {
        5
    } else {
        6
    }
}

/// GetCharLength(const void* text, unsigned len, int codePage): the byte
/// length of the character at `text`. 0 for an empty string; code page -2 is
/// UTF-8; -1 is the system code page; 0 and 16 are single-byte; 8 is UTF-8;
/// anything else is 1 + `MBCSIsLeadByte`.
pub fn get_char_length(text: &[u8], len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    if code_page == -2 {
        return utf8_char_length(text);
    }
    let cp = if code_page == -1 { get_current_system_code_page() } else { code_page };
    if cp | 0x10 == 0x10 {
        return 1;
    }
    if cp == 8 {
        return utf8_char_length(text);
    }
    1 + u32::from(mbcs_is_lead_byte(text.first().copied().unwrap_or(0), cp))
}

// ---------------------------------------------------------------------------
// WinTextTickerInterface
// ---------------------------------------------------------------------------

/// The text ticker interface, implemented by the text ticker control.
pub trait WinTextTickerInterface {
    /// Adds a message with a callback: the message ID, 0 without a font.
    /// The arguments are the text, colour, background, flags, the callback, and its
    ///     context.
    fn add_message_with_callback(
        &self,
        text: &str,
        color: u32,
        bg_color: u32,
        flags: u32,
        callback: Option<TickerCallback>,
    ) -> u32;
    /// Adds a message with an optional click message.
    fn add_message(&self, text: &str, color: u32, bg_color: u32, flags: u32, message: Option<&Message>) -> u32;
    /// Removes a queued message by ID; only queued messages can be removed.
    fn remove_message(&self, id: u32) -> bool;
    /// Clears the queue.
    fn clear_queue(&self) -> bool;
    /// Sets the font.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    /// Sets the speed.
    fn set_speed(&self, speed: u32);
    /// Sets the frequency.
    fn set_frequency(&self, frequency: u32);
    /// Gets the speed.
    fn get_speed(&self) -> u32;
    /// Gets the frequency.
    fn get_frequency(&self) -> u32;
    /// Returns the window view of this control.
    fn as_igz_win(&self) -> &dyn WinInterface;
}
framework::interface_id!(dyn WinTextTickerInterface = IID_IGZWINTEXTTICKER);

// ---------------------------------------------------------------------------
// WinTextTicker
// ---------------------------------------------------------------------------

/// Plain-data scalar state of the ticker.
#[derive(Clone, Copy, Debug)]
struct TickerState {
    /// Pixels scrolled in since the current character was drawn.
    pending: i32,
    /// Flags of the current message.
    cur_flags: u32,
    /// Code page for `GetCharLength` (set by init).
    code_page: i32,
    /// The next character of the current message, as a byte offset (None = null).
    cursor: Option<usize>,
    /// Last message ID handed out.
    last_id: u32,
    /// Colour / background of the current message.
    cur_colors: (u32, u32),
    /// Pixels per step.
    speed: u32,
    /// Milliseconds between steps.
    frequency: u32,
}

impl Default for TickerState {
    fn default() -> Self {
        TickerState {
            pending: 0,
            cur_flags: 0,
            code_page: 0,
            cursor: None,
            last_id: 0,
            cur_colors: (0, 0),
            speed: DEFAULT_SPEED,
            frequency: DEFAULT_FREQUENCY,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TickerState>();
};

/// WinTextTicker (CLSID -483456207).
pub struct WinTextTicker {
    pub win: Window,
    /// time since the last step
    timer: Timer,
    /// Scalar state (plain `Send + Sync` data).
    st: Cell<TickerState>,
    /// the offscreen strip (`GS()->CreateBuffer`)
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// list iterator to the current span; None = `end()` (Init points
    /// it at the list head, the ctor leaves it null)
    current: RefCell<Option<Rc<TickerMessage>>>,
    /// font (SetFont): new messages and their widths
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// font of the current message
    cur_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// the spans on screen, oldest first
    spans: RefCell<VecDeque<Rc<TickerMessage>>>,
    /// messages waiting
    queue: RefCell<VecDeque<Rc<TickerMessage>>>,
}

impl WinTextTicker {
    /// Read-modify-write of the `Copy` state; no borrow is held afterwards.
    fn upd(&self, f: impl FnOnce(&mut TickerState)) {
        let mut s = self.st.get();
        f(&mut s);
        self.st.set(s);
    }

    /// Creates the ticker with a millisecond timer, empty lists, speed 2 and frequency 50, and a buffer created by the graphics service.
    pub fn new() -> WinTextTicker {
        let t = WinTextTicker {
            win: Window::new(),
            timer: Timer::new(TIMER_UNITS_MS),
            st: Cell::new(TickerState::default()),
            buffer: RefCell::new(None),
            current: RefCell::new(None),
            font: RefCell::new(None),
            cur_font: RefCell::new(None),
            spans: RefCell::new(VecDeque::new()),
            queue: RefCell::new(VecDeque::new()),
        };
        // The original calls GS() without a null check.
        if let Some(gs) = services::gs() {
            *t.buffer.borrow_mut() = gs.create_buffer();
        }
        t
    }

    /// The offscreen buffer.
    pub fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }
    /// The pending pixels.
    pub fn pending(&self) -> i32 {
        self.st.get().pending
    }
    /// The current span, None for `end()`.
    pub fn current(&self) -> Option<Rc<TickerMessage>> {
        self.current.borrow().clone()
    }
    /// The next character offset.
    pub fn cursor(&self) -> Option<usize> {
        self.st.get().cursor
    }
    /// The spans on screen, oldest first.
    pub fn spans(&self) -> Vec<Rc<TickerMessage>> {
        self.spans.borrow().iter().cloned().collect()
    }
    /// The queued messages, next first.
    pub fn queued(&self) -> Vec<Rc<TickerMessage>> {
        self.queue.borrow().iter().cloned().collect()
    }
    /// The code page.
    pub fn code_page(&self) -> i32 {
        self.st.get().code_page
    }
    /// The current message's font (`cur_font`), flags (`cur_flags`) and
    /// colours.
    pub fn current_style(&self) -> (Option<Rc<dyn FontInterface>>, u32, (u32, u32)) {
        (self.cur_font.borrow().clone(), self.st.get().cur_flags, self.st.get().cur_colors)
    }
    /// The ticker's `Timer`.
    pub fn timer(&self) -> &Timer {
        &self.timer
    }

    /// One scroll step.
    /// 1. Scroll: blit the buffer leftward by `speed` pixels, then fill the vacated right-hand columns with the fill colour.
    /// 2. Add `speed` to the pending pixels, shift the spans, and advance to the next message if there are no spans.
    /// 3. For the current message: if it has no character or its text is exhausted, advance and stop. Otherwise draw its background (unless it is the transparent colour) over the last `pending` columns, draw the underline, and, when `pending` > 0, draw the next character at x = W - pending using the current font inside the buffer's font-use lock. If `pending` is at least the ticker font's advance, subtract the advance and move on to the next character.
    ///    Guarded cases: with no buffer there is no step; with no current span (both lists empty) the step stops after step 2; with no current or ticker font the drawing call is skipped. A character whose UTF-8 length runs past the text is clamped to the text. When the buffer has no transparent colour, the value compared against is filled in rather than left uninitialised.
    pub fn do_draw(&self) {
        let Some(buffer) = self.buffer.borrow().clone() else { return };
        let w = buffer.width().cast_signed();
        let h = buffer.height().cast_signed();
        let speed = self.st.get().speed.cast_signed();
        let dst = Rect::new(0, 0, w.wrapping_sub(speed), h);
        let src = Rect::new(speed, 0, w, h);
        if buffer.lock(LOCK_BLT) {
            buffer.blt(buffer.as_ref(), &src, &dst, None);
            buffer.unlock(LOCK_BLT);
        }
        if buffer.lock(LOCK_FILL) {
            let native = self.get_fill_color_native();
            let r = Rect::new(w.wrapping_sub(self.st.get().speed.cast_signed()), 0, w, h);
            buffer.fill(native, &r, None);
            buffer.unlock(LOCK_FILL);
        }
        self.upd(|s| s.pending = self.st.get().pending.wrapping_add(self.st.get().speed.cast_signed()));
        self.shift_spans();
        if self.spans.borrow().is_empty() {
            self.advance_message();
        }
        let cur = self.current.borrow().clone();
        let Some(msg) = cur else { return };
        let len = msg.text.len();
        let pos = match self.st.get().cursor {
            Some(p) if p < len => p,
            _ => {
                self.advance_message();
                return;
            }
        };
        let tc = buffer.get_transparent_color();
        if tc != Some(msg.bg_color) && buffer.lock(LOCK_FILL) {
            let r = Rect::new(w.wrapping_sub(self.st.get().pending), 0, w, h);
            buffer.fill(msg.bg_color, &r, None);
            buffer.unlock(LOCK_FILL);
        }
        if self.st.get().cur_flags & MESSAGE_FLAG_UNDERLINE != 0 && buffer.lock(LOCK_LINE) {
            let x1 = w.wrapping_sub(self.st.get().pending);
            let y = h.wrapping_sub(1);
            buffer.draw_line(x1, y, w, y, self.st.get().cur_colors.0, 1);
            buffer.unlock(LOCK_LINE);
        }
        if self.st.get().pending <= 0 {
            return;
        }
        let cur_font = self.cur_font.borrow().clone();
        if let Some(f) = cur_font.as_ref() {
            // Calls `get_font_color` here and drops the result.
            let _ = f.get_font_color();
        }
        let rest = &msg.text[pos..];
        let clen = get_char_length(rest, (len - pos).trunc::<u32>(), self.st.get().code_page) as usize;
        let ch = &rest[..clen.min(rest.len())];
        if let Some(f) = cur_font.as_ref()
            && f.lock_surface_for_font_use(&buffer)
        {
            let x = w.wrapping_sub(self.st.get().pending);
            let (c, bg) = self.st.get().cur_colors;
            f.draw_text_line(&buffer, x, 0, ch, c, bg, None, None);
            f.unlock_surface_for_font_use(&buffer);
        }
        let font = self.font.borrow().clone();
        let Some(font) = font else { return };
        let adv = font.get_advance_width(ch);
        let pending = self.st.get().pending;
        if pending < adv {
            return;
        }
        self.upd(|s| s.pending = pending.wrapping_sub(adv));
        self.upd(|s| s.cursor = Some(pos + clen));
    }

    /// Moves every span left by `speed`. A span whose right edge becomes negative is removed; if it is the current one, the message is advanced first. The walk takes the next node before any removal, so a span appended by advancing is visited unless the removed span was the last one.
    pub fn shift_spans(&self) {
        if self.spans.borrow().is_empty() {
            return;
        }
        let mut node = self.spans.borrow().front().cloned();
        while let Some(m) = node {
            let speed = self.st.get().speed.cast_signed();
            m.left.set(m.left.get().wrapping_sub(speed));
            let right = m.right.get().wrapping_sub(speed);
            m.right.set(right);
            let next = {
                let s = self.spans.borrow();
                let i = s.iter().position(|x| Rc::ptr_eq(x, &m));
                i.and_then(|i| s.get(i + 1).cloned())
            };
            if right < 0 {
                let is_current = self.current.borrow().as_ref().is_some_and(|c| Rc::ptr_eq(c, &m));
                if is_current {
                    self.advance_message();
                }
                let pos = self.spans.borrow().iter().position(|x| Rc::ptr_eq(x, &m));
                if let Some(pos) = pos {
                    let removed = self.spans.borrow_mut().remove(pos);
                    drop(removed);
                }
            }
            node = next;
        }
    }

    /// Fetches the next queued message (see [`get_next_message`]). If there are no spans afterwards, the cursor is cleared and the current position is set to the end. Otherwise the newest span becomes current: it supplies the font, flags and colours, the cursor starts at its first character, its span is reset to start just right of the window (window width plus 20) and span its font's string width, and pending pixels are set to -20.
    pub fn advance_message(&self) {
        self.get_next_message();
        if self.spans.borrow().is_empty() {
            self.upd(|s| s.cursor = None);
            *self.current.borrow_mut() = None;
            return;
        }
        let msg = self.spans.borrow().back().cloned().expect("not empty");
        *self.current.borrow_mut() = Some(msg.clone());
        *self.cur_font.borrow_mut() = msg.font.clone();
        self.upd(|s| s.cur_flags = msg.flags);
        self.upd(|s| s.cur_colors = (msg.color, msg.bg_color));
        self.upd(|s| s.cursor = Some(0));
        msg.left.set(self.get_w().wrapping_add(SPAN_GAP));
        let font = self.cur_font.borrow().clone();
        // The original calls the current font without a null check.
        let sw = font.map_or(0, |f| f.get_string_width(&msg.text));
        msg.right.set(sw.wrapping_add(self.get_w()).wrapping_add(SPAN_GAP));
        self.upd(|s| s.pending = -SPAN_GAP);
    }

    /// Passes the queue's first message to [`add_message_internal`].
    pub fn get_next_message(&self) {
        let m = self.queue.borrow_mut().pop_front();
        if let Some(m) = m {
            self.add_message_internal(Some(m));
        }
    }

    /// Adds a message as a span starting just right of the window (window width plus 20) and extending the ticker font's string width plus 20. If no current font is set, the message's style becomes the current style.
    pub fn add_message_internal(&self, msg: Option<Rc<TickerMessage>>) {
        let Some(msg) = msg else { return };
        msg.left.set(self.get_w().wrapping_add(SPAN_GAP));
        let w = self.get_w();
        let font = self.font.borrow().clone();
        // The original calls the ticker font without a null check.
        let sw = font.map_or(0, |f| f.get_string_width(&msg.text));
        msg.right.set(w.wrapping_add(sw).wrapping_add(SPAN_GAP));
        self.spans.borrow_mut().push_back(msg.clone());
        if self.cur_font.borrow().is_some() {
            return;
        }
        *self.cur_font.borrow_mut() = msg.font.clone();
        self.upd(|s| s.cur_flags = msg.flags);
        self.upd(|s| s.cur_colors = (msg.color, msg.bg_color));
    }

    fn queue_message(&self, msg: TickerMessage) -> u32 {
        let id = msg.id;
        self.queue.borrow_mut().push_back(Rc::new(msg));
        id
    }

    fn next_id(&self) -> u32 {
        let id = self.st.get().last_id.wrapping_add(1);
        self.upd(|s| s.last_id = id);
        id
    }

    /// Shuts down without checking the init flag: clears the queue, empties the span list, releases the font and buffer, then shuts down the base window.
    fn shutdown_impl(&self) -> bool {
        self.clear_queue();
        loop {
            let m = self.spans.borrow_mut().pop_front();
            match m {
                Some(m) => drop(m),
                None => break,
            }
        }
        let f = self.font.borrow_mut().take();
        drop(f);
        let b = self.buffer.borrow_mut().take();
        drop(b);
        base::shutdown(self)
    }
}

impl Default for WinTextTicker {
    fn default() -> Self {
        Self::new()
    }
}

/// `new WinTextTicker()`.
pub fn new_text_ticker() -> Rc<WinTextTicker> {
    win::finish_new(WinTextTicker::new())
}

impl WinTextTickerInterface for WinTextTicker {
    fn add_message_with_callback(
        &self,
        text: &str,
        color: u32,
        bg_color: u32,
        flags: u32,
        callback: Option<TickerCallback>,
    ) -> u32 {
        let font = self.font.borrow().clone();
        let Some(font) = font else { return 0 };
        let id = self.next_id();
        self.queue_message(TickerMessage::new(id, text, Some(font), color, bg_color, flags, 0, 0, None, callback))
    }

    fn add_message(&self, text: &str, color: u32, bg_color: u32, flags: u32, message: Option<&Message>) -> u32 {
        let font = self.font.borrow().clone();
        let Some(font) = font else { return 0 };
        let id = self.next_id();
        self.queue_message(TickerMessage::new(id, text, Some(font), color, bg_color, flags, 0, 0, message, None))
    }

    /// The first queued message with the ID is unlinked and deleted.
    fn remove_message(&self, id: u32) -> bool {
        let pos = self.queue.borrow().iter().position(|m| m.id == id);
        match pos {
            Some(pos) => {
                let m = self.queue.borrow_mut().remove(pos);
                drop(m);
                true
            }
            None => false,
        }
    }

    /// Deletes every queued message and every span, then (with a buffer)
    /// fills the whole buffer with the fill colour inside Lock(0x8001). The
    /// current span, cursor and current font are left as they were.
    fn clear_queue(&self) -> bool {
        loop {
            let m = self.queue.borrow_mut().pop_front();
            match m {
                Some(m) => drop(m),
                None => break,
            }
        }
        loop {
            let m = self.spans.borrow_mut().pop_front();
            match m {
                Some(m) => drop(m),
                None => break,
            }
        }
        let buffer = self.buffer.borrow().clone();
        if let Some(b) = buffer
            && b.lock(LOCK_FILL)
        {
            let native = self.get_fill_color_native();
            b.fill_all(native, None);
            b.unlock(LOCK_FILL);
        }
        true
    }

    /// `AddRef` new, Release old, store (no identity test). Always true.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        let old = self.font.replace(font);
        drop(old);
        true
    }

    fn set_speed(&self, speed: u32) {
        self.upd(|s| s.speed = speed);
    }

    fn set_frequency(&self, frequency: u32) {
        self.upd(|s| s.frequency = frequency);
    }

    fn get_speed(&self) -> u32 {
        self.st.get().speed
    }

    fn get_frequency(&self) -> u32 {
        self.st.get().frequency
    }

    fn as_igz_win(&self) -> &dyn WinInterface {
        self
    }
}

impl WinInterface for WinTextTicker {
    // Checks the ticker interface ID first, returning `self`; otherwise defers to the base window's lookup.
    crate::win_interface_ids! { WinTextTicker { dyn WinTextTickerInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::TextTicker(self))
    }
    crate::impl_win_plumbing!(win);

    /// Does nothing if already initialised. Otherwise resets pending pixels to 0, restarts the timer, sets the height to the font's character height, and initialises the buffer at the drawing-target size with colour type 3. If buffer initialisation fails, Init returns false without initialising the base window. Sets the transparency to the default colour `144064364` and fills the buffer with the fill colour under the font-use lock. Sets current to the end, sets cursor 18 (not forced), applies the framework's code page, then initialises the base window.
    /// A missing font, colour manager or cursor manager is skipped rather than dereferenced; Init fails without a buffer.
    fn init(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.upd(|s| s.pending = 0);
        self.timer.restart();
        let font = self.font.borrow().clone();
        if let Some(f) = font {
            let h = f.char_height(&[]);
            self.set_h(h);
        }
        let buffer = self.buffer.borrow().clone();
        let Some(buffer) = buffer else { return false };
        let a = self.win.area_to_draw_to();
        let (bw, bh) = (a.right.wrapping_sub(a.left), a.bottom.wrapping_sub(a.top));
        if !buffer.init(bw.cast_unsigned(), bh.cast_unsigned(), BUFFER_COLOR_TYPE) {
            return false;
        }
        if let Some(wcm) = services::wcm() {
            buffer.set_transparency(wcm.default_color(ids::SYSTEM_COLOR_PRIVATE_BUFFER_TRANSPARENT.cast_signed()));
        }
        if buffer.lock(LOCK_FILL) {
            let native = self.get_fill_color_native();
            buffer.fill_all(native, None);
            buffer.unlock(LOCK_FILL);
        }
        *self.current.borrow_mut() = None;
        let cursor = self.win.wm().and_then(|m| m.get_cursor_manager()).and_then(|cm| cm.get_cursor(CURSOR_ID));
        self.set_cursor(cursor, false);
        self.upd(|s| s.code_page = get_current_framework_code_page());
        base::init(self)
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Captions are ignored: this ticker sets no caption, and the base window's caption is not set either.
    fn set_caption(&self, _caption: &str) {}

    /// Runs a scroll step when more than `frequency` ms have passed on the timer (an unsigned comparison), restarting the timer. Then blits the buffer's full area to the drawing target area and invalidates the window so it repaints.
    fn on_paint(&self) -> bool {
        if self.timer.get_elapsed_time() > self.st.get().frequency {
            self.do_draw();
            self.timer.restart();
        }
        let dc = self.win.draw_context_ref();
        let buffer = self.buffer.borrow().clone();
        if let (Some(dc), Some(b)) = (dc, buffer) {
            let src = b.get_buffer_area();
            dc.blt(&b, &src, &self.win.area_to_draw_to());
        }
        self.invalidate_self();
        true
    }

    /// On a left click, the first span with left <= x < right runs its callback with its id and context. If the message's type is not 0, its message is posted to the message service. Always returns true.
    fn on_mouse_down_l(&self, x: i32, _y: i32, _flags: u32) -> bool {
        if self.spans.borrow().is_empty() {
            return true;
        }
        let hit = self.spans.borrow().iter().find(|m| m.left.get() <= x && m.right.get() > x).cloned();
        let Some(m) = hit else { return true };
        if let Some(cb) = m.callback.as_ref() {
            cb(m.id);
        }
        if m.message.msg_type != 0
            && let Some(ms) = services::ms()
        {
            ms.message_post(m.message.clone());
        }
        true
    }

    /// `send_msg5(notification target, 5, key, flags, 0)`; false without a target
    /// (the send rejects null).
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => self.send_msg5(&t, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// `SendMsg(notificationTarget, 6, key, flags, 0)`.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => self.send_msg5(&t, msg::KEY_UP, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }
}

impl Drop for WinTextTicker {
    /// ~WinTextTicker: Shutdown (direct call), then the lists, the timer
    /// and Window.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

/// The concrete [`WinTextTicker`] behind a window, when the window is one.
pub fn as_text_ticker(w: &dyn WinInterface) -> Option<&WinTextTicker> {
    crate::win_class_as!(w, TextTicker)
}

/// Creates a new text ticker as a `Window` object.
// The factory signature handed to `com::add_cls` returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_text_ticker() -> Option<WinObject> {
    Some(WinObject::Win(new_text_ticker()))
}

/// Registers the class ID `-483456207` with the factory, and maps interface ID `53414716` to this control's property interpreter.
pub fn register() {
    com::add_cls(CLSID_GZWIN_TEXT_TICKER, create_text_ticker);
    script_props::register_interpreter(IID_IGZWINTEXTTICKER, interpret_properties);
}

/// `GS()->ConvertRGBValueToNative` (0 without a graphic system).
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Applies properties in the pre pass only. `speed` and `frequency` are set. `font` is either an ID (sets the system font for that ID and the `Window` font) or a name (only the `Window` font is set; the ticker font is left alone). Without `font`, the system font for the 'main9' mapping is used.
/// Then the params are applied in order: `forecolor` and `bkgcolor` strings set the colours (initially 0xFFFFFFFF and 0) for the following `message` strings, each added with the text, colour, background, 0 and no callback. Colours are parsed as `(r,g,b)` without checking the result, so components that fail to parse keep their last parsed values (0 at first).
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(ticker) = as_text_ticker(win.as_win()) else { return };
    if !pre {
        return;
    }
    if let Some(v) = script_props::get_property_u32(params, prop::SPEED) {
        ticker.set_speed(v);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::FREQUENCY) {
        ticker.set_frequency(v);
    }
    if let Some(id) = script_props::get_property_u32(params, prop::FONT) {
        let font = services::wcm().and_then(|w| w.system_font(id.cast_signed()));
        ticker.set_font(font);
        set_gz_win_font_id(win.as_win(), id, 0);
    } else if let Some(name) = script_props::get_property_string(params, prop::FONT) {
        set_gz_win_font_name(win.as_win(), name, 0);
    } else {
        let wcm = services::wcm();
        let id = wcm.as_ref().map_or(0, |w| w.get_font_mapping_id(DEFAULT_FONT_MAPPING));
        let font = wcm.and_then(|w| w.system_font(id));
        ticker.set_font(font);
    }
    let mut color: u32 = 0xFFFF_FFFF;
    let mut bg_color: u32 = 0;
    let mut rgb = [0i32; 3];
    let scan = |s: &str, rgb: &mut [i32; 3]| {
        for (k, v) in script_props::scan_ints(s).into_iter().take(3).enumerate() {
            rgb[k] = v;
        }
    };
    for (id, v) in params {
        match *id {
            prop::MESSAGE => {
                if let Some(VariantValue::String(s)) = v {
                    ticker.add_message(s, color, bg_color, 0, None);
                }
            }
            prop::FORE_COLOR => {
                if let Some(VariantValue::String(s)) = v {
                    scan(s, &mut rgb);
                    color = gs_native(rgb[0].trunc::<u8>(), rgb[1].trunc::<u8>(), rgb[2].trunc::<u8>());
                }
            }
            prop::BKG_COLOR => {
                if let Some(VariantValue::String(s)) = v {
                    scan(s, &mut rgb);
                    bg_color = gs_native(rgb[0].trunc::<u8>(), rgb[1].trunc::<u8>(), rgb[2].trunc::<u8>());
                }
            }
            _ => {}
        }
    }
}
