//! Load screen: a screen-sized buffer painted with a tiled background, the city's region-view thumbnail alpha-blended in the middle, three caption lines (the caption and the tips taken from a shuffled list) and, in the obliteration mode, one line on white.
//! Fields: ref count, buffer, thumbnail color and alpha, two fonts, the tips list, three caption strings, colors, screen and text rects, background, timer, and flags.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::sl;
use av_win::controls::value_support::Timer;
use av_win::draw::FontInterface;
use framework::cast::*;
use framework::math::Rect;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;
use framework::{EngineString, Object};
use graphic::buffer::BufferInterface;

/// Querying the progress-screen interface id `0x452294aa` returns this object.
pub const IID_PROGRESS_SCREEN: u32 = 0x452294aa;
/// Querying the generic unknown interface id (1) is also answered.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Message type of Init's `AddNotification`, Shutdown's `RemoveNotification` and `DoMessage` (651370176).
pub const MSG_PROGRESS_SCREEN: u32 = <msg::CityPreInit as MessageId>::ID;
/// The two font slots are looked up from the system font manager during `init` using ids 178026867 and 1251768688.
pub const FONT_ID_30: i32 = 0x0a9c_7973;
pub const FONT_ID_38: i32 = 0x4a9c_7970;
/// cSLBuffer key of the tiled background (Init) and of the default thumbnails (`DoMessage`).
pub const BUFFER_TYPE: u32 = 0x856d_dbac;
pub const BUFFER_GROUP: u32 = 0x6a1e_ed2c;
pub const BACKGROUND_INSTANCE: u32 = 0x4a28_05ff;
/// `LoadString` group and first instance of the tips (Init: 1247588721, 174975797).
pub const TIPS_GROUP: u32 = 0x4a5c_b171;
pub const TIPS_FIRST_INSTANCE: u32 = 0x0a6d_eb35;
/// cSLString of `RepaintForObliterationProgress` (1780686506, -897450096, true).
pub const OBLITERATION_TEXT_GROUP: u32 = 0x6a23_1eaa;
pub const OBLITERATION_TEXT_INSTANCE: u32 = 0xca81_ff90;
const LOCK_FILL: u32 = 0x8001;
const LOCK_TILE: u32 = 0x8010;
const LOCK_BLEND: u32 = 0x8080;
/// Repaint unlocks the screen buffer with 0x8040 (32832) after locking it with 0x8080: kept.
const UNLOCK_BLEND: u32 = 0x8040;
const LOCK_THUMB: u32 = 0x40;
/// The read lock of a picture's pixels.
const LOCK_READ: u32 = 0x800;

/// Default thumbnail instance ids, indexed by base terrain type then city size type, for the color and alpha thumbnails used when a save's thumbnails cannot be read (see `do_message`).
pub const DEFAULT_SNAP_INSTANCES: [[(u32, u32); 3]; 2] = [
    [(0x6a23_1946, 0x6a23_1947), (0xea23_195d, 0xea23_195e), (0x0a23_12d9, 0x0a23_12d8)],
    [(0x6a6c_a89e, 0x6a6c_a89f), (0x6a6c_a6df, 0x6a6c_a6de), (0x0a6c_ab89, 0x0a6c_ab88)],
];

/// The default thumbnail instances for a base terrain type and city size type. A size beyond the largest default art
/// (the 512x512 giant city) uses the largest city's art, and an unknown terrain type uses the first terrain's.
pub fn default_snap_instances(terrain: usize, size: usize) -> (u32, u32) {
    let row = &DEFAULT_SNAP_INSTANCES[terrain.min(DEFAULT_SNAP_INSTANCES.len() - 1)];
    row[size.min(row.len() - 1)]
}

/// This exists only in Avenue: the widest city picture the original draws (a large city's: 512 pixels and a column on
/// each side). Only a giant city's picture is wider.
pub const ORIGINAL_MAX_PICTURE_WIDTH: i32 = 514;

/// The rows the repaint takes off the room below a city picture: it draws the picture this many rows higher than
/// centred, half of them above the middle of the screen.
pub const PICTURE_RAISE: i32 = 60;

/// This exists only in Avenue: the whole factor a city picture of `picture` pixels is shrunk by on a load screen of
/// `screen` pixels, so it fits across the screen and between the caption band at the top (its bottom `text_bottom`
/// rows down) and as much room at the bottom, less the repaint's [`PICTURE_RAISE`]: the smallest that fits. 1 for a picture no wider than the original's
/// widest ([`ORIGINAL_MAX_PICTURE_WIDTH`]), which the load screen draws as the original does.
pub fn picture_shrink_factor(picture: (i32, i32), screen: (i32, i32), text_bottom: i32) -> i32 {
    if picture.0 <= ORIGINAL_MAX_PICTURE_WIDTH {
        return 1;
    }
    let bands = text_bottom.saturating_mul(2).saturating_add(PICTURE_RAISE);
    let room = (screen.0.max(1), screen.1.saturating_sub(bands).max(1));
    let fit = |size: i32, room: i32| size.saturating_add(room - 1) / room;
    fit(picture.0, room.0).max(fit(picture.1, room.1)).max(1)
}

/// This exists only in Avenue: `src` shrunk by the whole factor `k`, in its colour type: each pixel the rounded
/// average, byte by byte, of the `k` x `k` pixels it stands for. `None` when nothing is left (a picture smaller than
/// `k`) or a buffer cannot be made.
pub fn shrink_picture(src: &dyn BufferInterface, k: i32) -> Option<Rc<dyn BufferInterface>> {
    let a = src.get_buffer_area();
    let (w, h) = (a.right.wrapping_sub(a.left) / k.max(1), a.bottom.wrapping_sub(a.top) / k.max(1));
    if w <= 0 || h <= 0 || k < 1 {
        return None;
    }
    let out = graphic::buffer::PixelBuffer::new();
    if !out.init(w.cast_unsigned(), h.cast_unsigned(), src.get_color_type()) || !src.lock(LOCK_READ) {
        return None;
    }
    let ku = k.cast_unsigned();
    let count = ku * ku;
    for y in 0..h.cast_unsigned() {
        for x in 0..w.cast_unsigned() {
            let mut sum = [0u32; 4];
            for sy in 0..ku {
                for sx in 0..ku {
                    let p = src.get_pixel(x * ku + sx, y * ku + sy);
                    for (i, s) in sum.iter_mut().enumerate() {
                        *s += p >> (8 * i) & 0xff;
                    }
                }
            }
            let mean = sum.iter().enumerate().fold(0u32, |v, (i, s)| v | ((s + count / 2) / count) << (8 * i));
            out.set_pixel(x, y, mean);
        }
    }
    src.unlock(LOCK_READ);
    Some(out)
}

/// Shuffles like libc++'s `random_shuffle` using the given generator: nothing for fewer than 2 elements; otherwise, for each position but the last, draws a uniform index over the remaining count and swaps through a temporary, even for a draw of 0 (which leaves the element in place).
/// The shared helpers only provide the default-generator overload, so this generic version lives here.
pub fn random_shuffle_rz<T>(v: &mut [T], rng: &mut Random) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let mut d = n.trunc::<u32>();
    for i in 0..n - 1 {
        let k = rng.random_uint32_uniform(d) as usize;
        v.swap(i, i + k);
        d = d.wrapping_sub(1);
    }
}

fn sl_gs() -> Option<Rc<dyn sl::GraphicSystemInterface>> {
    ctx().try_gs()
}

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The fonts draw on `Window`'s buffer interface: the screen buffer goes through av_win's adapter.
fn font_target(buf: &Rc<dyn BufferInterface>) -> Rc<dyn av_win::draw::BufferInterface> {
    Rc::new(av_win::graphic_bind::GBuf(buf.clone()))
}

/// Byte offset of row `y`: `stride * y` computed in 32-bit arithmetic as Repaint does, then zero-extended.
fn row_off(stride: u32, y: i32) -> usize {
    stride.wrapping_mul(y.cast_unsigned()) as usize
}

/// This exists only in Avenue (screen presentation, below the game's interfaces;
/// docs/ARCHITECTURE.md "Where 1:1 applies"): what shows a repainted load screen in the window.
/// The original draws the buffer into the GL back buffer, and its flush puts it on screen
/// while the city loads synchronously. Here the window shows the front end's compositor, whose
/// frames come from the present tick, which does not run during the load: the hook hands the
/// load screen's pixels (B, G, R, A rows, `width * 4` bytes each, opaque) to the front end.
/// Arguments: bytes, width, height.
pub type PresentHook = Rc<dyn Fn(&[u8], u32, u32)>;

thread_local! {
    static PRESENT_HOOK: RefCell<Option<PresentHook>> = const { RefCell::new(None) };
}

/// Installs (Some) or removes (None) the [`PresentHook`] of this (the game's) thread.
pub fn set_present_hook(hook: Option<PresentHook>) {
    let _ = PRESENT_HOOK.try_with(|h| *h.borrow_mut() = hook);
}

/// `buf`'s pixels as opaque B, G, R, A bytes (rows of `width * 4`), with its width and height;
/// None for an empty buffer or one without bits. The 32-bit X8R8G8B8/A8R8G8B8 layouts are copied
/// as they are (the screen's bytes); any other layout goes through `ConvertNativeValueToRGB`. A
/// read lock (no change counter bump, flags restored): the buffer is not modified.
pub fn buffer_to_bgra(buf: &dyn BufferInterface) -> Option<(Vec<u8>, u32, u32)> {
    use graphic::color_type::ct;
    let a = buf.get_buffer_area();
    let (w, h) = (a.right.wrapping_sub(a.left), a.bottom.wrapping_sub(a.top));
    if w <= 0 || h <= 0 || !buf.lock(LOCK_THUMB) {
        return None;
    }
    let (w, h) = (w.cast_unsigned(), h.cast_unsigned());
    let ty = buf.get_color_type();
    let bits = buf.get_color_surface_bits();
    let stride = buf.get_color_surface_stride();
    let mut out = vec![0u8; w as usize * h as usize * 4];
    let raw32 = ty.bits_per_pixel == 32
        && matches!(ty.color_type, ct::XRGB8888 | ct::ARGB8888)
        && !bits.is_null()
        && stride >= (w * 4).cast_signed();
    for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
        if raw32 {
            // SAFETY: the buffer is locked and its bits hold `h` rows of `stride` bytes, so the start of row `y`
            // is inside the allocation.
            let start = unsafe { bits.add(y * stride.wrap::<usize>()) };
            // SAFETY: that row has at least `w` 4-byte pixels (checked above) and `row` is `w * 4` bytes.
            let src = unsafe { std::slice::from_raw_parts(start, row.len()) };
            row.copy_from_slice(src);
            row.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 0xff);
        } else {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let v = buf.get_pixel(x.trunc::<u32>(), y.trunc::<u32>());
                let (r, g, b) = buf.convert_native_value_to_rgb(v).unwrap_or((0, 0, 0));
                p.copy_from_slice(&[b, g, r, 0xff]);
            }
        }
    }
    buf.unlock(LOCK_THUMB);
    Some((out, w, h))
}

/// Hands the repainted load screen to the [`PresentHook`], if one is installed (see there).
fn present_to_window(buf: &dyn BufferInterface) {
    let Some(hook) = PRESENT_HOOK.try_with(|h| h.borrow().clone()).ok().flatten() else { return };
    if let Some((bytes, w, h)) = buffer_to_bgra(buf) {
        hook(&bytes, w, h);
    }
}

pub struct ProgressScreen {
    me: Weak<ProgressScreen>,
    /// The screen-sized buffer everything is drawn into.
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Region-view thumbnail (color).
    thumb_color: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Region-view thumbnail (alpha, low byte of each 32-bit pixel).
    thumb_alpha: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// `SystemFont(FONT_ID_30)`: lines 1 and 2, and the obliteration line.
    font_30: RefCell<Option<Rc<dyn FontInterface>>>,
    /// `SystemFont(FONT_ID_38)`: line 0.
    font_38: RefCell<Option<Rc<dyn FontInterface>>>,
    /// A list of shuffled strings, consumed from the back.
    tips: RefCell<Vec<EngineString>>,
    /// Three string lines.
    lines: [RefCell<EngineString>; 3],
    st: RefCell<ProgressScreenState>,
    /// The whole-screen rectangle.
    screen_rect: Rect,
    /// The tiled background.
    background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A timer (units 4, milliseconds).
    timer: Timer,
    /// Flag for the obliteration mode.
    obliteration: bool,
}

/// Plain-data members of `ProgressScreen`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct ProgressScreenState {
    /// Three line colors, then the background color (native values).
    colors: [u32; 4],
    /// The text rectangle: `screen_rect` with its own top and bottom.
    text_rect: Rect,
    /// Initialization done.
    initialized: bool,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<ProgressScreenState>();
};

crate::plain_state::plain_state_accessors!(ProgressScreen, st, {
    colors / put_colors: [u32; 4],
    text_rect / put_text_rect: Rect,
    initialized / put_initialized: bool,
});

impl ProgressScreen {
    /// Creates the screen with its buffer, thumbnail and font fields zeroed and three empty caption lines; both rects are set to `rect`; the timer uses unit 4 and is not initialized; the text rect's top is `rect.top + 12` and its bottom is `rect.top + 100`.
    pub fn new(rect: &Rect, obliteration: bool) -> Rc<Self> {
        let mut text = *rect;
        text.top = rect.top.wrapping_add(12);
        text.bottom = rect.top.wrapping_add(100);
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            buffer: RefCell::new(None),
            thumb_color: RefCell::new(None),
            thumb_alpha: RefCell::new(None),
            font_30: RefCell::new(None),
            font_38: RefCell::new(None),
            tips: RefCell::new(Vec::new()),
            lines: [
                RefCell::new(EngineString::new()),
                RefCell::new(EngineString::new()),
                RefCell::new(EngineString::new()),
            ],
            st: RefCell::new(ProgressScreenState { colors: [0; 4], text_rect: text, initialized: false }),
            screen_rect: *rect,
            background: RefCell::new(None),
            timer: Timer::new(4),
            obliteration,
        })
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|s| s as TargetRef)
    }

    /// Only acts when initialized. Shuts down and releases the buffer, destroys the tips from the back, stops the timer, releases the background and both fonts, and removes this as a notification listener for `MSG_PROGRESS_SCREEN`.
    pub fn shutdown(&self) {
        if !self.initialized() {
            return;
        }
        self.put_initialized(false);
        let buf = self.buffer.borrow().clone();
        if let Some(b) = buf {
            b.shutdown();
            self.buffer.borrow_mut().take();
        }
        {
            let mut tips = self.tips.borrow_mut();
            while tips.pop().is_some() {}
        }
        self.timer.stop();
        self.background.borrow_mut().take();
        self.font_30.borrow_mut().take();
        self.font_38.borrow_mut().take();
        // From Drop the Rc is gone (so the server cannot hold it): nothing to remove there.
        if let Some(t) = self.target() {
            sl_ms2().expect("SL::spMS2").unsubscribe::<msg::CityPreInit>(&t);
        }
    }

    pub fn init(&self) {
        if self.initialized() {
            return;
        }
        self.put_initialized(true);
        if let Some(t) = self.target() {
            sl_ms2().expect("SL::spMS2").subscribe::<msg::CityPreInit>(&t);
        }
        let f = av_win::services::wcm().expect("RZ::WCM").system_font(FONT_ID_30);
        *self.font_30.borrow_mut() = f;
        let f = av_win::services::wcm().expect("RZ::WCM").system_font(FONT_ID_38);
        *self.font_38.borrow_mut() = f;
        let f30 = self.font_30.borrow().clone();
        let f38 = self.font_38.borrow().clone();
        let (Some(f30), Some(f38)) = (f30, f38) else {
            return;
        };
        let mut text = self.text_rect();
        text.bottom = text.top + f30.get_line_height() * 2 + f38.get_line_height() + 15;
        self.put_text_rect(text);
        // Creates a new buffer from the graphics system, after releasing the old one.
        self.buffer.borrow_mut().take();
        let gs = sl_gs().expect("SL::spGS");
        let buf: Rc<dyn BufferInterface> = gs.create_buffer().expect("SL::spGS->CreateBuffer");
        *self.buffer.borrow_mut() = Some(buf.clone());
        let r = self.screen_rect;
        let w = r.right.wrapping_sub(r.left).cast_unsigned();
        let h = r.bottom.wrapping_sub(r.top).cast_unsigned();
        if buf.init(w, h, graphic::color_type::BufferColorType::of(1)) {
            let mut c = self.colors();
            if self.obliteration {
                c[0] = buf.convert_rgb_value_to_native(255, 0, 0);
                c[3] = buf.convert_rgb_value_to_native(255, 255, 255);
            } else {
                c[0] = buf.convert_rgb_value_to_native(255, 255, 255);
                c[1] = buf.convert_rgb_value_to_native(138, 150, 190);
                c[2] = buf.convert_rgb_value_to_native(118, 129, 163);
                c[3] = buf.convert_rgb_value_to_native(187, 204, 204);
            }
            self.put_colors(c);
            let bg = ::av_lib::sl_buffer::SLBuffer::from_ids(BUFFER_TYPE, BUFFER_GROUP, BACKGROUND_INSTANCE, 1, false);
            let Some(bgb) = bg.buffer.clone() else {
                self.shutdown();
                return;
            };
            *self.background.borrow_mut() = Some(bgb);
            drop(bg);
            let mut s = EngineString::new();
            let mut inst = TIPS_FIRST_INSTANCE;
            while ::av_lib::sl_string::load_string(&mut s, TIPS_GROUP, inst, None) {
                self.tips.borrow_mut().push(EngineString::from_str(s.as_str()));
                inst = inst.wrapping_add(1);
            }
            // Random(-1): seeded from the clock, then the shuffle (the 2 RNG uses).
            let mut rng = Random::new(u32::MAX);
            {
                let mut tips = self.tips.borrow_mut();
                random_shuffle_rz(&mut tips[..], &mut rng);
            }
            self.timer.start();
            // Sets the elapsed time to 1000 ms; unit 4 stores the value as given.
            self.timer.set_elapsed_time(1000);
            return;
        }
        self.shutdown();
    }

    /// If more than 999 ms have elapsed or caption line 1 is empty, the last tip moves to line 1 and the timer is reset to 0. Index 0 sets line 0 and clears lines 1 and 2. Then repaints.
    pub fn set_caption(&self, index: u32, text: &EngineString) {
        let elapsed = self.timer.get_elapsed_time();
        if elapsed > 999 || self.lines[1].borrow().as_str().is_empty() {
            let last = self.tips.borrow_mut().pop();
            if let Some(last) = last {
                self.timer.set_elapsed_time(0);
                *self.lines[1].borrow_mut() = last;
            }
        }
        if index == 0 {
            *self.lines[0].borrow_mut() = EngineString::from_str(text.as_str());
            for i in 1..3 {
                *self.lines[i].borrow_mut() = EngineString::new();
            }
        }
        self.repaint();
    }

    pub fn repaint_for_obliteration_progress(&self) {
        let Some(buf) = self.buffer.borrow().clone() else { return };
        let gs2 = ctx().gs2();
        let drv = ctx().g_driver();
        drv.clear_color(1.0, 1.0, 1.0, 1.0);
        drv.color_mask(true);
        drv.clear(0x4000);
        let c = self.colors();
        if buf.lock(LOCK_FILL) {
            buf.fill_all(c[3], None);
            buf.unlock(LOCK_FILL);
        }
        let font = self.font_30.borrow().clone().expect("+0x30 font");
        let target = font_target(&buf);
        let drawn = font.lock_surface_for_font_use(&target);
        if drawn {
            let s = ::av_lib::sl_string::SLString::from_ids(OBLITERATION_TEXT_GROUP, OBLITERATION_TEXT_INSTANCE, true);
            let bytes = s.string.as_str().as_bytes();
            let w = font.get_string_width(bytes);
            let tr = self.text_rect();
            let x = tr.right.wrapping_sub(w).wrapping_sub(tr.left) / 2;
            font.draw_text_line(&target, x, tr.top, bytes, c[0], c[3], None, None);
            font.unlock_surface_for_font_use(&target);
            gs2.render_buffer_to_screen(buf.as_ref(), &buf.get_buffer_area(), &self.screen_rect);
        }
        drv.flush();
        // Exists only in Avenue: shows what reached the screen above in the window (`PresentHook`).
        if drawn {
            present_to_window(buf.as_ref());
        }
    }

    /// This exists only in Avenue: shrinks a giant city's picture (its colour and its alpha alike) that is too large
    /// for the load screen by [`picture_shrink_factor`], so the screen shows the whole city with its background and
    /// captions around it. Every original city's picture is left as it is.
    fn fit_giant_picture(&self) {
        let (Some(col), Some(alp)) = (self.thumb_color.borrow().clone(), self.thumb_alpha.borrow().clone()) else {
            return;
        };
        let a = col.get_buffer_area();
        let sr = self.screen_rect;
        let k = picture_shrink_factor(
            (a.right.wrapping_sub(a.left), a.bottom.wrapping_sub(a.top)),
            (sr.right.wrapping_sub(sr.left), sr.bottom.wrapping_sub(sr.top)),
            self.text_rect().bottom.wrapping_sub(sr.top),
        );
        if k <= 1 {
            return;
        }
        if let (Some(c), Some(m)) = (shrink_picture(col.as_ref(), k), shrink_picture(alp.as_ref(), k)) {
            *self.thumb_color.borrow_mut() = Some(c);
            *self.thumb_alpha.borrow_mut() = Some(m);
        }
    }

    pub fn repaint(&self) {
        if self.obliteration {
            self.repaint_for_obliteration_progress();
            return;
        }
        let gs2 = ctx().gs2();
        let drv = ctx().g_driver();
        gs2.set_ui_rendering_mode();
        let dst = self.buffer.borrow().clone();
        let col = self.thumb_color.borrow().clone();
        let alp = self.thumb_alpha.borrow().clone();
        let (Some(dst), Some(col), Some(alp)) = (dst, col, alp) else {
            return;
        };
        let c = self.colors();
        if dst.lock(LOCK_FILL) {
            dst.fill_all(c[3], None);
            dst.unlock(LOCK_FILL);
        }
        if dst.lock(LOCK_TILE) {
            let bg = self.background.borrow().clone().expect("+0x100 background");
            let _ = bg.get_buffer_area();
            let src_rect = bg.get_buffer_area();
            let dst_rect = dst.get_buffer_area();
            graphic::blt::draw_extra::draw_blt_tiled(dst.as_ref(), bg.as_ref(), &src_rect, &dst_rect, 0, 0, None);
            dst.unlock(LOCK_TILE);
        }
        let sr = self.screen_rect;
        let a = col.get_buffer_area();
        let (left, top, right, bottom) = (a.left, a.top, a.right, a.bottom);
        let off_x = left.wrapping_sub(right).wrapping_add(sr.right) / 2;
        let off_y = top.wrapping_sub(PICTURE_RAISE).wrapping_sub(bottom).wrapping_add(sr.bottom) / 2;
        let thumb_area = col.get_buffer_area();
        let col_area = col.get_buffer_area();
        let (thumb_left, thumb_top, thumb_right, thumb_bottom) =
            (col_area.left, col_area.top, col_area.right, col_area.bottom);
        let dst_area = dst.get_buffer_area();
        let left_delta = thumb_left.wrapping_sub(thumb_area.left);
        let clip_left = thumb_left.max(thumb_area.left);
        let start_x = left_delta.max(0).wrapping_add(off_x);
        let top_delta = thumb_top.wrapping_sub(thumb_area.top);
        let clip_top = thumb_top.max(thumb_area.top);
        let start_y = top_delta.max(0).wrapping_add(off_y);
        let right_delta = thumb_right.wrapping_sub(thumb_area.right);
        let clip_right = if right_delta < 0 { thumb_right } else { thumb_area.right };
        let right_adj = (right_delta >> 31) & right_delta;
        let end_x = right.wrapping_sub(left).wrapping_add(off_x).wrapping_add(right_adj);
        let bottom_delta = thumb_bottom.wrapping_sub(thumb_area.bottom);
        let clip_bottom = if bottom_delta < 0 { thumb_bottom } else { thumb_area.bottom };
        let bottom_adj = (bottom_delta >> 31) & bottom_delta;
        let end_y = bottom.wrapping_sub(top).wrapping_add(off_y).wrapping_add(bottom_adj);
        let (buf_left, buf_top, buf_right, buf_bottom) = (dst_area.left, dst_area.top, dst_area.right, dst_area.bottom);
        let dst_x = buf_left.max(start_x);
        let skip_x = buf_left.wrapping_sub(start_x).max(0);
        let dst_y = buf_top.max(start_y);
        let skip_y = buf_top.wrapping_sub(start_y).max(0);
        let room_x = buf_right.wrapping_sub(end_x);
        let copy_right = if room_x < 0 { buf_right } else { end_x };
        let room_y = buf_bottom.wrapping_sub(end_y);
        let copy_bottom = if room_y < 0 { buf_bottom } else { end_y };
        let src_y = skip_y.wrapping_add(clip_top);
        if copy_right > dst_x && copy_bottom > dst_y && dst.lock(LOCK_BLEND) {
            if col.lock(LOCK_THUMB) {
                if alp.lock(LOCK_THUMB) {
                    // l51/l50: ConvertNativeValueToRGB's outputs live across the loops; the
                    // original starts them uninitialized (here 0).
                    let (mut r, mut g, mut b) = (0u8, 0u8, 0u8);
                    let row_count = ((room_y >> 31) & room_y).wrapping_add(clip_bottom);
                    let mut y = src_y;
                    while y < row_count {
                        let mut x = skip_x.wrapping_add(clip_left);
                        let x_end = ((room_x >> 31) & room_x).wrapping_add(clip_right);
                        let cbits = col.get_color_surface_bits();
                        let cstride = col.get_color_surface_stride().cast_unsigned();
                        let abits = alp.get_color_surface_bits();
                        let astride = alp.get_color_surface_stride().cast_unsigned();
                        let mut dx = dst_x;
                        while x < x_end {
                            let dy = y.wrapping_sub(src_y).wrapping_add(dst_y);
                            // SAFETY: both thumbnails are locked and x/y stay inside their areas (the intersection above).
                            let alpha = u32::from({
                                // SAFETY: the pointer comes from the live buffer this code owns or borrows; the offset is inside it.
                                let p = unsafe { abits.add(row_off(astride, y) + 4 * x.wrap::<usize>()) };
                                // SAFETY: `p` is that in-bounds element.
                                unsafe { *p }
                            });
                            if alpha != 0 {
                                // SAFETY: as above, the colour pixel (4 bytes) of the locked colour thumbnail.
                                let cp = unsafe { cbits.add(row_off(cstride, y) + 4 * x.wrap::<usize>()) };
                                // SAFETY: `cp` is inside the locked surface; read_unaligned needs no alignment.
                                let src = unsafe { (cp as *const u32).read_unaligned() };
                                let px = dst.get_pixel(dx.cast_unsigned(), dy.cast_unsigned());
                                if let Some((nr, ng, nb)) = dst.convert_native_value_to_rgb(px) {
                                    (r, g, b) = (nr, ng, nb);
                                }
                                let inv = alpha ^ 0xff;
                                r = (((u32::from(r) * inv + 128) >> 8) + (src >> 16)).trunc::<u8>();
                                g = (((u32::from(g) * inv + 128) >> 8) + (src >> 8)).trunc::<u8>();
                                b = (((u32::from(b) * inv + 128) >> 8) + src).trunc::<u8>();
                                let v = dst.convert_rgb_value_to_native(r, g, b);
                                dst.set_pixel(dx.cast_unsigned(), dy.cast_unsigned(), v);
                            }
                            x += 1;
                            dx += 1;
                        }
                        y += 1;
                    }
                    alp.unlock(LOCK_THUMB);
                }
                col.unlock(LOCK_THUMB);
            }
            dst.unlock(UNLOCK_BLEND);
        }
        let f30 = self.font_30.borrow().clone().expect("+0x30 font");
        let target = font_target(&dst);
        if f30.lock_surface_for_font_use(&target) {
            let tr = self.text_rect();
            let mut y = tr.top;
            for i in 0..3 {
                let font = if i == 0 { self.font_38.borrow().clone().expect("+0x38 font") } else { f30.clone() };
                let line = self.lines[i].borrow();
                let bytes = line.as_str().as_bytes();
                if !bytes.is_empty() {
                    let w = font.get_string_width(bytes);
                    let x = tr.right.wrapping_sub(w).wrapping_sub(tr.left) / 2;
                    font.draw_text_line(&target, x, y, bytes, c[i], c[3], None, None);
                }
                y = y.wrapping_add(font.get_line_height()).wrapping_add(2);
            }
            f30.unlock_surface_for_font_use(&target);
        }
        gs2.render_buffer_to_screen(dst.as_ref(), &dst.get_buffer_area(), &self.screen_rect);
        drv.flush();
        // Exists only in Avenue: shows the frame the original's flush would show, in the window
        // (`PresentHook`).
        present_to_window(dst.as_ref());
    }
}

impl Drop for ProgressScreen {
    /// Shuts down, then releases the background, the caption lines, the tips, the fonts, the thumbnails and the buffer, in that order.
    fn drop(&mut self) {
        self.shutdown();
        self.background.borrow_mut().take();
        self.tips.borrow_mut().clear();
        self.font_38.borrow_mut().take();
        self.font_30.borrow_mut().take();
        self.thumb_alpha.borrow_mut().take();
        self.thumb_color.borrow_mut().take();
        self.buffer.borrow_mut().take();
    }
}

impl Object for ProgressScreen {
    // Declares the interfaces this class exposes. AddRef and Release come from the reference-counted base with no extra side effects, so the defaults apply.
    framework::interfaces! { ProgressScreen {
        dyn MessageTarget2Interface,
        dyn Object,
    } }
}

impl MessageTarget2Interface for ProgressScreen {
    /// Only handles `MSG_PROGRESS_SCREEN` (otherwise returns false). Reads the city's region-view thumbnails from its save file into the color and alpha slots; if that fails, uses the defaults from `DEFAULT_SNAP_INSTANCES` for the region's base terrain type and the city size type (color type 9), each kept only if it loaded. Returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        if msg.get_type() != MSG_PROGRESS_SCREEN {
            return false;
        }
        let city = ctx().city();
        let mut path = EngineString::new();
        city.get_city_save_file_path(&mut path);
        self.thumb_color.borrow_mut().take();
        self.thumb_alpha.borrow_mut().take();
        let mut c: Option<Rc<dyn BufferInterface>> = None;
        let mut a: Option<Rc<dyn BufferInterface>> = None;
        let ok = ::av_lib::load_save_region_view_thumbnail::read_city_region_view_thumbnails_from_path(
            &path, &mut c, &mut a, None, None,
        );
        *self.thumb_color.borrow_mut() = c;
        *self.thumb_alpha.borrow_mut() = a;
        if !ok {
            let app = ctx().sc4();
            let terrain = app.get_region().expect("GetRegion").get_base_terrain_type();
            let size = city.get_city_size_type();
            let (ci, ai) = default_snap_instances(terrain.wrap::<usize>(), size.wrap::<usize>());
            let lc = ::av_lib::sl_buffer::SLBuffer::from_ids(BUFFER_TYPE, BUFFER_GROUP, ci, 9, false);
            let la = ::av_lib::sl_buffer::SLBuffer::from_ids(BUFFER_TYPE, BUFFER_GROUP, ai, 9, false);
            if let Some(b) = lc.buffer.clone() {
                *self.thumb_color.borrow_mut() = Some(b);
            }
            if let Some(b) = la.buffer.clone() {
                *self.thumb_alpha.borrow_mut() = Some(b);
            }
        }
        self.fit_giant_picture();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 512x512 giant city (size type 3) has no art of its own and falls back to the largest city's thumbnails.
    #[test]
    fn a_large_city_uses_the_largest_default_thumbnails() {
        for terrain in 0..DEFAULT_SNAP_INSTANCES.len() {
            assert_eq!(default_snap_instances(terrain, 3), DEFAULT_SNAP_INSTANCES[terrain][2]);
            assert_eq!(default_snap_instances(terrain, 1), DEFAULT_SNAP_INSTANCES[terrain][1]);
        }
        assert_eq!(default_snap_instances(9, 9), DEFAULT_SNAP_INSTANCES[1][2]);
    }
    use graphic::buffer::PixelBuffer;
    use graphic::color_type::{BufferColorType, ct};

    fn buffer(w: u32, h: u32, ty: u32) -> Rc<PixelBuffer> {
        let b = PixelBuffer::new();
        assert!(b.init(w, h, BufferColorType::of(ty)), "a {w}x{h} buffer of type {ty}");
        b
    }

    /// A repainted load screen is handed to the installed `PresentHook` as opaque B, G, R, A pixels at its size, the way the window's UI layer takes them. The buffer is only read: its lock state is restored.
    #[test]
    fn progress_screen_present_hook_receives_the_repainted_buffer() {
        let b = buffer(5, 3, ct::XRGB8888);
        let blue = b.convert_rgb_value_to_native(10, 20, 200);
        assert!(b.lock(LOCK_FILL));
        b.fill_all(blue, None);
        b.unlock(LOCK_FILL);
        b.set_pixel(4, 2, b.convert_rgb_value_to_native(255, 128, 1));
        type Frames = Rc<RefCell<Vec<(Vec<u8>, u32, u32)>>>;
        let got: Frames = Rc::default();
        let sink = got.clone();
        set_present_hook(Some(Rc::new(move |bytes: &[u8], w, h| sink.borrow_mut().push((bytes.to_vec(), w, h)))));
        present_to_window(b.as_ref());
        set_present_hook(None);
        present_to_window(b.as_ref());
        let got = got.borrow();
        assert_eq!(got.len(), 1, "one frame while the hook is installed, none after");
        let (bytes, w, h) = &got[0];
        assert_eq!((*w, *h, bytes.len()), (5, 3, 5 * 3 * 4));
        assert_eq!(&bytes[..4], &[200, 20, 10, 0xff]);
        assert_eq!(&bytes[(2 * 5 + 4) * 4..], &[1, 128, 255, 0xff]);
        assert!(!b.is_locked(), "the read lock is released");
    }

    /// Behaviour: a native format other than 32-bit X8R8G8B8 (R5G6B5 here) goes through the
    /// buffer's own `ConvertNativeValueToRGB`, so the hook gets the same colours the blitter
    /// would put on screen; an empty buffer gives nothing.
    #[test]
    fn progress_screen_bgra_converts_16_bit_buffers_and_skips_empty_ones() {
        let b = buffer(2, 2, ct::RGB565);
        let v = b.convert_rgb_value_to_native(255, 0, 255);
        b.set_pixel(1, 1, v);
        let (bytes, w, h) = buffer_to_bgra(b.as_ref()).expect("pixels");
        assert_eq!((w, h), (2, 2));
        let (r, g, bl) = b.convert_native_value_to_rgb(v).unwrap();
        assert_eq!(&bytes[12..], &[bl, g, r, 0xff]);
        assert_eq!(&bytes[..4], &[0, 0, 0, 0xff]);
        assert!(buffer_to_bgra(PixelBuffer::new().as_ref()).is_none());
    }
}

#[cfg(test)]
mod giant_picture_tests {
    use super::*;
    use graphic::buffer::PixelBuffer;
    use graphic::color_type::BufferColorType;

    /// Behaviour: a city picture no wider than the original's widest (514 pixels) is never shrunk, whatever the
    /// screen; a giant city's wider picture is shrunk by the smallest whole factor that fits it across the screen
    /// and between the caption bands at the top and the bottom (a whole-region mega city of 2050 x 1150 pixels by 2
    /// on 1440 x 900 and 1920 x 1080 screens, by 4 on 800 x 600), and left alone when it already fits.
    /// Why: the load screen draws the city's picture at its size in the middle; a mega city's picture is wider and
    /// taller than the screen, so it covered the whole load screen, its background and its captions.
    #[test]
    fn only_a_giant_picture_that_does_not_fit_is_shrunk() {
        assert_eq!(picture_shrink_factor((514, 330), (800, 600), 112), 1, "the largest original city");
        assert_eq!(picture_shrink_factor((514, 900), (800, 600), 112), 1, "an original picture is never shrunk");
        assert_eq!(picture_shrink_factor((2050, 1150), (1440, 900), 112), 2);
        assert_eq!(picture_shrink_factor((2050, 1150), (1920, 1080), 112), 2);
        assert_eq!(picture_shrink_factor((2050, 1150), (800, 600), 112), 4);
        assert_eq!(picture_shrink_factor((1030, 600), (1920, 1080), 112), 1, "a giant picture that fits");
        assert_eq!(picture_shrink_factor((1030, 600), (0, 0), 112), 1030, "no room: one pixel");
    }

    /// Behaviour: a giant picture is shrunk until it fits below the caption band once the repaint has raised it
    /// by [`PICTURE_RAISE`] (half of it above the middle): a 1030 x 830 picture fits the 856 rows between the
    /// bands of a 1920 x 1080 screen but not the 796 left once raised, so it is halved; whatever the screen, the
    /// shrunk picture's top and bottom stay between the bands.
    /// Why: the repaint draws the picture 30 rows above the middle, so a giant city's picture that just fit
    /// between the bands ran into the caption band at the top.
    #[test]
    fn a_giant_picture_clears_the_caption_band_after_the_repaint_raises_it() {
        assert_eq!(picture_shrink_factor((1030, 830), (1920, 1080), 112), 2);
        assert_eq!(picture_shrink_factor((1030, 796), (1920, 1080), 112), 1, "exactly fits once raised");
        assert_eq!(picture_shrink_factor((1030, 797), (1920, 1080), 112), 2, "one row too tall once raised");
        for (picture, screen, text_bottom) in [
            ((1794, 1152), (1366, 768), 112),
            ((2050, 1280), (1600, 1200), 112),
            ((1026, 1056), (2560, 1440), 140),
            ((1030, 830), (1920, 1080), 112),
        ] {
            let k = picture_shrink_factor(picture, screen, text_bottom);
            let (w, h) = (picture.0 / k, picture.1 / k);
            let top = (screen.1 - h - PICTURE_RAISE) / 2;
            assert!(w <= screen.0, "{picture:?} on {screen:?}: {w} wide");
            assert!(top >= text_bottom, "{picture:?} on {screen:?}: top {top} under the band {text_bottom}");
            assert!(top + h <= screen.1 - text_bottom, "{picture:?} on {screen:?}: bottom {}", top + h);
        }
    }

    fn picture(w: u32, h: u32, pixels: &[u32]) -> Rc<PixelBuffer> {
        let b = PixelBuffer::new();
        assert!(b.init(w, h, BufferColorType::of(9)));
        for (i, &p) in pixels.iter().enumerate() {
            b.set_pixel(i as u32 % w, i as u32 / w, p);
        }
        b
    }

    /// Behaviour: a picture shrunk by 2 has half the width and height, each pixel the rounded average, byte by
    /// byte, of the 2 x 2 pixels it stands for, in the picture's colour type; the picture is only read.
    /// Why: the colour picture and the alpha picture (its low byte the coverage) of a mega city are shrunk alike,
    /// so the shrunk city keeps its colours and its soft edge.
    #[test]
    fn a_shrunk_picture_averages_each_block_byte_by_byte() {
        let src = picture(
            4,
            2,
            &[0xff00_0000, 0xff02_0004, 0x0000_00ff, 0x0000_00ff, 0xff04_0408, 0xff06_0000, 0x0000_00ff, 0x0000_0001],
        );
        let small = shrink_picture(src.as_ref(), 2).expect("a shrunk picture");
        let a = small.get_buffer_area();
        assert_eq!((a.right - a.left, a.bottom - a.top), (2, 1));
        assert_eq!(small.get_color_type(), src.get_color_type());
        assert_eq!(small.get_pixel(0, 0), 0xff03_0103);
        assert_eq!(small.get_pixel(1, 0), 0x0000_00c0);
        assert!(!src.is_locked());
        assert!(shrink_picture(src.as_ref(), 8).is_none(), "nothing is left of a picture smaller than the factor");
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<ProgressScreenState>();
    }
}
