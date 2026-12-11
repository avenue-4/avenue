//! Functions the value controls (slider, scrollbars, spinner, line input)
//! call that live outside their own classes. Each is a port of the original
//! function named in its doc comment; they are kept here (not in the core)
//! so this module can be merged on its own. Candidates to move:
//!
//! - the non-virtual Window helpers `SetCapture`, `AmCapturing`,
//!   `ReleaseCapture`, `GetFocus`, `GetCursorManager`, `get_init_flag`;
//! - Timer (framework, Mac build over `SDL_GetTicks`);
//! - `DrawRaisedRect`, `Draw3DRectangleOutline`, `DrawRectangleOutline`
//!   (Graphic/DrawSupport/DrawBufferExtra);
//! - `GetCharLength`, `GetPreviousCharLength`, `MBCSIsLeadByte`,
//!   `GetCurrentFrameworkCodePage` (framework text utilities);
//! - the static helpers of LegacyControl (`LoadBuffer`,
//!   `SetResourceKeyParam`, `SetWinImage`, `SetWinFont`) and the
//!   `sscanf("{%x,%x}")` the image properties use;
//! - `LM()->GetLanguageUtility(0)` (LanguageUtility) for the
//!   spinner's number formatting.
//!
//! Arithmetic that the original does on 32-bit registers wraps like x86;
//! the `cvttss2si*` helpers reproduce the "integer indefinite" result
//! (0x80000000) of out-of-range float to int conversions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use crate::draw::{BufferInterface, DrawContextInterface};
use crate::flags::INITIALIZED;
use crate::message::msg;
use crate::rz::{self, CursorManager};
use crate::win::{WinInterface, WinRef};

// ---------------------------------------------------------------------------
// Window non-virtual helpers
// ---------------------------------------------------------------------------

/// Makes this window the mouse-capture target, via the window manager.
pub fn set_capture(this: &dyn WinInterface) -> bool {
    let Some(m) = this.win().wm() else { return false };
    let Some(me) = this.win().this() else { return false };
    m.set_capture(Some(&me))
}

/// Reports whether this window is the window manager's current capture target.
pub fn am_capturing(this: &dyn WinInterface) -> bool {
    let h = this.win().handle();
    this.win().wm().and_then(|m| m.get_capture()).is_some_and(|c| c.win().handle() == h)
}

/// Asks the window manager to release mouse capture from this window.
pub fn release_capture(this: &dyn WinInterface) -> bool {
    let Some(m) = this.win().wm() else { return false };
    let Some(me) = this.win().this() else { return false };
    m.release_capture(Some(&me))
}

/// Returns the window that currently has focus, as reported by the window manager.
pub fn get_focus(this: &dyn WinInterface) -> Option<WinRef> {
    this.win().wm().and_then(|m| m.get_focus())
}

/// Returns the cursor manager held by the window manager.
pub fn get_cursor_manager(this: &dyn WinInterface) -> Option<Rc<CursorManager>> {
    this.win().wm().and_then(|m| m.get_cursor_manager())
}

/// Reads the init flag (bit `0x4000`) through the window's flag accessor.
pub fn get_init_flag(this: &dyn WinInterface) -> bool {
    this.get_flag(INITIALIZED)
}

/// Sends a message to the notification target using the raw target field.
/// A null target is dropped because the window validity check fails; that is the `None` case here.
pub fn send_to_notification_target(this: &dyn WinInterface, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
    match this.win().notification_target() {
        Some(t) => this.send_msg5(&t, msg_type, p1, p2, p3),
        None => false,
    }
}

/// `SendMsg(notificationTarget, 3, code, GetID(), 0)`: the `OnCommand`
/// notification every value control sends (code and ID zero-extended).
pub fn send_command(this: &dyn WinInterface, code: u32) -> bool {
    let id = this.get_id();
    send_to_notification_target(this, msg::COMMAND, u64::from(code), u64::from(id), 0)
}

// ---------------------------------------------------------------------------
// x86 conversions
// ---------------------------------------------------------------------------

pub use framework::x86::cvttss2si;

use framework::cast::*;
pub use framework::x86::cvttss2si64;

// ---------------------------------------------------------------------------
// Timer
// ---------------------------------------------------------------------------

/// Timer unit constants. Elapsed-time conversion switches on `units - 3`.
pub mod timer_units {
    /// ticks * 1000
    pub const MICROSECONDS: u32 = 3;
    /// ticks as they are
    pub const MILLISECONDS: u32 = 4;
    /// ticks / 1000
    pub const SECONDS: u32 = 5;
    /// ticks / 60000
    pub const MINUTES: u32 = 6;
}

/// Timer state for the Mac build: units, the start tick (0 = stopped), and the accumulated time.
/// Ticks are milliseconds from `SDL_GetTicks()`, here [`rz::clock_ms`]. A start tick of 0 reads as
/// "not running", as in the original.
pub struct Timer {
    units: Cell<u32>,
    start: Cell<u64>,
    accumulated: Cell<u64>,
}

impl Timer {
    /// A new timer starts stopped, with nothing accumulated.
    pub fn new(units: u32) -> Self {
        Self { units: Cell::new(units), start: Cell::new(0), accumulated: Cell::new(0) }
    }

    fn ticks() -> u64 {
        u64::from(rz::ticks_ms())
    }

    /// `GetElapsedTime()` const: accumulated plus the running interval,
    /// converted to the units; unknown units give 0.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut t = self.accumulated.get();
        if self.start.get() != 0 {
            t = t.wrapping_sub(self.start.get()).wrapping_add(Self::ticks());
        }
        let v = match self.units.get() {
            timer_units::MICROSECONDS => t.wrapping_mul(1000),
            timer_units::MILLISECONDS => t,
            timer_units::SECONDS => t / 1000,
            timer_units::MINUTES => t / 60000,
            _ => 0,
        };
        v.trunc::<u32>()
    }

    /// `Restart()`: start now, nothing accumulated.
    pub fn restart(&self) {
        self.start.set(Self::ticks());
        self.accumulated.set(0);
    }

    /// `Start()`
    pub fn start(&self) {
        self.start.set(Self::ticks());
    }

    /// `Stop()`: adds the running interval to the accumulated time.
    pub fn stop(&self) {
        if self.start.get() != 0 {
            let d = Self::ticks().wrapping_sub(self.start.get());
            self.accumulated.set(self.accumulated.get().wrapping_add(d));
            self.start.set(0);
        }
    }

    /// `Reset()`
    pub fn reset(&self) {
        self.start.set(0);
        self.accumulated.set(0);
    }

    /// `IsTimerRunning()` const
    pub fn is_timer_running(&self) -> bool {
        self.start.get() != 0
    }

    /// `GetUnits()` const
    pub fn get_units(&self) -> u32 {
        self.units.get()
    }

    /// Stores `v` converted to ticks (ms) as the accumulated time. The start tick is left alone.
    /// The conversion switches on `units - 2`: 2 -> `v / 1_000_000`, 3 -> `v / 1000`, 4 -> `v`, 5 -> `v * 1000`, 6 -> `v * 60000`. Other units store nothing.
    pub fn set_elapsed_time(&self, v: u64) {
        let ticks = match self.units.get() {
            2 => v / 1_000_000,
            timer_units::MICROSECONDS => v / 1000,
            timer_units::MILLISECONDS => v,
            timer_units::SECONDS => v.wrapping_mul(1000),
            timer_units::MINUTES => v.wrapping_mul(60000),
            _ => return,
        };
        self.accumulated.set(ticks);
    }

    /// Changing units also clears the start tick and the accumulated time, which stops the timer.
    pub fn set_units(&self, units: u32) {
        self.units.set(units);
        self.start.set(0);
        self.accumulated.set(0);
    }
}

// ---------------------------------------------------------------------------
// DrawSupport
// ---------------------------------------------------------------------------

/// DrawRaisedRect(DrawContextInterface*, const IntRect&, uint32 color, bool
/// raised, bool): splits the colour into r, g, b (the second bool is not
/// forwarded) and calls [`draw_raised_rect_rgb`].
pub fn draw_raised_rect(dc: &dyn DrawContextInterface, rect: &Rect, color: u32, raised: bool) {
    draw_raised_rect_rgb(
        dc,
        rect,
        (color >> 16).trunc::<u8>(),
        (color >> 8).trunc::<u8>(),
        color.trunc::<u8>(),
        raised,
    );
}

/// DrawRaisedRect(dc, rect, r, g, b, raised, bool): fills with
/// `0xFF000000 | rgb`, then a 3D outline whose first colour is every
/// component plus d and second colour every component minus d (clamped to
/// 0..255), d = 56 when raised and -56 when sunken.
pub fn draw_raised_rect_rgb(dc: &dyn DrawContextInterface, rect: &Rect, r: u8, g: u8, b: u8, raised: bool) {
    let d: i32 = if raised { 56 } else { -56 };
    let (ri, gi, bi) = (i32::from(r), i32::from(g), i32::from(b));
    let blue = |v: i32| -> u32 {
        if v < 0 {
            0xFF00_0000
        } else if v > 255 {
            0xFF00_00FF
        } else {
            0xFF00_0000 | (v.cast_unsigned() & 0xFF)
        }
    };
    let green = |v: i32| -> u32 {
        if v < 0 {
            0
        } else if v > 255 {
            0xFF00
        } else {
            ((v.cast_unsigned()) << 8) & 0xFFFF
        }
    };
    let red = |v: i32| -> u32 {
        if v < 0 {
            0
        } else if v > 255 {
            0xFF_0000
        } else {
            ((v.cast_unsigned()) << 16) & 0xFF_0000
        }
    };
    let second = green(gi - d) | blue(bi - d) | red(ri - d);
    let first = blue(bi + d) | green(gi + d) | red(ri + d);
    let base = 0xFF00_0000 | (u32::from(r)) << 16 | (u32::from(g)) << 8 | u32::from(b);
    dc.set_color(base);
    dc.fill(rect);
    draw_3d_rectangle_outline(dc, rect, first, second);
}

/// Draw3DRectangleOutline(dc, rect, c1, c2): top and left edges in `c1`,
/// bottom and right edges in `c2`, one pixel wide.
pub fn draw_3d_rectangle_outline(dc: &dyn DrawContextInterface, r: &Rect, c1: u32, c2: u32) {
    dc.set_color(c1);
    dc.fill(&Rect::new(r.left, r.top, r.right, r.top + 1));
    dc.fill(&Rect::new(r.left, r.top, r.left + 1, r.bottom));
    dc.set_color(c2);
    dc.fill(&Rect::new(r.left + 1, r.bottom - 1, r.right, r.bottom));
    dc.fill(&Rect::new(r.right - 1, r.top + 1, r.right, r.bottom));
}

/// DrawRectangleOutline(dc, rect, color, thickness): four fills inside a
/// PushState/PopState, with the line thickness set to `thickness`.
pub fn draw_rectangle_outline(dc: &dyn DrawContextInterface, r: &Rect, color: u32, thickness: u32) {
    dc.push_state();
    dc.set_line_thickness(thickness.to_f32_lossy());
    dc.set_color(color);
    let t = thickness.cast_signed();
    dc.fill(&Rect::new(r.left, r.top, r.right + t - 1, r.top + t));
    dc.fill(&Rect::new(r.left, r.top + t, r.left + t, r.bottom + 1 - t));
    dc.fill(&Rect::new(r.right + t - 1, r.top + t, r.right + 1, r.bottom + 1 - t));
    dc.fill(&Rect::new(r.left, r.bottom + 1 - t, r.right + 1, r.bottom + 1));
    dc.pop_state();
}

// ---------------------------------------------------------------------------
// framework text utilities
// ---------------------------------------------------------------------------

/// The framework code page for UTF-8.
pub const CODE_PAGE_UTF8: i32 = 8;

/// `GetCurrentFrameworkCodePage()`: the Mac build returns 8 (UTF-8).
pub fn get_current_framework_code_page() -> i32 {
    CODE_PAGE_UTF8
}

/// `GetCurrentSystemCodePage()` derives the code page from `setlocale()`; no
/// `Window` caller passes -1, so the C locale result (0) stands in.
pub fn get_current_system_code_page() -> i32 {
    0
}

/// MBCSIsLeadByte(char, codePage): 932 (Shift-JIS), 936 (GBK), 949
/// (Korean), 950 (Big5); every other code page has no lead bytes.
pub fn mbcs_is_lead_byte(c: u8, code_page: i32) -> bool {
    match code_page {
        932 => c.wrapping_add(0x7F) < 0x1F || c.wrapping_add(0x20) < 0x1D,
        936 => c.wrapping_add(0x5F) < 0x5C,
        949 => c.wrapping_add(0x50) < 0x19,
        950 => c > 0x80 && c != 0xFF,
        _ => false,
    }
}

fn byte_at(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}

/// The UTF-8 branch of `GetCharLength`: only the first continuation byte is
/// checked.
fn utf8_char_length(p: &[u8]) -> u32 {
    let c = byte_at(p, 0);
    if c < 0x80 || c.wrapping_add(0x40) > 0x3D {
        return 1;
    }
    let c1 = byte_at(p, 1);
    if !(0x80..=0xBF).contains(&c1) {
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

/// GetCharLength(const void* p, unsigned remaining, int codePage): length in
/// bytes of the character at `p` (`p[1]` is read even when only one byte
/// remains: the `std::string` terminator, 0 here). 0 when nothing remains;
/// code page -2 forces UTF-8, -1 is the system code page.
pub fn get_char_length(p: &[u8], remaining: u32, code_page: i32) -> u32 {
    if remaining == 0 {
        return 0;
    }
    let mut cp = code_page;
    if cp == -2 {
        return utf8_char_length(p);
    }
    if cp == -1 {
        cp = get_current_system_code_page();
    }
    if cp | 0x10 == 0x10 {
        return 1;
    }
    if cp == CODE_PAGE_UTF8 {
        return utf8_char_length(p);
    }
    u32::from(mbcs_is_lead_byte(byte_at(p, 0), cp)) + 1
}

/// GetPreviousCharLength(const void* p, unsigned count, int codePage): the
/// length of the character that ends at `p`, looking at most `count` bytes
/// back. `before` holds the bytes that precede `p` (its last element is
/// `p[-1]`); bytes before the slice read as 0.
pub fn get_previous_char_length(before: &[u8], count: u32, code_page: i32) -> u32 {
    if count == 0 {
        return 0;
    }
    let back = |k: u32| -> u8 {
        let n = before.len();
        if (k as usize) <= n { before[n - k as usize] } else { 0 }
    };
    let mut cp = code_page;
    if cp != -2 {
        if cp == -1 {
            cp = get_current_system_code_page();
        }
        if cp | 0x10 == 0x10 {
            return 1;
        }
        if cp != CODE_PAGE_UTF8 {
            // Scans p[-count] .. p[-1], marking the byte after a lead byte
            // as a trail byte.
            let mut state = 0u32;
            for k in (1..=count).rev() {
                state = if state == 1 { 2 } else { u32::from(mbcs_is_lead_byte(back(k), cp)) };
            }
            return if state == 2 { 2 } else { 1 };
        }
    }
    let mut i = 0u32;
    loop {
        let b = back(i + 1);
        if !(0x80..=0xBF).contains(&b) {
            return i + 1;
        }
        i += 1;
        if i == count {
            return i + 1;
        }
    }
}

// ---------------------------------------------------------------------------
// LegacyControl static helpers
// ---------------------------------------------------------------------------

/// The PersistResourceKey type of UI images (`LoadBuffer`,
/// SetResourceKeyParam): -2056397908.
pub const RESOURCE_TYPE_UI_IMAGE: u32 = 0x856D_DBAC;

/// How the game resolves an image resource key `{0x856DDBAC, group,
/// instance}` to a buffer (`LoadBuffer` asks the UI script service, then the
/// persist resource manager; neither lives in this crate).
pub type BufferLoader = Rc<dyn Fn(u32, u32) -> Option<Rc<dyn BufferInterface>>>;

thread_local! {
    static BUFFER_LOADER: RefCell<Option<BufferLoader>> = const { RefCell::new(None) };
}

/// Installs the resource lookup [`load_buffer`] uses.
pub fn set_buffer_loader(f: Option<BufferLoader>) {
    let old = BUFFER_LOADER.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), f)).ok();
    drop(old);
}

/// Loads the image with key `{0x856DDBAC, group, instance}` through the installed loader.
/// Without a loader installed, the script resources of `script_props` answer (the UI-script host installs these).
pub fn load_buffer(group: u32, instance: u32) -> Option<Rc<dyn BufferInterface>> {
    match BUFFER_LOADER.try_with(|l| l.borrow().clone()).ok().flatten() {
        Some(f) => f(group, instance),
        None => crate::script_props::load_buffer(group, instance),
    }
}

/// SetResourceKeyParam(WinInterface*, key, const PersistResourceKey&):
/// `SetParam(key, new VariantValue(&rk, 12, 0x8000))`, a copy of the 12 key
/// bytes (type, group, instance). The raw byte array is an
/// `VariantValue::ArrayUint8` here (the original's type word is 0x8000).
pub fn set_resource_key_param(win: &dyn WinInterface, key: u32, rk_type: u32, group: u32, instance: u32) {
    let mut bytes = Vec::with_capacity(12);
    bytes.extend_from_slice(&rk_type.to_le_bytes());
    bytes.extend_from_slice(&group.to_le_bytes());
    bytes.extend_from_slice(&instance.to_le_bytes());
    win.set_param(key, Some(rz::variant(VariantValue::ArrayUint8(bytes))));
}

/// The `SetParam` key base of `SetWinImage`: `index - 626804640`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PARAM_GZWIN_IMAGE_BASE: u32 = (-626804640i32) as u32;
/// The `SetParam` key base of `SetWinFont`: `index - 89932155`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PARAM_GZWIN_FONT_BASE: u32 = (-89932155i32) as u32;

/// SetWinImage(WinInterface*, group, instance, index): `SetParam(index -
/// 626804640, new VariantValue(&{group, instance}, 8, 0x8000))`.
pub fn set_gzwin_image(win: &dyn WinInterface, group: u32, instance: u32, index: u32) {
    let mut bytes = Vec::with_capacity(8);
    bytes.extend_from_slice(&group.to_le_bytes());
    bytes.extend_from_slice(&instance.to_le_bytes());
    win.set_param(index.wrapping_add(PARAM_GZWIN_IMAGE_BASE), Some(rz::variant(VariantValue::ArrayUint8(bytes))));
}

/// SetWinFont(WinInterface*, unsigned fontID, index): `SetParam(index -
/// 89932155, new VariantValue(fontID))`.
pub fn set_gzwin_font_id(win: &dyn WinInterface, font_id: u32, index: u32) {
    win.set_param(index.wrapping_add(PARAM_GZWIN_FONT_BASE), Some(rz::variant(VariantValue::Uint32(font_id))));
}

/// SetWinFont(WinInterface*, const StringInterface& name, index).
pub fn set_gzwin_font_name(win: &dyn WinInterface, name: &str, index: u32) {
    win.set_param(index.wrapping_add(PARAM_GZWIN_FONT_BASE), Some(rz::variant(VariantValue::String(name.to_string()))));
}

/// The font mapping `InterpretProperties` falls back to when no font
/// property is given (`WCM()->GetFontMappingID("main9")`).
pub const DEFAULT_FONT_MAPPING: &str = "main9";

fn scan_hex(b: &[u8], i: &mut usize) -> Option<u32> {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
    let mut neg = false;
    if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
        neg = b[*i] == b'-';
        *i += 1;
    }
    if *i + 1 < b.len()
        && b[*i] == b'0'
        && (b[*i + 1] == b'x' || b[*i + 1] == b'X')
        && b.get(*i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        *i += 2;
    }
    let start = *i;
    let mut v: u32 = 0;
    while *i < b.len() && b[*i].is_ascii_hexdigit() {
        v = v.wrapping_mul(16).wrapping_add((b[*i] as char).to_digit(16).unwrap_or(0));
        *i += 1;
    }
    if *i == start {
        return None;
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

/// `sscanf(s, "{%x,%x}", &a, &b)`: the number of values converted and the
/// values (0 where not converted).
pub fn scan_hex_pair(s: &str) -> (u32, u32, u32) {
    let b = s.as_bytes();
    let mut i = 0;
    if b.first() != Some(&b'{') {
        return (0, 0, 0);
    }
    i += 1;
    let Some(a) = scan_hex(b, &mut i) else { return (0, 0, 0) };
    if b.get(i) != Some(&b',') {
        return (1, a, 0);
    }
    i += 1;
    match scan_hex(b, &mut i) {
        Some(c) => (2, a, c),
        None => (1, a, 0),
    }
}

// ---------------------------------------------------------------------------
// LanguageUtility (LM()->GetLanguageUtility(0))
// ---------------------------------------------------------------------------

/// The two LanguageUtility slots the spinner uses.
pub trait LanguageUtility {
    fn make_money_string(&self, value: i64, out: &mut String, symbol: Option<&str>) -> bool;
    /// Default: the shared language formatter (`framework::language::make_formatted_money_string`), using the thousands separator from [`LanguageUtility::language`] and this object's `make_money_string`.
    fn make_formatted_money_string(&self, value: f64, out: &mut String, fmt: &str, symbol: Option<&str>) -> bool {
        let mut sep = Vec::new();
        framework::language::get_thousand_separator(self.language(), &mut sep);
        let mut bytes = Vec::new();
        let r = framework::language::make_formatted_money_string(value, &mut bytes, fmt.as_bytes(), &sep, &mut |v| {
            let mut t = String::new();
            self.make_money_string(v, &mut t, symbol).then(|| t.into_bytes())
        });
        *out = String::from_utf8_lossy(&bytes).into_owned();
        r
    }
    fn make_number_string(&self, value: i64, out: &mut String) -> bool;
    /// Default: both strings are converted to the system code page, which keeps the ASCII of the game's names.
    /// They are compared case-insensitively when the flag is false, and byte-for-byte when it is true.
    fn compare_strings(&self, a: &str, b: &str, case_sensitive: bool) -> i32 {
        compare_c_strings(a.as_bytes(), b.as_bytes(), case_sensitive)
    }
    /// Default: the shared language body over [`LanguageUtility::language`] (`framework::language::make_date_string`).
    /// On false, `out` is left as it was.
    fn make_date_string(&self, month: i32, day: i32, year: u32, out: &mut String, format: i32) -> bool {
        match framework::language::make_date_string(self.language(), month, day, year, format) {
            Some(text) => {
                *out = String::from_utf8_lossy(&text).into_owned();
                true
            }
            None => false,
        }
    }
    /// Default: the shared language body over [`LanguageUtility::language`].
    fn get_month_name(&self, month: u8, out: &mut framework::EngineString) -> bool {
        let mut b = out.to_char().as_bytes().to_vec();
        let r = framework::language::get_month_name(self.language(), month, &mut b);
        *out = framework::language::from_bytes(&b);
        r
    }
    /// Default: the shared language body over [`LanguageUtility::language`].
    fn get_abbr_month_name(&self, month: u8, out: &mut framework::EngineString) -> bool {
        let mut b = out.to_char().as_bytes().to_vec();
        let r = framework::language::get_abbr_month_name(self.language(), month, &mut b);
        *out = framework::language::from_bytes(&b);
        r
    }
    /// Default: the shared language body over [`LanguageUtility::language`].
    fn make_time_string(&self, hour: i32, minute: i32, second: i32, out: &mut framework::EngineString) -> bool {
        framework::language::make_time_string(self.language(), hour, minute, second, out)
    }
    /// Default: the shared language body over [`LanguageUtility::language`].
    fn get_language_road_driving_side(&self) -> bool {
        language_road_driving_side(self.language())
    }
    /// Default: the shared language body over [`LanguageUtility::language`].
    fn get_decimal_separator(&self, out: &mut framework::EngineString) -> bool {
        framework::language::decimal_separator(self.language(), out)
    }
    /// The language this utility was made for. The driving-side, decimal-separator, time and date formatters read it.
    /// The game uses the language manager's utility, whose language the manager's constructor sets to 1; that is the default here.
    /// [`LanguageManagerUtility`] reads the manager's current language instead.
    fn language(&self) -> u32 {
        1
    }
}

/// libc strcmp (`case_sensitive`) or strcasecmp of two strings without their terminator: the
/// difference of the first pair of bytes that differ (lowercased ASCII for strcasecmp), the end
/// of a string reading as 0.
pub fn compare_c_strings(a: &[u8], b: &[u8], case_sensitive: bool) -> i32 {
    let fold = |c: u8| if case_sensitive { c } else { c.to_ascii_lowercase() };
    let mut i = 0;
    loop {
        let x = fold(a.get(i).copied().unwrap_or(0));
        let y = fold(b.get(i).copied().unwrap_or(0));
        if x != y || x == 0 {
            return i32::from(x) - i32::from(y);
        }
        i += 1;
    }
}

/// Returns false for languages 2 and 15, and true for every other language.
pub fn language_road_driving_side(language: u32) -> bool {
    language != 2 && language != 15
}

/// The language utility embedded in the language manager, returned for index 0.
/// Its language is the manager's current language, written whenever the current language is set, so [`LanguageUtility::language`] reads the manager's current language.
/// Startup installs it with [`set_language_utility`].
pub struct LanguageManagerUtility {
    lm: Rc<RefCell<framework::language::LanguageManager>>,
}

impl LanguageManagerUtility {
    pub fn new(lm: Rc<RefCell<framework::language::LanguageManager>>) -> Self {
        Self { lm }
    }
}

impl LanguageUtility for LanguageManagerUtility {
    /// Delegates to the shared language body (`framework::language::make_money_string`) over the manager's language.
    /// The utility's internal flag is set to 0 by its constructors and never changed, so it stays false.
    /// Always returns true.
    fn make_money_string(&self, value: i64, out: &mut String, symbol: Option<&str>) -> bool {
        let text = framework::language::make_money_string(self.language(), false, value, symbol.map(str::as_bytes));
        *out = String::from_utf8_lossy(&text).into_owned();
        true
    }
    /// Delegates to the shared language body (`framework::language::make_number_string`) over the manager's language.
    /// Always returns true.
    fn make_number_string(&self, value: i64, out: &mut String) -> bool {
        let text = framework::language::make_number_string(self.language(), value);
        *out = String::from_utf8_lossy(&text).into_owned();
        true
    }
    /// This is a copy of the language manager's current language.
    fn language(&self) -> u32 {
        self.lm.borrow().get_current_language()
    }
}

thread_local! {
    static LANGUAGE_UTILITY: RefCell<Option<Rc<dyn LanguageUtility>>> = const { RefCell::new(None) };
}

/// Installs what `LM()->GetLanguageUtility(0)` returns.
pub fn set_language_utility(u: Option<Rc<dyn LanguageUtility>>) {
    let old = LANGUAGE_UTILITY.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), u)).ok();
    drop(old);
}

/// Gets the language manager, then its language utility 0.
/// None when there is no language manager or utility.
pub fn language_utility() -> Option<Rc<dyn LanguageUtility>> {
    LANGUAGE_UTILITY.try_with(|l| l.borrow().clone()).ok().flatten()
}

#[cfg(test)]
mod tests;
