//! Test doubles shared by the control tests: a window that records what
//! reaches it, and a font that records its calls (with `MonoFont`'s metrics
//! and glyph boxes).
#![allow(dead_code, reason = "shared test helper; each test binary uses a different subset")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::draw::{BufferInterface, FontInterface, Rect};
use av_win::message::Message;
use av_win::testing::{MonoFont, SoftDrawContext};
use av_win::types::Point;
use av_win::win::{WinInterface, WinRef, Window, finish_new};

pub type Log = Rc<RefCell<Vec<String>>>;

pub fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

/// A window that logs mouse, key and command handlers.
pub struct Rec {
    pub win: Window,
    pub name: &'static str,
    pub log: Log,
    pub key_result: Cell<bool>,
}

impl Rec {
    pub fn new(name: &'static str, log: &Log) -> Rc<Rec> {
        finish_new(Rec { win: Window::new(), name, log: log.clone(), key_result: Cell::new(true) })
    }
    // Callers in other test files pass an owned `String`.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "test helper called at thousands of sites and stored as a value; signature kept"
    )]
    fn push(&self, s: String) {
        self.log.borrow_mut().push(format!("{}:{}", self.name, s));
    }
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);

    fn on_mouse_down_l(&self, x: i32, y: i32, f: u32) -> bool {
        self.push(format!("downL({x},{y},{f:#x})"));
        true
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, _f: u32) -> bool {
        self.push(format!("upL({x},{y})"));
        true
    }
    fn on_mouse_move(&self, x: i32, y: i32, _f: u32) -> bool {
        self.push(format!("move({x},{y})"));
        true
    }
    fn on_key_down(&self, key: u32, f: u32) -> bool {
        self.push(format!("keydown({key},{f:#x})"));
        self.key_result.get()
    }
    fn on_key_up(&self, key: u32, f: u32) -> bool {
        self.push(format!("keyup({key},{f:#x})"));
        self.key_result.get()
    }
    fn on_character(&self, ch: i8) -> bool {
        self.push(format!("char({ch})"));
        true
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        self.push(format!("cmd({code},{p})"));
        true
    }
}

pub fn as_ref<T: WinInterface>(r: &Rc<T>) -> WinRef {
    r.clone()
}

/// A font with `MonoFont`'s metrics that records the calls the controls make.
pub struct RecFont {
    pub mono: Rc<MonoFont>,
    pub log: RefCell<Vec<String>>,
    pub lock_result: Cell<bool>,
}

impl RecFont {
    pub fn new(char_w: i32, line_h: i32) -> Rc<RecFont> {
        Rc::new(RecFont {
            mono: MonoFont::new(char_w, line_h),
            log: RefCell::new(Vec::new()),
            lock_result: Cell::new(true),
        })
    }
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
    /// Only the draw calls.
    pub fn draws(&self) -> Vec<String> {
        self.log.borrow().iter().filter(|s| s.starts_with("Draw")).cloned().collect()
    }
}

impl FontInterface for RecFont {
    framework::delegate! { to self.mono;
        fn get_name(&self) -> String;
        fn get_style(&self) -> u32;
        fn get_style_bit(&self, bit: i32) -> bool;
        fn set_style(&self, bit: i32, on: bool);
        fn get_size(&self) -> u32;
        fn set_size(&self, size: u32);
        fn get_font_color(&self) -> u32;
        fn get_font_background_color(&self) -> u32;
        fn set_font_color(&self, fg: u32, bg: u32);
    }
    fn get_antialiasing(&self) -> i32 {
        0
    }
    fn set_antialiasing(&self, _mode: i32) {}
    framework::delegate! { to self.mono;
        fn get_code_page(&self) -> i32;
        fn get_line_height(&self) -> i32;
        fn char_width(&self, text: &[u8]) -> i32;
        fn char_height(&self, text: &[u8]) -> i32;
        fn get_size_above_baseline(&self) -> i32;
        fn get_size_below_baseline(&self) -> i32;
    }
    fn get_advance_width(&self, text: &[u8]) -> i32 {
        self.rec(format!("GetAdvanceWidth({:?})", String::from_utf8_lossy(text)));
        self.mono.get_advance_width(text)
    }
    framework::delegate! { to self.mono;
        fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out: &mut u32, mode: u32) -> u32;
        fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out: &mut u32) -> u32;
        fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32;
        fn calculate_width_of_lines(&self, text: &[u8], width: u32) -> u32;
        fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, a: bool, b: bool) -> bool;
        fn calculate_text_area_ex(&self, text: &[u8], rect: &mut Rect, a: i32, b: i32, c: i32) -> bool;
        fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool;
        fn get_string_width(&self, text: &[u8]) -> i32;
        fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32;
        fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], rect: &Rect, skip: bool) -> bool;
    }
    fn draw_text_line(
        &self,
        target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        self.rec(format!(
            "DrawTextLine({x},{y},{:?},{color:#x},{flags:#x},{})",
            String::from_utf8_lossy(text),
            clip.is_some()
        ));
        self.mono.draw_text_line(target, x, y, text, color, flags, clip, out_end)
    }
    fn draw_text_paragraph(
        &self,
        target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        self.rec(format!(
            "DrawTextParagraph({},{},{},{},{:?},{align},{color:#x},{flags:#x},{})",
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            String::from_utf8_lossy(text),
            clip.is_some()
        ));
        self.mono.draw_text_paragraph(target, rect, text, align, color, flags, clip, out_end)
    }
    fn lock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        self.rec("LockSurfaceForFontUse".into());
        self.lock_result.get()
    }
    fn unlock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        self.rec("UnlockSurfaceForFontUse".into());
        true
    }
}

/// The `SoftDrawContext` a window draws through.
pub fn soft_dc(w: &dyn WinInterface) -> Rc<dyn av_win::draw::DrawContextInterface> {
    w.get_draw_context().expect("draw context")
}

pub fn take_dc_log(w: &dyn WinInterface) -> Vec<String> {
    let dc = soft_dc(w);
    let s = (&*dc as &dyn std::any::Any).downcast_ref::<SoftDrawContext>().expect("SoftDrawContext");
    s.take_log()
}

pub fn mouse(kind: u32, x: i32, y: i32) -> Message {
    Message::mouse(kind, x, y, 0, 0)
}
