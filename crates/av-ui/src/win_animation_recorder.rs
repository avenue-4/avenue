//! The outline the animation recorder drags and resizes: a window that draws a one-pixel frame and, while dragged, its size. Fields after the base window hold the resizing, moving and dragging flags, the resize type, three colours, the cursor ID, the last mouse point and a font. Callers construct it; colours start at -255, the "unset" value that init replaces.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_win::draw::FontInterface;
use av_win::rz::Cursor;
use av_win::win::{WinInterface, WinRef, Window};
use framework::math::Rect;

use crate::win_catalog_view::{am_capturing, release_capture, set_capture};

pub mod resize_type {
    pub const NONE: i32 = 0;
    pub const LEFT: i32 = 1;
    pub const RIGHT: i32 = 2;
    pub const TOP: i32 = 3;
    pub const BOTTOM: i32 = 4;
    pub const TOP_LEFT: i32 = 5;
    pub const TOP_RIGHT: i32 = 6;
    pub const BOTTOM_LEFT: i32 = 7;
    pub const BOTTOM_RIGHT: i32 = 8;
}

/// Cursor IDs, indexed by `type ^ 8`.
pub const CURSOR_TABLE: [i32; 16] = [
    1744980750,
    17,
    17,
    17,
    17,
    17,
    17,
    17,
    17,
    -939373801,
    -939373801,
    -402502893,
    -402502893,
    1744980750,
    -2013115646,
    -2013115646,
];
/// Cursor IDs `GetResizeTypeAndCursorForPosition` loads as immediates.
pub const CURSOR_ARROW: i32 = 17;
pub const CURSOR_SIZE_NS: i32 = -402502893;
pub const CURSOR_SIZE_NESW: i32 = -2013115646;
pub const CURSOR_SIZE_NWSE: i32 = 1744980750;
/// Colour value Init replaces (`cmpl $-0xff`).
pub const COLOR_UNSET: i32 = -255;

pub struct WinResizableOutline {
    /// The base window.
    pub win: Window,
    st: RefCell<OutlineState>,
    /// The font.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
}

/// Plain-data members of `WinResizableOutline`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct OutlineState {
    /// Whether resizing is allowed.
    resizing: u8,
    /// Whether moving is allowed.
    moving: u8,
    /// Whether a drag is in progress.
    dragging: u8,
    /// The `ResizeType` of the drag.
    resize_type: i32,
    /// The colour when resizing or moving.
    color_active: i32,
    /// The colour while dragging.
    color_drag: i32,
    /// The colour otherwise.
    color_inactive: i32,
    /// The cursor ID shown.
    cursor: u32,
    /// The last mouse point.
    last_x: i32,
    last_y: i32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<OutlineState>();
};

crate::plain_state::plain_state_accessors!(WinResizableOutline, st, {
    resizing / put_resizing: u8,
    moving / put_moving: u8,
    dragging / put_dragging: u8,
    resize_type / put_resize_type: i32,
    color_active / put_color_active: i32,
    color_drag / put_color_drag: i32,
    color_inactive / put_color_inactive: i32,
    cursor / put_cursor: u32,
    last_x / put_last_x: i32,
    last_y / put_last_y: i32,
});

impl WinResizableOutline {
    pub fn new() -> Rc<WinResizableOutline> {
        let rc = Rc::new(WinResizableOutline {
            win: Window::new(),
            st: RefCell::new(OutlineState {
                resizing: 0,
                moving: 0,
                dragging: 0,
                resize_type: 0,
                color_active: COLOR_UNSET,
                color_drag: COLOR_UNSET,
                color_inactive: COLOR_UNSET,
                cursor: 0,
                last_x: 0,
                last_y: 0,
            }),
            font: RefCell::new(None),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    /// Gets the cursor with the given id from the cursor manager.
    fn cursor_from_manager(id: u32) -> Option<Rc<Cursor>> {
        av_win::services::cursor_manager().and_then(|cm| cm.get_cursor(id))
    }

    /// Within 4 pixels of an edge, reports the edge or corner and its sizing cursor. Otherwise the type is 0 and the cursor is the arrow (17).
    /// Returns false when the type is 0 and the moving flag is clear. Otherwise returns whether the resizing flag is set. The resizing flag is read even for type 0 when the moving flag is set.
    pub fn get_resize_type_and_cursor_for_position(&self, x: i32, y: i32, ty: &mut i32, cursor: &mut u32) -> bool {
        let near_r = if self.get_w().wrapping_sub(4) <= x { self.get_w().wrapping_add(4) >= x } else { false };
        let near_b = if self.get_h().wrapping_sub(4) <= y { self.get_h().wrapping_add(4) >= y } else { false };
        let near_l = (x.wrapping_add(4).cast_unsigned()) <= 8;
        let near_t = (y.wrapping_add(4).cast_unsigned()) <= 8;
        let c: i32;
        if near_l {
            *ty = 0;
            if near_t {
                *ty = resize_type::TOP_LEFT;
                c = CURSOR_SIZE_NWSE;
            } else {
                let t = if near_b { resize_type::BOTTOM_LEFT } else { resize_type::LEFT };
                *ty = t;
                c = CURSOR_TABLE[(t ^ 8).wrap::<usize>()];
            }
        } else {
            *ty = 0;
            if !near_r {
                if near_t {
                    *ty = resize_type::TOP;
                    c = CURSOR_SIZE_NS;
                } else if near_b {
                    *ty = resize_type::BOTTOM;
                    c = CURSOR_SIZE_NS;
                } else {
                    c = CURSOR_ARROW;
                }
            } else if near_t {
                *ty = resize_type::TOP_RIGHT;
                c = CURSOR_SIZE_NESW;
            } else {
                let t = if near_b { resize_type::BOTTOM_RIGHT } else { resize_type::RIGHT };
                *ty = t;
                c = CURSOR_TABLE[(t ^ 8).wrap::<usize>()];
            }
        }
        *cursor = c.cast_unsigned();
        if *ty == 0 && self.moving() == 0 {
            return false;
        }
        self.resizing() != 0
    }

    /// Stores both flags. While capturing, a drag that is no longer allowed (the flag for the current type is clear) ends: dragging is cleared, the type resets to 0, capture is released, the cursor is reset to 0, and the outline is invalidated.
    pub fn set_resizing_and_moving(&self, resizing: bool, moving: bool) {
        self.put_moving(u8::from(moving));
        self.put_resizing(u8::from(resizing));
        if !am_capturing(self) {
            return;
        }
        let allowed = if self.resize_type() == 0 { self.resizing() } else { self.moving() };
        if allowed != 0 {
            return;
        }
        self.put_dragging(0);
        self.put_resize_type(0);
        release_capture(self);
        if self.cursor() != 0 {
            self.put_cursor(0);
            self.set_cursor(None, false);
        }
        self.invalidate_self_and_parents();
    }
}

impl Drop for WinResizableOutline {
    /// Nothing extra to tear down: the font is released by shutdown, and here the `Rc` drops with the field.
    fn drop(&mut self) {}
}

impl WinInterface for WinResizableOutline {
    av_win::impl_win_plumbing!(win);

    /// Returns true if already initialised. If flag `0x1_0000` is set, sets flags 0x20000 and 0x40000. Initialises the base window, then fills unset colours with black, white and red (200, 0, 0). If there is no font yet, acquires Arial MT at size 14.
    /// Sets cursor 17 while moving, otherwise clears the cursor, without triggering an update. Returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if self.get_flag(0x1_0000) {
            self.set_flag(0x20000, true);
            self.set_flag(0x40000, true);
        }
        av_win::win::base::init(self);
        if self.color_active() == COLOR_UNSET {
            self.put_color_active(self.make_fill_color(0, 0, 0).cast_signed());
        }
        if self.color_drag() == COLOR_UNSET {
            self.put_color_drag(self.make_fill_color(255, 255, 255).cast_signed());
        }
        if self.color_inactive() == COLOR_UNSET {
            self.put_color_inactive(self.make_fill_color(200, 0, 0).cast_signed());
        }
        if self.font.borrow().is_none() {
            let f = av_win::services::font_sys().and_then(|fs| fs.font_acquire("Arial MT", 0, 14, 0, true));
            *self.font.borrow_mut() = f;
        }
        let c = if self.moving() == 0 { None } else { Self::cursor_from_manager(17) };
        self.set_cursor(c, false);
        true
    }

    /// Releases the font, then shuts down the base window (without an initialised check).
    fn shutdown(&self) -> bool {
        let f = self.font.borrow_mut().take();
        drop(f);
        av_win::win::base::shutdown(self)
    }

    /// On a grab: records the resize type and dragging state, captures the mouse, stores the point and invalidates the outline. Returns true.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (mut t, mut c) = (0i32, 0u32);
        if !self.get_resize_type_and_cursor_for_position(x, y, &mut t, &mut c) {
            return true;
        }
        self.put_resize_type(t);
        self.put_dragging(1);
        set_capture(self);
        self.put_last_x(x);
        self.put_last_y(y);
        self.invalidate_self_and_parents();
        true
    }

    /// While capturing: clears dragging and resets the type to 0, releases capture and invalidates the outline. Returns true.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !am_capturing(self) {
            return true;
        }
        self.put_dragging(0);
        self.put_resize_type(0);
        release_capture(self);
        self.invalidate_self_and_parents();
        true
    }

    /// When not capturing: updates the cursor for the position (only when it changes) and clears the dragging flag.
    /// When capturing: the edges of the current resize type follow the point. Type 0, or another value, moves the window by the mouse delta while dragging, and the last point is kept.
    /// A resize keeps at least 8 pixels (left <= right - 8, top <= bottom - 8). The area is set and the outline invalidated only when it changes. The point is stored. Returns true.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (mut x, mut y) = (x, y);
        if am_capturing(self) {
            let a = self.win.area();
            let mut r = a;
            let nx = a.left.wrapping_add(x);
            let ny = a.top.wrapping_add(y);
            let ty = self.resize_type();
            let resize = match ty {
                1 => {
                    r.left = nx;
                    true
                }
                2 => {
                    r.right = nx;
                    true
                }
                3 => {
                    r.top = ny;
                    true
                }
                4 => {
                    r.bottom = ny;
                    true
                }
                5 => {
                    r.left = nx;
                    r.top = ny;
                    true
                }
                6 => {
                    r.right = nx;
                    r.top = ny;
                    true
                }
                7 => {
                    r.left = nx;
                    r.bottom = ny;
                    true
                }
                8 => {
                    r.right = nx;
                    r.bottom = ny;
                    true
                }
                _ => {
                    if self.dragging() != 0 {
                        let lx = self.last_x();
                        let ly = self.last_y();
                        self.win_offset(x.wrapping_sub(lx), y.wrapping_sub(ly));
                        x = lx;
                        y = ly;
                    }
                    self.resize_type() != 0
                }
            };
            if resize {
                if r.left > r.right.wrapping_sub(8) {
                    r.left = r.right.wrapping_sub(8);
                }
                if r.top > r.bottom.wrapping_sub(8) {
                    r.top = r.bottom.wrapping_sub(8);
                }
                // The area is re-read after the offset in the default case. For a type outside 1..8 and not 0 while dragging, the offset is undone by restoring the area copied before it.
                let a = self.win.area();
                if r.left != a.left || r.top != a.top || r.right != a.right || r.bottom != a.bottom {
                    self.set_area_rect(&r);
                    self.invalidate_self_and_parents();
                }
            }
        } else {
            let (mut t, mut c) = (0i32, 0u32);
            self.get_resize_type_and_cursor_for_position(x, y, &mut t, &mut c);
            if self.cursor() != c {
                self.put_cursor(c);
                let cur = if c == 0 { None } else { Self::cursor_from_manager(self.cursor()) };
                self.set_cursor(cur, false);
            }
            if self.dragging() != 0 {
                self.put_dragging(0);
                self.invalidate_self_and_parents();
            }
        }
        self.put_last_x(x);
        self.put_last_y(y);
        true
    }

    /// Colour: the drag colour while dragging, otherwise the moving or resizing colour, otherwise the idle colour.
    /// Under a buffer lock, draws a one-pixel frame around the area, inset by one pixel on the right and bottom.
    /// While dragging, draws the inner size as "W x H" text at (8, 8), with antialiasing enabled for that text and then restored.
    fn on_paint(&self) -> bool {
        let color = (if self.dragging() != 0 {
            self.color_drag()
        } else if self.moving() == 0 && self.resizing() == 0 {
            self.color_inactive()
        } else {
            self.color_active()
        })
        .cast_unsigned();
        // The original game reads the buffer without a null check.
        let Some(buf) = self.win.buffer_to_draw_to_ref() else { return true };
        let a = self.win.area_to_draw_to();
        if buf.lock(0x8004) {
            let (l, t) = (a.left, a.top);
            let (r, b) = (a.right.wrapping_sub(1), a.bottom.wrapping_sub(1));
            buf.draw_line(l, t, l, b, color, 1);
            buf.draw_line(l, t, r, t, color, 1);
            buf.draw_line(r, t, r, b, color, 1);
            buf.draw_line(l, b, r, b, color, 1);
            buf.unlock(0x8004);
        }
        if self.dragging() == 0 {
            return true;
        }
        let w = a.right.wrapping_sub(2).wrapping_sub(a.left).cast_unsigned();
        let h = a.bottom.wrapping_sub(2).wrapping_sub(a.top).cast_unsigned();
        let s = format!("{w} x {h}");
        // The original game reads the font without a null check.
        let font = self.font.borrow().clone().expect("GZPaint: null font");
        let aa = font.get_antialiasing();
        font.set_antialiasing(1);
        font.draw_text_line(&buf, 8, 8, s.as_bytes(), color, 0x0800_0000, None, None);
        font.set_antialiasing(aa);
        true
    }
}

fn _rect_is_copy(r: Rect) -> Rect {
    r
}

// ---------------------------------------------------------------------------------------------
// WinAnimationRecorder (task R7-O0-27; ctor, Init, Shutdown, DoMessage, OnCommand, Start,
// Stop, RecordCurrentFrame and CreateInternalBitmaps belong to another task).
// ---------------------------------------------------------------------------------------------

use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::file_browser::fs::split_directory;
use av_win::controls::opt_grp::{WinOptGrpInterface, as_opt_grp};
use av_win::controls::value_support::Timer;
use framework::directory::DirectoryListing;
use framework::ini::IniFile;

/// Section of the preferences .ini (built inline in ReadPreferences/WritePreferences).
pub const PREF_SECTION: &str = "Animation Recorder";
pub const PREF_NAME: &str = "Name";
pub const PREF_RATE: &str = "Rate";
pub const PREF_TIME: &str = "Time";
pub const PREF_RUN: &str = "Run";
pub const PREF_DELETE_BITMAPS: &str = "Delete bitmaps when finished";
pub const PREF_OUTPUT_DIRECTORY: &str = "Output Directory";
pub const PREF_GX_DIRECTORY: &str = "GX Directory";
pub const PREF_OUTPUT_TYPE: &str = "Output Type";

/// Reads the entry and parses it as an integer. Returns None when the entry is missing or does not start with a number.
fn ini_read_number(ini: &IniFile, section: &str, key: &str) -> Option<i32> {
    let v = ini.read_entry(section, key)?;
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || (0x09..=0x0d).contains(&b[i])) {
        i += 1;
    }
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let start = i;
    let mut n: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add(i64::from(b[i] - b'0'));
        i += 1;
    }
    if i == start {
        return None;
    }
    Some(if neg { n.wrapping_neg().trunc::<i32>() } else { n.trunc::<i32>() })
}

/// Returns whether a file exists at the given path.
fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

/// libc++ `std::string` of an EngineString member, as bytes (the port keeps them as `String`).
fn last_byte(s: &str) -> Option<u8> {
    s.as_bytes().last().copied()
}

pub struct WinAnimationRecorder {
    pub me: Weak<WinAnimationRecorder>,
    /// The base window.
    pub win: Window,
    /// The capture outline.
    pub outline: RefCell<Option<Rc<WinResizableOutline>>>,
    /// The status text (a text window).
    pub status_text: RefCell<Option<WinRef>>,
    /// The name edit box.
    pub name_edit: RefCell<Option<WinRef>>,
    /// The "Name" preference.
    pub name: RefCell<String>,
    /// The rate edit box.
    pub rate_edit: RefCell<Option<WinRef>>,
    /// The rate, as a string.
    pub rate: RefCell<String>,
    /// The time edit box.
    pub time_edit: RefCell<Option<WinRef>>,
    /// The time, as a string.
    pub time: RefCell<String>,
    /// The buttons.
    pub btn_start: RefCell<Option<WinRef>>,
    pub btn_1f8: RefCell<Option<WinRef>>,
    pub btn_200: RefCell<Option<WinRef>>,
    /// The "delete bitmaps" check box.
    pub delete_check: RefCell<Option<WinRef>>,
    st: RefCell<AnimationRecorderState>,
    /// The output type option group.
    pub type_group: RefCell<Option<WinRef>>,
    /// The screen capture extension of the graphics driver.
    pub screen_capture: RefCell<Option<Rc<dyn ScreenCaptureExtension>>>,
    /// The path of the preferences .ini file.
    pub ini_path: RefCell<String>,
    /// The list of files written.
    pub written_files: RefCell<Vec<String>>,
    /// The output directory.
    pub output_directory: RefCell<String>,
    /// The animation name.
    pub animation_name: RefCell<String>,
    /// The GX directory.
    pub gx_directory: RefCell<String>,
    /// A list of the captured frames, as buffers.
    pub bitmaps: RefCell<Vec<Option<Rc<dyn av_win::draw::BufferInterface>>>>,
    /// The timer.
    pub timer: Timer,
}

/// Plain-data members of `WinAnimationRecorder`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct AnimationRecorderState {
    /// Whether to delete bitmaps when finished.
    delete_bitmaps: u8,
    /// The outline colour used by `Paint`.
    outline_color: u32,
    /// The mouse-down point.
    mouse_x: i32,
    mouse_y: i32,
    max_frames: i32,
    max_buffer_bytes: u32,
    f2a0: u32,
    /// The output type (1 bmp, 2 png, else jpg).
    output_type: i32,
    /// Whether gx.exe was found.
    gx_found: u8,
    f2f8: u32,
    /// Recording.
    recording_tick_driven: u8,
    /// The run number.
    run: i32,
    /// Frame count.
    frame_count: i32,
    rate_ms: i32,
    time_seconds: f32,
    total_frames: i32,
    /// The rectangle to capture.
    capture_area: Rect,
    frames_remaining: i32,
    tick_countdown: i32,
    /// Index of the first frame of the next `WriteOutputBitmaps`
    frame_base: i32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<AnimationRecorderState>();
};

crate::plain_state::plain_state_accessors!(WinAnimationRecorder, st, {
    delete_bitmaps / put_delete_bitmaps: u8,
    outline_color / put_outline_color: u32,
    mouse_x / put_mouse_x: i32,
    mouse_y / put_mouse_y: i32,
    max_frames / put_max_frames: i32,
    max_buffer_bytes / put_max_buffer_bytes: u32,
    f2a0 / put_f2a0: u32,
    output_type / put_output_type: i32,
    gx_found / put_gx_found: u8,
    f2f8 / put_f2f8: u32,
    recording_tick_driven / put_recording_tick_driven: u8,
    run / put_run: i32,
    frame_count / put_frame_count: i32,
    rate_ms / put_rate_ms: i32,
    time_seconds / put_time_seconds: f32,
    total_frames / put_total_frames: i32,
    capture_area / put_capture_area: Rect,
    frames_remaining / put_frames_remaining: i32,
    tick_countdown / put_tick_countdown: i32,
    frame_base / put_frame_base: i32,
});

impl WinAnimationRecorder {
    /// Everything zero / empty (not the original constructor, which is another task's): the
    /// state the functions of this task read is set by the caller.
    pub fn new_zeroed() -> Rc<WinAnimationRecorder> {
        let rc = Rc::new_cyclic(|me| WinAnimationRecorder {
            me: me.clone(),
            win: Window::new(),
            outline: RefCell::new(None),
            status_text: RefCell::new(None),
            name_edit: RefCell::new(None),
            name: RefCell::new(String::new()),
            rate_edit: RefCell::new(None),
            rate: RefCell::new(String::new()),
            time_edit: RefCell::new(None),
            time: RefCell::new(String::new()),
            btn_start: RefCell::new(None),
            btn_1f8: RefCell::new(None),
            btn_200: RefCell::new(None),
            delete_check: RefCell::new(None),
            st: RefCell::new(AnimationRecorderState {
                delete_bitmaps: 0,
                outline_color: 0,
                mouse_x: 0,
                mouse_y: 0,
                max_frames: 0,
                max_buffer_bytes: 0,
                f2a0: 0,
                output_type: 0,
                gx_found: 0,
                f2f8: 0,
                recording_tick_driven: 0,
                run: 0,
                frame_count: 0,
                rate_ms: 0,
                time_seconds: 0.0,
                total_frames: 0,
                capture_area: Rect::default(),
                frames_remaining: 0,
                tick_countdown: 0,
                frame_base: 0,
            }),
            type_group: RefCell::new(None),
            screen_capture: RefCell::new(None),
            ini_path: RefCell::new(String::new()),
            written_files: RefCell::new(Vec::new()),
            output_directory: RefCell::new(String::new()),
            animation_name: RefCell::new(String::new()),
            gx_directory: RefCell::new(String::new()),
            bitmaps: RefCell::new(Vec::new()),
            timer: Timer::new(4),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    /// Reads the animation recorder settings from the ini file, section "Animation Recorder". Each entry found replaces its field: name, rate, time, run, the delete-bitmaps flag (set when the value is nonzero), output directory, GX directory, and output type (clamped to 0..3). Returns true.
    /// The ini file is loaded in full up front, so a missing file is treated as empty.
    pub fn read_preferences(&self) -> bool {
        let path = self.ini_path.borrow().clone();
        let ini = IniFile::from_file(&path).unwrap_or_else(|_| IniFile::new());
        let s = PREF_SECTION;
        if let Some(v) = ini.read_entry(s, PREF_NAME) {
            *self.name.borrow_mut() = v.to_string();
        }
        if let Some(v) = ini.read_entry(s, PREF_RATE) {
            *self.rate.borrow_mut() = v.to_string();
        }
        if let Some(v) = ini.read_entry(s, PREF_TIME) {
            *self.time.borrow_mut() = v.to_string();
        }
        if let Some(n) = ini_read_number(&ini, s, PREF_RUN) {
            self.put_run(n);
        }
        if let Some(n) = ini_read_number(&ini, s, PREF_DELETE_BITMAPS) {
            self.put_delete_bitmaps(u8::from(n != 0));
        }
        if let Some(v) = ini.read_entry(s, PREF_OUTPUT_DIRECTORY) {
            *self.output_directory.borrow_mut() = v.to_string();
        }
        if let Some(v) = ini.read_entry(s, PREF_GX_DIRECTORY) {
            *self.gx_directory.borrow_mut() = v.to_string();
        }
        if let Some(n) = ini_read_number(&ini, s, PREF_OUTPUT_TYPE) {
            self.put_output_type(n.max(0).min(3));
        }
        true
    }

    /// Writes the settings to the ini file, section "Animation Recorder": name, rate and time from the edit captions (each only if the edit exists), delete-bitmaps from the checkbox state (if it exists), run, output directory, GX directory, and output type from the dropdown value (if it exists). Returns true.
    /// The ini file keeps entries in memory, so it is saved once at the end. Save errors are ignored.
    pub fn write_preferences(&self) -> bool {
        let path = self.ini_path.borrow().clone();
        let mut ini = IniFile::from_file(&path).unwrap_or_else(|_| IniFile::new());
        let s = PREF_SECTION;
        for (edit, key) in [(&self.name_edit, PREF_NAME), (&self.rate_edit, PREF_RATE), (&self.time_edit, PREF_TIME)] {
            if let Some(w) = edit.borrow().as_ref() {
                ini.write_entry(s, key, &w.get_caption());
            }
        }
        if let Some(w) = self.delete_check.borrow().as_ref() {
            let on = as_btn(w.as_ref()).expect("+0x208 is a cIGZWinBtn").is_checked();
            ini.write_number(s, PREF_DELETE_BITMAPS, i32::from(on));
        }
        ini.write_number(s, PREF_RUN, self.run());
        ini.write_entry(s, PREF_OUTPUT_DIRECTORY, &self.output_directory.borrow());
        ini.write_entry(s, PREF_GX_DIRECTORY, &self.gx_directory.borrow());
        if let Some(w) = self.type_group.borrow().as_ref() {
            let v = as_opt_grp(w.as_ref()).expect("+0x218 is a cIGZWinOptGrp").get_value();
            ini.write_number(s, PREF_OUTPUT_TYPE, v.cast_signed());
        }
        let _ = ini.save_to(&path);
        true
    }

    /// Keeps the GX directory if it is set and exists. Otherwise it becomes "<unknown>". When the game service is available, the parents of the app directory are searched, and the first one containing a "Bin/GX/" directory becomes the GX directory.
    /// Returns whether `gx.exe` exists in the GX directory.
    pub fn get_gx_directory(&self) -> bool {
        let keep = {
            let gx = self.gx_directory.borrow();
            !gx.is_empty() && DirectoryListing::does_directory_exist(&gx)
        };
        if !keep {
            *self.gx_directory.borrow_mut() = "<unknown>".to_string();
            if let Some(app) = ctx().try_sc4() {
                let mut dir = framework::string::EngineString::new();
                app.get_app_directory(&mut dir);
                let mut path: Vec<u8> = dir.as_str().as_bytes().to_vec();
                let mut parts: Vec<Vec<u8>> = Vec::new();
                let mut count: i32 = 2;
                loop {
                    let ok = split_directory(&path, &mut parts, &mut count);
                    if !(count == 2 && ok) {
                        break;
                    }
                    let parent = parts.get(1).cloned().unwrap_or_default();
                    let mut cand = parent.clone();
                    cand.extend_from_slice(b"Bin/GX/");
                    let cand = String::from_utf8_lossy(&cand).into_owned();
                    if DirectoryListing::does_directory_exist(&cand) {
                        *self.gx_directory.borrow_mut() = cand;
                        break;
                    }
                    path = parent;
                }
            }
        }
        let exe = format!("{}gx.exe", self.gx_directory.borrow());
        let found = file_exists(&exe);
        self.put_gx_found(u8::from(found));
        found
    }

    /// Sets the status text. When the timer is stopped: "Status: Stopped." with "Frame count: 0". Otherwise: "Status: Recording." with the current frame count.
    pub fn update_status_text(&self) {
        let text = if self.timer.is_timer_running() {
            format!("Status: Recording.\nFrame count: {}", self.frame_count())
        } else {
            "Status: Stopped.\nFrame count: 0".to_string()
        };
        let w = self.status_text.borrow().clone().expect("UpdateStatusText: null +0x158");
        w.set_caption(&text);
    }

    /// Releases every buffer in order, then empties the list. Returns true.
    pub fn destroy_internal_bitmaps(&self) -> bool {
        let v = std::mem::take(&mut *self.bitmaps.borrow_mut());
        for b in v {
            drop(b);
        }
        true
    }

    /// When `keep_existing` is set and a directory is already set, keeps it if it exists, or creates it if not. Otherwise stores the new directory, with a trailing '/' added unless it already ends in one.
    pub fn set_animation_output_directory(&self, dir: &str, keep_existing: bool) {
        if keep_existing {
            let cur = self.output_directory.borrow().clone();
            if !cur.is_empty() {
                if DirectoryListing::does_directory_exist(&cur) {
                    return;
                }
                if DirectoryListing::create_directory(&cur) {
                    return;
                }
            }
        }
        let mut d = self.output_directory.borrow_mut();
        *d = dir.to_string();
        if last_byte(&d) == Some(b'/') {
            return;
        }
        d.push('/');
    }

    /// The outline's area, inset by one pixel on each side. An empty width or height is set to 2 from the original left/top.
    pub fn get_current_capture_area(&self, out: &mut Rect) {
        let o = self.outline.borrow().clone().expect("GetCurrentCaptureArea: null +0x150");
        let a = o.get_area();
        let mut r = Rect {
            left: a.left.wrapping_add(1),
            top: a.top.wrapping_add(1),
            right: a.right.wrapping_sub(1),
            bottom: a.bottom.wrapping_sub(1),
        };
        if r.right <= r.left {
            r.right = a.left.wrapping_add(2);
        }
        if r.bottom <= r.top {
            r.bottom = a.top.wrapping_add(2);
        }
        *out = r;
    }

    /// Truncates names longer than 128 bytes to 128. Then keeps only bytes that are alphanumeric or spaces in the C locale. Bytes 0x80 and above are dropped, since they are not valid C-locale characters.
    pub fn fix_animation_name(name: &mut String) {
        let mut b: Vec<u8> = name.as_bytes().to_vec();
        if b.len() >= 129 {
            b.truncate(128);
        }
        let kept: Vec<u8> = b
            .into_iter()
            .filter(|&c| c < 0x80 && (c.is_ascii_alphanumeric() || c == b' ' || (0x09..=0x0d).contains(&c)))
            .collect();
        *name = String::from_utf8(kept).expect("ASCII");
    }

    /// Returns false without the game service or its image factory. For each frame, until a missing buffer or a failed save: reads the output type (no null check) and builds the file name "<dir><animation name> <run>_<frame>.<ext>", with the frame number offset by the current frame offset. The extension is png for type 2, bmp for type 1, and jpg otherwise.
    /// An existing file is removed, then the frame is saved at quality 100 and its name recorded. With no frames, returns true. Afterwards the frame offset is increased by the frame count.
    pub fn write_output_bitmaps(&self) -> bool {
        let Some(app) = ctx().try_sc4() else { return false };
        let Some(factory) = app.get_gimex_factory() else { return false };
        let name = self.animation_name.borrow().clone();
        let mut total = self.frame_count();
        let ok: bool;
        if total > 0 {
            let writer = factory.clone();
            let mut i: i64 = 0;
            loop {
                let buf = self.bitmaps.borrow().get(i.wrap::<usize>()).cloned().flatten();
                let Some(buf) = buf else {
                    ok = false;
                    break;
                };
                let t = {
                    let g = self.type_group.borrow().clone().expect("WriteOutputBitmaps: null +0x218");
                    as_opt_grp(g.as_ref()).expect("+0x218 is a cIGZWinOptGrp").get_value().cast_signed()
                };
                self.put_output_type(t);
                let ext = match t {
                    2 => "png",
                    1 => "bmp",
                    _ => "jpg",
                };
                let frame = (i.trunc::<u32>()).wrapping_add(self.frame_base().cast_unsigned()).cast_signed();
                let path = format!("{}{} {:03}_{:03}.{}", self.output_directory.borrow(), name, self.run(), frame, ext);
                if file_exists(&path) {
                    let _ = std::fs::remove_file(&path);
                }
                // The Window buffers GS hands out wrap Graphic's (graphic_bind::GBuf).
                let gbuf = buf.graphic_buffer().expect("RZ::GS buffers are graphic_bind::GBuf");
                let saved = writer.save_to_file_2(&framework::string::EngineString::from(path.as_str()), &*gbuf, 100);
                if saved {
                    self.written_files.borrow_mut().push(path);
                }
                total = self.frame_count();
                i += 1;
                if !(i < i64::from(total) && saved) {
                    ok = saved;
                    break;
                }
            }
        } else {
            ok = true;
        }
        self.put_frame_base(self.frame_base().wrapping_add(total));
        ok
    }

    /// Reads the output type (no null check). For types 1 to 3, shows the message "`AnimationFrames` written OK." with the output directory in the Animation Recorder title, and returns true. Otherwise returns false.
    /// The message box takes only the style argument here; the others are defaults.
    pub fn write_animated_graphic_file(&self) -> bool {
        let t = {
            let g = self.type_group.borrow().clone().expect("WriteAnimatedGraphicFile: null +0x218");
            as_opt_grp(g.as_ref()).expect("+0x218 is a cIGZWinOptGrp").get_value()
        };
        self.put_output_type(t.cast_signed());
        if t.wrapping_sub(1) >= 3 {
            return false;
        }
        let msg = format!("AnimationFrames written OK.\n\n Output is in {}", self.output_directory.borrow());
        let wm = self.get_window_manager().expect("WriteAnimatedGraphicFile: null window manager");
        wm.msg_box(&msg, PREF_SECTION, 0);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-30: constructor, Init, Start, Stop, CreateInternalBitmaps, WriteOutFinalBitmaps.
// ---------------------------------------------------------------------------------------------

/// Window ID of the recorder (Init, `SetID` 0x6acb1af1).
pub const RECORDER_ID: u32 = 0x6acb_1af1;
/// Window ID of the capture outline (Init, `SetID` 0x6acb1c40).
pub const OUTLINE_ID: u32 = 0x6acb_1c40;
/// Button IDs of WCM `CreateButton` in Init: Start/Stop, Close, Snap.
pub const BTN_START_ID: u32 = 0x0802_93a3;
pub const BTN_CLOSE_ID: u32 = 0x0802_93a4;
pub const BTN_SNAP_ID: u32 = 0x0802_93a5;
/// Interface ID of the screen capture extension, obtained from the graphics driver during init.
pub const IID_SCREEN_CAPTURE_EXTENSION: u32 = 0xe69b_fe2a;
/// Message Start posts to itself through the window manager.
pub const MSG_RECORD_FRAME: u32 = <msg::RecordFrame as MessageId>::ID;
/// `MsgBox` result Stop compares against (the "yes" button).
pub const MSG_BOX_YES: i32 = 0x5301_814c;

/// The 3D view window, looked up through `ctx().try_view3d_win`.
fn view3d_win() -> Option<WinRef> {
    ctx().try_view3d_win()
}

/// Looks up the animation tick manager service, using the same lookup as the animation tick manager helper elsewhere in this crate.
fn tick_manager() -> Option<Rc<dyn av_iface::AnimationTickManagerInterface>> {
    ::av_lib::sl_accessor::atm_typed()
}

use framework::x86::cvttsd2si as cvtt_f64;

use framework::cast::*;
use framework::x86::cvttss2si as cvtt_f32;

/// `GetText` of an edit kept as a window.
fn edit_text(w: &WinRef) -> String {
    av_win::controls::text_edit::query_text_edit(&**w).expect("a cIGZWinTextEdit").get_text_string()
}

impl WinAnimationRecorder {
    /// Creates the recorder with defaults: name "Animation", rate "100", time "5", delete-bitmaps on, a 128-frame maximum, a 0x8000000 cap on total frame area, output type 3, a flag set to 1, and the run, frame and timer counters zeroed. The timer is created with unit 4.
    /// When the game service is present, the ini path comes from the app's ini file path. Then the preferences are read.
    pub fn new() -> Rc<WinAnimationRecorder> {
        let r = Self::new_zeroed();
        *r.name.borrow_mut() = "Animation".to_string();
        *r.rate.borrow_mut() = "100".to_string();
        *r.time.borrow_mut() = "5".to_string();
        r.put_delete_bitmaps(1);
        r.put_max_frames(128);
        r.put_max_buffer_bytes(0x0800_0000);
        r.put_output_type(3);
        r.put_recording_tick_driven(1);
        if let Some(app) = ctx().try_sc4() {
            let mut s = framework::string::EngineString::new();
            app.get_app_ini_file_path(&mut s);
            *r.ini_path.borrow_mut() = s.as_str().to_string();
        }
        r.read_preferences();
        r
    }

    fn me_win(&self) -> WinRef {
        self.me.upgrade().expect("SC4WinAnimationRecorder alive")
    }

    fn outline_rc(&self) -> Rc<WinResizableOutline> {
        self.outline.borrow().clone().expect("+0x150 outline (no null check in the original)")
    }

    fn field_win(slot: &RefCell<Option<WinRef>>, what: &str) -> WinRef {
        slot.borrow().clone().unwrap_or_else(|| panic!("{what} (no null check in the original)"))
    }

    /// Without the graphics service, destroys any bitmaps and returns false.
    /// Frame count is the smaller of the frame count from rate and time and the 128-frame maximum. If width * height * frames (32-bit) exceeds the 0x8000000 cap, the frame count is reduced to the cap divided by width * height. Zero frames returns true.
    /// Otherwise creates one buffer per frame and initialises it at the capture area size with `{9, 32}`. A buffer that fails to initialise is released and ends the loop. A failed create or init destroys the bitmaps and returns false. The buffers are stored.
    pub fn create_internal_bitmaps(&self) -> bool {
        let Some(gs) = av_win::services::gs() else {
            self.destroy_internal_bitmaps();
            return false;
        };
        let mut n = (self.total_frames().cast_unsigned()).min(self.max_frames().cast_unsigned());
        let limit = self.max_buffer_bytes();
        let a = self.capture_area();
        let w = (a.right.cast_unsigned()).wrapping_sub(a.left.cast_unsigned());
        let h = (a.bottom.cast_unsigned()).wrapping_sub(a.top.cast_unsigned());
        let px = h.wrapping_mul(w);
        if px.wrapping_mul(n) > limit {
            n = limit / px;
        }
        if n == 0 {
            return true;
        }
        let mut i: u32 = 1;
        loop {
            let Some(buf) = gs.create_buffer() else {
                self.destroy_internal_bitmaps();
                return false;
            };
            let ok = buf.init(w, h, av_win::draw::color_type::ARGB8888);
            if ok {
                self.bitmaps.borrow_mut().push(Some(buf));
            } else {
                drop(buf);
            }
            let more = i < n;
            i = i.wrapping_add(1);
            if !(more && ok) {
                if ok {
                    return true;
                }
                break;
            }
        }
        self.destroy_internal_bitmaps();
        false
    }

    /// Returns true if both writing the bitmaps and writing the animated graphic file succeed. Otherwise shows the error "Animation write failed." in the Animation Recorder title and returns false.
    pub fn write_out_final_bitmaps(&self) -> bool {
        if self.write_output_bitmaps() && self.write_animated_graphic_file() {
            return true;
        }
        let wm = self.get_window_manager().expect("WriteOutFinalBitmaps: null window manager");
        wm.msg_box("Animation write failed.", PREF_SECTION, 0);
        false
    }

    /// Returns false if the timer is stopped. Otherwise resets the timer and the frame-time counter.
    /// With frames captured, asks "Would you like to write out the animation frames?" with yes/no buttons. On yes, writes the final bitmaps. Then destroys the internal bitmaps, sets the Start button caption back to "Start", disables the Snap button, and updates the status.
    /// Makes the outline resizable and movable again and clears flag 0x200000. If a run is active and the tick manager exists, resumes the animation system. Returns true.
    pub fn stop(&self) -> bool {
        if !self.timer.is_timer_running() {
            return false;
        }
        self.timer.reset();
        self.put_frames_remaining(0);
        if self.frame_count() != 0 {
            let wm = self.get_window_manager().expect("Stop: null window manager");
            let r = wm.msg_box("Would you like to write out the animation frames?", PREF_SECTION, 3);
            if r == MSG_BOX_YES {
                self.write_out_final_bitmaps();
            }
        }
        self.destroy_internal_bitmaps();
        Self::field_win(&self.btn_start, "+0x1f0").set_caption("Start");
        Self::field_win(&self.btn_200, "+0x200").set_flag(2, false);
        self.update_status_text();
        let o = self.outline_rc();
        o.set_resizing_and_moving(true, true);
        o.set_flag(0x200000, false);
        // The original looks the service up before testing `recording_tick_driven`; the
        //         lookup has no
        // visible effect, so the port only does it when `recording_tick_driven` is set.
        if self.recording_tick_driven() != 0
            && let Some(atm) = tick_manager()
        {
            atm.pause_animation_system(false);
        }
        true
    }

    /// Returns false if the timer is already running.
    /// Without the screen capture extension, shows "Screen capture extension not present." and returns false.
    /// Otherwise: if the output directory is set but missing, creates it, falling back to the app directory. The name from the edit is cleaned with `fix_animation_name`. The run number is incremented and the frame count reset. Frame rate and time come from the rate and time texts. The frame limit is (int)(1000 / rate * time), and is capped at the 128-frame maximum when no run is active. The frame-limit value is copied to a second counter.
    /// The capture area is read. If creating the internal bitmaps fails, returns false.
    /// Otherwise restarts the timer, sets the Start button caption to "Stop", enables Snap, posts message 0x8802d2ff to this window, and updates the status. The outline stops resizing (it can still move) and flag 0x200000 is set. If a run is active and the tick manager exists, pauses the animation system, sets the step tick time delta to rate * 1000, and sets a related counter to 4. The per-frame counter is reset to 0. Returns true.
    pub fn start(&self) -> bool {
        if self.timer.is_timer_running() {
            return false;
        }
        if self.screen_capture.borrow().is_none() {
            let wm = self.get_window_manager().expect("Start: null window manager");
            wm.msg_box("Screencapture cIGZGDriver extension not present.", PREF_SECTION, 0);
            return false;
        }
        let dir = self.output_directory.borrow().clone();
        if !dir.is_empty() && !DirectoryListing::does_directory_exist(&dir) {
            DirectoryListing::create_directory(&dir);
            if !DirectoryListing::does_directory_exist(&dir) {
                let mut s = framework::string::EngineString::from(dir.as_str());
                ::av_lib::sl_accessor::app_directory(&mut s);
                *self.output_directory.borrow_mut() = s.as_str().to_string();
            }
        }
        let mut name = edit_text(&Self::field_win(&self.name_edit, "+0x160"));
        Self::fix_animation_name(&mut name);
        *self.animation_name.borrow_mut() = name;
        self.put_run(self.run().wrapping_add(1));
        self.put_frame_count(0);
        let rate = edit_text(&Self::field_win(&self.rate_edit, "+0x190"));
        self.put_rate_ms(cvtt_f64(framework::xglobal::parse_float_english(rate.as_bytes())));
        let time = edit_text(&Self::field_win(&self.time_edit, "+0x1c0"));
        let t = framework::xglobal::parse_float_english(time.as_bytes()).to_f32_lossy();
        self.put_time_seconds(t);
        let r = self.rate_ms().to_f32_lossy();
        self.put_total_frames(cvtt_f32(1000.0f32 / r * t));
        self.written_files.borrow_mut().clear();
        if self.recording_tick_driven() == 0 && self.total_frames() > self.max_frames() {
            self.put_total_frames(self.max_frames());
        }
        self.put_frames_remaining(self.total_frames());
        let mut area = self.capture_area();
        self.get_current_capture_area(&mut area);
        self.put_capture_area(area);
        if !self.create_internal_bitmaps() {
            return false;
        }
        self.timer.restart();
        Self::field_win(&self.btn_start, "+0x1f0").set_caption("Stop");
        Self::field_win(&self.btn_200, "+0x200").set_flag(2, true);
        let wm = self.get_window_manager().expect("Start: null window manager");
        wm.post_message_to_target5(Some(&self.me_win()), MSG_RECORD_FRAME, 0, 0, 0);
        self.update_status_text();
        let o = self.outline_rc();
        o.set_resizing_and_moving(false, true);
        o.set_flag(0x200000, true);
        // As in Stop: the lookup only matters with `recording_tick_driven` set.
        if self.recording_tick_driven() != 0
            && let Some(atm) = tick_manager()
        {
            atm.pause_animation_system(true);
            atm.set_step_tick_time_delta((self.rate_ms().cast_unsigned()).wrapping_mul(1000));
            self.put_tick_countdown(4);
        }
        self.put_frame_base(0);
        true
    }

    /// A WinText label of Init: `SetArea`, `SetCaption`, SetFlag(0x200000, 1),
    /// SetBackgroundOpaque(false), `SetFont`, SetTextColor(0, black), `ChildAdd`.
    fn add_label(&self, font: Option<&Rc<dyn FontInterface>>, l: i32, t: i32, r: i32, b: i32, caption: &str) {
        use av_win::controls::text::WinTextInterface;
        let w = av_win::controls::text::new_text();
        w.set_area(l, t, r, b);
        w.set_caption(caption);
        w.set_flag(0x200000, true);
        w.set_background_opaque(false);
        w.set_font(font.cloned());
        w.set_text_color_idx_native(0, self.make_fill_color(0, 0, 0));
        let wr: WinRef = w;
        self.child_add(&wr);
    }

    /// A text edit (4607) made in Init: `SetArea`, SetFlag(512) (`written_files`),
    ///     SetText(text, false),
    /// `ChildAdd`.
    fn add_edit(&self, l: i32, t: i32, r: i32, b: i32, text: &str) -> WinRef {
        use av_win::controls::text_edit::WinTextEditInterface;
        let e = av_win::controls::text_edit::new_text_edit(4607);
        e.set_area(l, t, r, b);
        e.set_edit_flag(512);
        e.set_text_string(text, false);
        let wr: WinRef = e;
        self.child_add(&wr);
        wr
    }

    /// `CreateButton` of WCM (style 2) of Init (no null check).
    fn add_button(&self, wcm: &dyn av_win::ctrl_mgr::WinCtrlMgrInterface, id: u32, caption: &str) -> WinRef {
        wcm.create_button(id, caption, None, None, 0).expect("WCM CreateButton (no null check)")
    }

    /// Initialises the window through the `WinInterface` init entry point.
    fn init_impl(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let font = av_win::services::font_sys().expect("RZ::FO()").font_acquire("Arial MT", 0, 10, 0, true);
        self.set_id(RECORDER_ID);
        self.set_flag(0x1_0000, true);
        self.set_area(4, 4, 288, 103);
        self.set_fill_color_native(self.make_fill_color(140, 154, 174));
        self.put_outline_color(self.make_fill_color(0, 0, 0));
        av_win::win::base::init(self);
        self.get_gx_directory();
        self.add_label(font.as_ref(), 3, 7, 54, 27, "Name:");
        self.add_label(font.as_ref(), 3, 27, 53, 45, "Rate (ms):");
        self.add_label(font.as_ref(), 105, 27, 152, 45, "Time (s):");
        self.add_label(font.as_ref(), 3, 48, 52, 64, "Output:");
        {
            use av_win::controls::text::WinTextInterface;
            let st = av_win::controls::text::new_text();
            let wr: WinRef = st.clone();
            *self.status_text.borrow_mut() = Some(wr.clone());
            st.set_area(3, 67, 100, 98);
            st.set_flag(0x200000, true);
            st.set_background_opaque(false);
            st.set_font(font.clone());
            st.set_text_color_idx_native(0, self.make_fill_color(0, 0, 0));
            self.child_add(&wr);
        }
        self.update_status_text();
        let name = self.name.borrow().clone();
        *self.name_edit.borrow_mut() = Some(self.add_edit(57, 6, 183, 22, &name));
        let rate = self.rate.borrow().clone();
        *self.rate_edit.borrow_mut() = Some(self.add_edit(57, 27, 103, 44, &rate));
        let time = self.time.borrow().clone();
        *self.time_edit.borrow_mut() = Some(self.add_edit(146, 27, 183, 44, &time));

        let b = self.add_button(&*wcm, BTN_START_ID, "Start");
        *self.btn_start.borrow_mut() = Some(b.clone());
        as_btn(&*b).expect("cIGZWinBtn").set_btn_flag(32, false);
        b.set_area(96, 70, 152, 92);
        self.child_add(&b);
        let b = self.add_button(&*wcm, BTN_CLOSE_ID, "Close");
        *self.btn_1f8.borrow_mut() = Some(b.clone());
        as_btn(&*b).expect("cIGZWinBtn").set_btn_flag(32, false);
        b.set_area(159, 70, 215, 92);
        self.child_add(&b);
        let b = self.add_button(&*wcm, BTN_SNAP_ID, "Snap");
        *self.btn_200.borrow_mut() = Some(b.clone());
        b.set_flag(2, false);
        as_btn(&*b).expect("cIGZWinBtn").set_font_color(4, self.make_fill_color(128, 128, 128));
        as_btn(&*b).expect("cIGZWinBtn").set_btn_flag(32, false);
        b.set_area(222, 70, 278, 92);
        self.child_add(&b);

        let g = wcm.create_opt_grp(0, "", None).expect("WCM CreateOptGrp (no null check)");
        *self.type_group.borrow_mut() = Some(g.clone());
        {
            let og = as_opt_grp(&*g).expect("cIGZWinOptGrp");
            og.set_opt_grp_flag(1, false);
            og.set_opt_grp_flag(2, true);
            og.set_opt_grp_flag(4, false);
            og.set_opt_grp_flag(8, false);
            g.set_area(53, 44, 278, 68);
            og.opt_btn_add(1, "bmp", 0, None, None);
            og.opt_btn_add(2, "png", 0, None, None);
            og.opt_btn_add(3, "jpg", 0, None, None);
            og.set_value(3);
        }
        self.child_add(&g);

        if self.outline.borrow().is_none() {
            let view = view3d_win();
            let o = WinResizableOutline::new();
            // The constructor inlined here: `resizing` = 0x101 (resizing and
            //             moving).
            o.put_resizing(1);
            o.put_moving(1);
            *self.outline.borrow_mut() = Some(o.clone());
            o.set_id(OUTLINE_ID);
            o.set_flag(0x1_0000, true);
            o.set_area(100, 100, 262, 222);
            o.put_color_active(o.make_fill_color(140, 154, 174).cast_signed());
            o.put_color_drag(o.make_fill_color(190, 204, 224).cast_signed());
            o.put_color_inactive(o.make_fill_color(190, 90, 90).cast_signed());
            o.set_resizing_and_moving(true, true);
            let ow: WinRef = o;
            view.expect("SL::spView3DWin (no null check)").child_add(&ow);
        }
        drop(font);
        if self.screen_capture.borrow().is_none()
            && let Some(drv) = ctx().try_g_driver()
        {
            *self.screen_capture.borrow_mut() = drv
                .query_snapshot_extension()
                .is_some()
                .then(|| Rc::new(DriverScreenCapture(drv)) as Rc<dyn ScreenCaptureExtension>);
        }
        let o = self.outline_rc();
        let ow: WinRef = o.clone();
        if let Some(saver) = ctx().try_win_location_saver() {
            let (mut x, mut y) = (0i32, 0i32);
            if saver.get_window_restore_location_by_id(o.get_id().wrapping_add(1), &mut x, &mut y, true) {
                // The restored location is passed as the size.
                o.set_size(x, y);
            }
            saver.restore_window_location(Some(&ow), true);
            saver.restore_window_location(Some(&self.me_win()), true);
        }
        o.pull_to_front();
        o.set_flag(0x800, false);
        self.pull_to_front();
        self.set_flag(0x800, false);
        true
    }
}

/// The `GDriver` screen capture extension (the interface lookup 0xe69bfe2a, kept in
/// `screen_capture`):
/// its `CopyColorBuffer` method is the one `RecordCurrentFrame` calls. The game's is
/// [`DriverScreenCapture`].
pub trait ScreenCaptureExtension {
    /// Copies the given screen area into the buffer. Takes five arguments: x, y, width, height and buffer. Returns true when the copy returns a nonzero value.
    fn capture_to_buffer(&self, x: i32, y: i32, w: i32, h: i32, buffer: &Rc<dyn av_win::draw::BufferInterface>)
    -> bool;
}
framework::interface_id!(dyn ScreenCaptureExtension = IID_SCREEN_CAPTURE_EXTENSION);

/// The driver's snapshot extension as `screen_capture`: `CopyColorBuffer(x, y, w, h, buffer)` into
/// the frame's bitmap. Structure: the extension is borrowed from the driver, so the adapter keeps
/// the driver; a bitmap that is not a Graphic buffer cannot be filled (false, as a failed copy).
pub(crate) struct DriverScreenCapture(Rc<dyn graphic::simgl::driver::GDriverInterface>);

impl ScreenCaptureExtension for DriverScreenCapture {
    fn capture_to_buffer(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        buffer: &Rc<dyn av_win::draw::BufferInterface>,
    ) -> bool {
        let Some(ext) = self.0.query_snapshot_extension() else { return false };
        let Some(g) = buffer.graphic_buffer() else { return false };
        ext.copy_color_buffer(x, y, w, h, Some(g)).is_some()
    }
}

/// A capture extension that captures nothing (the tests that only need `screen_capture` set).
#[cfg(test)]
pub(crate) struct NoCapture;
#[cfg(test)]
impl ScreenCaptureExtension for NoCapture {
    fn capture_to_buffer(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _buffer: &Rc<dyn av_win::draw::BufferInterface>,
    ) -> bool {
        false
    }
}

/// The button command and the three button IDs handled by command dispatch.
/// Calls made from the message dispatch and command handler happen in a fixed order. The `_with` variants receive each call through a hook, so they can be intercepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecorderOp {
    /// Whether the timer is running: 0 or 1.
    IsTimerRunning,
    /// SysServPtr<AnimationTickManagerInterface> (`GetSystemService` 0x86ad10ec/0x86ad10ed): 1 if it was obtained.
    GetTickManager,
    StepAnimationSystem,
    /// Elapsed time on the timer.
    GetElapsedTime,
    /// Restarts the timer.
    RestartTimer,
    RecordCurrentFrame,
    Stop,
    Start,
    /// Window manager: PostMessage(this, 0x8802d2ff, 0, 0, 0).
    PostRecordFrame,
    /// `PostMsg(GetParentWin(), 1, this, 0, 0)`.
    PostCloseToParent,
}

pub const CMD_BUTTON: u32 = 0x2872_59f6;
pub const BTN_START: u64 = 0x0802_93a3;
pub const BTN_CLOSE: u64 = 0x0802_93a4;
pub const BTN_SNAP: u64 = 0x0802_93a5;

impl WinAnimationRecorder {
    /// Records one frame. Without the capture extension, returns false.
    /// When the frame index has reached the end of the buffer list, the recording is stopped and false is returned if it is not running. Otherwise the output bitmaps are written and the index is reset to 0.
    /// Returns false if the index is past the end or the buffer is null.
    /// The capture area is the outline's area inset by 1 on each side, and at least 1x1 (right = left + 2 and/or bottom = top + 2 when not greater). The extension copies that area into the buffer. On a nonzero result the index is incremented, the status text is updated, and true is returned.
    pub fn record_current_frame(&self) -> bool {
        self.record_current_frame_with(
            &mut |r: &Self| {
                r.stop();
            },
            &mut |r: &Self| {
                r.write_output_bitmaps();
            },
            &mut |r: &Self| r.update_status_text(),
        )
    }

    /// Takes the stop, write-output and status-text steps as callbacks so the body can be exercised and logged by tests.
    /// Both index comparisons against the buffer length are unsigned after sign-extending the index, so a negative index counts as past the end. Hence the `as i64 as u64` conversion.
    pub fn record_current_frame_with(
        &self,
        stop: &mut dyn FnMut(&Self),
        write_output_bitmaps: &mut dyn FnMut(&Self),
        update_status_text: &mut dyn FnMut(&Self),
    ) -> bool {
        if self.screen_capture.borrow().is_none() {
            return false;
        }
        let len = self.bitmaps.borrow().len() as u64;
        if i64::from(self.frame_count()).cast_unsigned() >= len {
            if self.recording_tick_driven() == 0 {
                stop(self);
                return false;
            }
            write_output_bitmaps(self);
            self.put_frame_count(0);
        }
        let idx = i64::from(self.frame_count()).cast_unsigned();
        if self.bitmaps.borrow().len() as u64 <= idx {
            return false;
        }
        let Some(buf) = self.bitmaps.borrow()[idx.wrap::<usize>()].clone() else { return false };
        let a = self.outline_rc().get_area();
        let left = a.left.wrapping_add(1);
        let right = a.right.wrapping_sub(1);
        let top = a.top.wrapping_add(1);
        let bottom = a.bottom.wrapping_sub(1);
        let cap_right = if right > left { right } else { a.left.wrapping_add(2) };
        let cap_bottom = if bottom > top { bottom } else { a.top.wrapping_add(2) };
        self.put_capture_area(Rect { left: left, top: top, right: cap_right, bottom: cap_bottom });
        let ok = {
            let b = self.screen_capture.borrow();
            let ext = b.as_ref().expect("+0x230: the screen capture extension");
            ext.capture_to_buffer(left, top, cap_right.wrapping_sub(left), cap_bottom.wrapping_sub(top), &buf)
        };
        if !ok {
            return false;
        }
        self.put_frame_count(self.frame_count().wrapping_add(1));
        update_status_text(self);
        true
    }

    /// Messages other than the frame tick go to the base window handler.
    /// The frame tick does nothing (returns true) while the timer is stopped. While running with the output set, the tick manager service is fetched and the frame countdown is decremented. When it reaches 0, a frame is recorded and the animation system is stepped; the remaining count is then decremented (0: stop, otherwise the countdown is reset to 4).
    /// Otherwise, once the elapsed time reaches the rate, a frame is recorded, the timer is restarted, and the remaining count is decremented (0: stop).
    /// The window manager then posts the message back to this window. Returns true.
    pub fn do_message_impl(&self, m: &mut av_win::Message) -> bool {
        if m.msg_type != MSG_RECORD_FRAME {
            return av_win::win::base::do_message(self, m);
        }
        let mut atm: Option<Rc<dyn av_iface::AnimationTickManagerInterface>> = None;
        self.record_frame_message_with(&mut |r, op| match op {
            RecorderOp::IsTimerRunning => u32::from(r.timer.is_timer_running()),
            RecorderOp::GetTickManager => {
                atm = tick_manager();
                u32::from(atm.is_some())
            }
            RecorderOp::StepAnimationSystem => {
                atm.as_ref().expect("ATM").step_animation_system();
                0
            }
            RecorderOp::GetElapsedTime => r.timer.get_elapsed_time(),
            RecorderOp::RestartTimer => {
                r.timer.restart();
                0
            }
            RecorderOp::RecordCurrentFrame => u32::from(r.record_current_frame()),
            RecorderOp::Stop => {
                r.stop();
                0
            }
            RecorderOp::Start => {
                r.start();
                0
            }
            RecorderOp::PostRecordFrame => {
                let wm = r.get_window_manager().expect("DoMessage: null window manager");
                wm.post_message_to_target5(Some(&r.me_win()), MSG_RECORD_FRAME, 0, 0, 0);
                0
            }
            RecorderOp::PostCloseToParent => unreachable!(),
        })
    }

    /// The frame-tick handling, with the timer, tick manager, `RecordCurrentFrame`, Stop, `StepAnimationSystem` and the window manager's `PostMessage` calls all routed through `op`, in a fixed order.
    /// The service lookup happens before the running check, and the elapsed time is compared unsigned.
    pub fn record_frame_message_with(&self, op: &mut dyn FnMut(&Self, RecorderOp) -> u32) -> bool {
        if op(self, RecorderOp::IsTimerRunning) == 0 {
            return true;
        }
        let has_atm = op(self, RecorderOp::GetTickManager) != 0;
        if self.recording_tick_driven() != 0 && has_atm {
            let countdown = self.tick_countdown().wrapping_sub(1);
            self.put_tick_countdown(countdown);
            if countdown == 0 {
                op(self, RecorderOp::RecordCurrentFrame);
                op(self, RecorderOp::StepAnimationSystem);
                let remaining = self.frames_remaining().wrapping_sub(1);
                self.put_frames_remaining(remaining);
                if remaining == 0 {
                    op(self, RecorderOp::Stop);
                } else {
                    self.put_tick_countdown(4);
                }
            }
        } else if op(self, RecorderOp::GetElapsedTime) >= self.rate_ms().cast_unsigned() {
            op(self, RecorderOp::RecordCurrentFrame);
            op(self, RecorderOp::RestartTimer);
            let left_count = self.frames_remaining().wrapping_sub(1);
            self.put_frames_remaining(left_count);
            if left_count == 0 {
                op(self, RecorderOp::Stop);
            }
        }
        op(self, RecorderOp::PostRecordFrame);
        true
    }

    /// Only the command `0x287259f6` is handled. Start (`0x80293a3`) toggles between Start and Stop depending on the timer. Snap (`0x80293a5`) records a frame while running. Close (`0x80293a4`) stops a running recording and posts message 1 (this) to the parent window.
    /// Always returns true.
    pub fn on_command_impl(&self, code: u32, button_id: u64) -> bool {
        self.on_command_with(code, button_id, &mut |r, op| match op {
            RecorderOp::IsTimerRunning => u32::from(r.timer.is_timer_running()),
            RecorderOp::Start => {
                r.start();
                0
            }
            RecorderOp::Stop => {
                r.stop();
                0
            }
            RecorderOp::RecordCurrentFrame => u32::from(r.record_current_frame()),
            RecorderOp::PostCloseToParent => {
                let parent = r.get_parent_win();
                r.post_msg5(parent.as_ref(), 1, r.win.handle(), 0, 0);
                0
            }
            _ => unreachable!(),
        })
    }

    /// Command handling, with the timer query, Start, Stop, `RecordCurrentFrame` and the post to the parent window (message 1, this) all routed through `op`, in a fixed order.
    pub fn on_command_with(&self, code: u32, button_id: u64, op: &mut dyn FnMut(&Self, RecorderOp) -> u32) -> bool {
        if code != CMD_BUTTON {
            return true;
        }
        match button_id {
            BTN_START => {
                if op(self, RecorderOp::IsTimerRunning) == 0 {
                    op(self, RecorderOp::Start);
                } else {
                    op(self, RecorderOp::Stop);
                }
            }
            BTN_SNAP => {
                if op(self, RecorderOp::IsTimerRunning) != 0 {
                    op(self, RecorderOp::RecordCurrentFrame);
                }
            }
            BTN_CLOSE => {
                if op(self, RecorderOp::IsTimerRunning) != 0 {
                    op(self, RecorderOp::Stop);
                }
                op(self, RecorderOp::PostCloseToParent);
            }
            _ => {}
        }
        true
    }

    /// Shuts down only if initialised. Stops a running recording.
    /// If a window location saver is available, saves the outline's location and its size (width and height read first) under the outline's ID + 1, and saves this window's location.
    /// Destroys the internal bitmaps, writes preferences, and releases the capture extension.
    /// Removes the outline from the 3D view window (when one is set) and releases it, then releases the child windows. Then runs the base window shutdown.
    pub fn shutdown_impl(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            if self.timer.is_timer_running() {
                self.stop();
            }
            if let Some(saver) = ctx().try_win_location_saver() {
                let o = self.outline_rc();
                let (w, h) = (o.get_w(), o.get_h());
                let ow: WinRef = o.clone();
                saver.save_window_location(Some(&ow));
                saver.save_window_location_by_id(o.get_id().wrapping_add(1), w, h);
                saver.save_window_location(Some(&self.me_win()));
            }
            self.destroy_internal_bitmaps();
            self.write_preferences();
            drop(self.screen_capture.borrow_mut().take());
            let o = self.outline.borrow().clone();
            if let Some(o) = o {
                if let Some(v) = view3d_win() {
                    let ow: WinRef = o.clone();
                    v.child_remove(&ow);
                }
                drop(o);
                drop(self.outline.borrow_mut().take());
            }
            for slot in [
                &self.status_text,
                &self.name_edit,
                &self.rate_edit,
                &self.time_edit,
                &self.btn_start,
                &self.btn_1f8,
                &self.btn_200,
                &self.delete_check,
                &self.type_group,
            ] {
                drop(slot.borrow_mut().take());
            }
        }
        av_win::win::base::shutdown(self)
    }
}

impl Drop for WinAnimationRecorder {
    /// Dropping releases the timer, the buffer vector's storage (no explicit release), the strings and the string vector, and the base window. The fields drop with the struct.
    fn drop(&mut self) {}
}

impl WinInterface for WinAnimationRecorder {
    av_win::impl_win_plumbing!(win);

    /// Returns true when already initialised.
    /// Sets up the Arial MT 10pt font, then the window ID, flag, area (4, 4, 288, 103), fill colour (140, 154, 174) and black colour. Initialises the base window and looks up the GX directory.
    /// Adds the labels "Name:", "Rate (ms):", "Time (s):" and "Output:", the status text, and the Name, Rate and Time edits with their strings.
    /// Adds the Start, Close and Snap buttons, with Snap disabled and grey, and the bmp/png/jpg option group set to 3.
    /// Without an outline, creates one (ID `0x6acb1c40`, area (100, 100, 262, 222), with its three colours) and adds it to the 3D view window.
    /// Releases the font. Obtains the capture extension from the graphics driver's query interface when it is unset.
    /// With a location saver, restores the outline's saved size (from ID + 1) and both windows' locations.
    /// Brings the outline and this window to front, clearing the flag 0x800. Returns true.
    fn init(&self) -> bool {
        self.init_impl()
    }

    /// Shuts the window down; see `shutdown_impl`.
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Handles a window message; see `do_message_impl`.
    fn do_message(&self, m: &mut av_win::Message) -> bool {
        self.do_message_impl(m)
    }

    /// Handles a command; see `gz_on_command_impl`.
    fn on_command(&self, code: u32, button_id: u64) -> bool {
        self.on_command_impl(code, button_id)
    }

    /// Left mouse down: when mouse capture is acquired, the point is stored for dragging. Returns true.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !set_capture(self) {
            return true;
        }
        self.put_mouse_x(x);
        self.put_mouse_y(y);
        true
    }

    /// Left mouse up: while capturing, mouse capture is released. Returns true.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !am_capturing(self) {
            return true;
        }
        release_capture(self);
        true
    }

    /// Mouse move: while capturing, the window is moved by the pointer's offset from the mouse-down point, which is stored unchanged. Returns true.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !am_capturing(self) {
            return true;
        }
        let (mx, my) = (self.mouse_x(), self.mouse_y());
        self.win_offset(x.wrapping_sub(mx), y.wrapping_sub(my));
        self.put_mouse_x(mx);
        self.put_mouse_y(my);
        true
    }

    /// Paints the window: locks the drawing buffer, fills the draw area with the fill colour, and unlocks.
    /// Then locks again and draws a 1-pixel outline of that area in the outline colour, and unlocks. Returns true.
    fn on_paint(&self) -> bool {
        // The original uses `buffer_to_draw_to_ref` without a null check.
        let Some(buf) = self.win.buffer_to_draw_to_ref() else { return true };
        let a = self.win.area_to_draw_to();
        if buf.lock(0x8001) {
            let c = self.get_fill_color_native();
            buf.fill(c, &a, None);
            buf.unlock(0x8001);
        }
        if !buf.lock(0x8008) {
            return true;
        }
        av_win::draw_support::draw_rectangle_outline_buffer(buf.as_ref(), &a, self.outline_color(), 1);
        buf.unlock(0x8008);
        true
    }
}

#[cfg(test)]
mod tests_fix_name_and_preferences;

#[cfg(test)]
mod tests_ctor_init_start_stop;

#[cfg(test)]
mod tests_driver_screen_capture {
    //! The capture extension is obtained from the graphics driver's snapshot interface. Recording calls its `CopyColorBuffer` with the capture rectangle and the frame bitmap.
    //! This runs the game's adapter on a null-sink driver with no GPU.
    use super::*;
    use graphic::wgpu_driver::NullDriver;

    /// The IID Init asks for (the old 0xe69c4a2a matched nothing, so `screen_capture`
    ///     stayed null and no
    /// frame was ever captured).
    #[test]
    fn screen_capture_iid_is_the_drivers_snapshot_extension() {
        assert_eq!(IID_SCREEN_CAPTURE_EXTENSION, 0xe69b_fe2a);
        assert_eq!(IID_SCREEN_CAPTURE_EXTENSION, crate::win_snapshot::IID_SNAPSHOT_CAPTURE);
    }

    /// `capture_to_buffer` hands the frame's own Graphic buffer to `CopyColorBuffer` (the
    /// buffer is filled in place, no new one is made, so `GS()` is not needed) and reports
    /// the copy; the buffer keeps its size and becomes the driver's A8R8G8B8 (type 9).
    #[test]
    fn capture_to_buffer_copies_into_the_frame_bitmap() {
        let d: Rc<dyn graphic::simgl::driver::GDriverInterface> = NullDriver::new_null_ready(64, 48);
        let cap = DriverScreenCapture(d);
        let g: Rc<dyn graphic::BufferInterface> = graphic::PixelBuffer::new();
        assert!(g.init(20, 12, graphic::BufferColorType::new(9, 32)));
        let frame: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(g.clone()));
        assert!(cap.capture_to_buffer(4, 4, 20, 12, &frame));
        assert_eq!((g.width(), g.height()), (20, 12));
        assert_eq!(g.get_color_type(), graphic::BufferColorType::new(9, 32));
    }

    /// A frame bitmap that is not a Graphic buffer cannot be filled: false, as a failed copy.
    #[test]
    fn capture_to_buffer_without_graphic_buffer_fails() {
        let d: Rc<dyn graphic::simgl::driver::GDriverInterface> = NullDriver::new_null_ready(32, 32);
        let frame: Rc<dyn av_win::draw::BufferInterface> = av_win::testing::MemBuffer::new(8, 8);
        assert!(!DriverScreenCapture(d).capture_to_buffer(0, 0, 8, 8, &frame));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<OutlineState>();
        assert_plain::<AnimationRecorderState>();
    }
}
