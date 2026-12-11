//! The text balloon (title, text, icon and meter) with an arrow pointing at a point of interest. It is a window with the callout interface.
//! The background is a 5x5 image of pieces (`v6 = width / 5`, `v7 = height / 5`): corners, edges, center and the four arrows.
//! Painting has three phases, selected by the dirty bits: 1 measures the content and draws title and text into its own content buffer, 2 chooses the arrow's side and positions the frame, 4 composes the frame into its frame buffer; then frame, icon and meter are copied into the draw context.
//! Buffers and fonts are `Rc` handles (clone and drop instead of reference counting). Where there is no parent, no font for text, or no graphics system, the operation is skipped.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;
use av_win::draw::{BufferInterface as WinBuffer, FontInterface};
use av_win::graphic_bind::GBuf;
use av_win::win::{self, WinInterface, Window};
use av_win::{WinRef, services};
use framework::Object;
use framework::cast::*;

/// Window ID set in init: 715885761.
pub const WIN_ID: u32 = 715885761;
/// The default font style for title and text, applied in init.
pub const DEFAULT_FONT_STYLE: u32 = 1754676300;
/// Locking and unlocking its own buffers during paint uses flags 0x8010 (32784).
const LOCK_FLAGS: u32 = 32784;
/// `Paint`: `DrawTextParagraph` with flags 0x8000000 (134217728).
const TEXT_FLAGS: u32 = 134217728;

/// Layout state for the paint pass, from `content_w` through `title_band`.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CalloutGeom {
    /// Width of the content area.
    pub content_w: i32,
    /// Height of the content area.
    pub content_h: i32,
    /// Width of the frame.
    pub box_w: i32,
    /// Height of the frame.
    pub box_h: i32,
    /// The area of the frame buffer that holds the frame and arrow, in the parent.
    pub frame_area: [i32; 4],
    /// The frame, in the parent.
    pub frame: [i32; 4],
    /// The arrow, in the parent.
    pub arrow: [i32; 4],
    /// The meter, relative to the content.
    pub meter: [i32; 4],
    /// Height of the title strip.
    pub title_band: i32,
}

/// Plain-data members of [`WinCalloutBox`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Debug)]
pub(crate) struct CalloutState {
    /// A rectangle where the balloon must fit.
    pub(crate) constraint_rect: IntRect,
    /// A point where the arrow points.
    pub(crate) point_of_interest: IntPoint,
    /// A rectangle giving the offset of the frame around the point (-28, -28, 28, 28 when created).
    pub(crate) avoidance_rect: IntRect,
    /// Paint dirty bits: 1 for content, 2 for position, 4 for frame.
    pub(crate) dirty: u8,
    /// Horizontal margin (`SetBackgroundImage`: default 8).
    pub(crate) margin_x: i32,
    /// Vertical margin (default 3).
    pub(crate) margin_y: i32,
    pub(crate) geom: CalloutGeom,
    /// Arrow side, 0 to 3; `None` until the first layout.
    pub(crate) arrow_side: Option<u8>,
    /// Number of copies of the meter image, side by side.
    pub(crate) meter_count: u32,
    /// Filled fraction of the meter.
    pub(crate) meter_fraction: f32,
}

impl CalloutState {
    fn new() -> Self {
        Self {
            constraint_rect: rect(0, 0, 0, 0),
            point_of_interest: IntPoint { x: 0, y: 0 },
            avoidance_rect: rect(-28, -28, 28, 28),
            dirty: 0,
            margin_x: 0,
            margin_y: 0,
            geom: CalloutGeom::default(),
            arrow_side: None,
            meter_count: 0,
            meter_fraction: 0.0,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<CalloutState>();
};

pub struct WinCalloutBox {
    /// The underlying window.
    pub win: Window,
    /// The plain scalar members, behind one borrow cell; reach them through the accessors.
    st: RefCell<CalloutState>,
    /// The title.
    pub title: RefCell<EngineString>,
    /// The text.
    pub text: RefCell<EngineString>,
    pub background_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    pub icon: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Font used for the title.
    pub title_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Font used for the text.
    pub text_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Image for the meter.
    pub meter_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Buffer holding the content.
    pub content_buffer: RefCell<Option<Rc<dyn WinBuffer>>>,
    /// Buffer holding the frame.
    pub frame_buffer: RefCell<Option<Rc<dyn WinBuffer>>>,
}

plain_state_accessors!(WinCalloutBox, st, {
    /// A rectangle where the balloon must fit.
    constraint_rect / put_constraint_rect: IntRect,
    /// A point where the arrow points.
    point_of_interest / put_point_of_interest: IntPoint,
    /// A rectangle giving the offset of the frame around the point.
    avoidance_rect / put_avoidance_rect: IntRect,
    /// Paint dirty bits: 1 for content, 2 for position, 4 for frame.
    dirty / put_dirty: u8,
    /// Horizontal margin.
    margin_x / put_margin_x: i32,
    /// Vertical margin.
    margin_y / put_margin_y: i32,
    geom / put_geom: CalloutGeom,
    /// Arrow side, 0 to 3; `None` until the first layout.
    arrow_side / put_arrow_side: Option<u8>,
    /// Number of copies of the meter image, side by side.
    meter_count / put_meter_count: u32,
    /// Filled fraction of the meter.
    meter_fraction / put_meter_fraction: f32,
});

fn rect(l: i32, t: i32, r: i32, b: i32) -> IntRect {
    IntRect { left: l, top: t, right: r, bottom: b }
}

fn wbuf(b: &Rc<dyn BufferInterface>) -> Rc<dyn WinBuffer> {
    Rc::new(GBuf(b.clone()))
}

fn same_buf(a: Option<&Rc<dyn BufferInterface>>, b: Option<&Rc<dyn BufferInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
}

impl WinCalloutBox {
    /// Starts with an empty base window, empty rectangles and strings, avoidance rect (-28,-28,28,28), no pointers, arrow 4, meter 0 and 0.0, and the ignore-mouse flag set (`IGNORE_MOUSE`, 0x200000).
    pub fn new() -> Rc<WinCalloutBox> {
        let rc = Rc::new({
            let w = Window::new();
            w.set_flags_raw(w.flags() | av_win::flags::IGNORE_MOUSE);
            WinCalloutBox {
                win: w,
                st: RefCell::new(CalloutState::new()),
                title: RefCell::new(EngineString::new()),
                text: RefCell::new(EngineString::new()),
                background_image: RefCell::new(None),
                icon: RefCell::new(None),
                title_font: RefCell::new(None),
                text_font: RefCell::new(None),
                meter_image: RefCell::new(None),
                content_buffer: RefCell::new(None),
                frame_buffer: RefCell::new(None),
            }
        });
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        rc
    }

    fn mark(&self, bits: u8) {
        self.put_dirty(self.dirty() | bits);
    }

    /// Outside init, returns true without doing anything. Otherwise releases the background, icon, content and frame buffers and the title and text fonts, in that order (the meter is kept: only the destructor releases it), then shuts down the base window.
    fn shutdown_impl(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        drop(self.background_image.borrow_mut().take());
        drop(self.icon.borrow_mut().take());
        drop(self.content_buffer.borrow_mut().take());
        drop(self.frame_buffer.borrow_mut().take());
        drop(self.text_font.borrow_mut().take());
        drop(self.title_font.borrow_mut().take());
        win::base::shutdown(self)
    }

    /// Sets the magenta color key (255, 0, 255) on the buffer, as done in `SetBackgroundImage`,
    /// `SetIcon` and `SetIconMeter`.
    fn set_magenta_key(b: &dyn BufferInterface) {
        if let Some(gs) = services::gs() {
            b.set_transparency(gs.convert_rgb_value_to_native(255, 0, 255));
        }
    }

    /// Paint phase 1 (bit 1): measures title and text and redraws the content buffer.
    /// `(v6, v7)` are the background's pieces, `(v11, v12)` the icon with its margin.
    fn paint_content(&self, g: &mut CalloutGeom, bg_piece_w: i32, bg_piece_h: i32, icon_w: i32, icon_h: i32) {
        let mut l184 = rect(0, 0, 0, 0);
        let mut l72 = rect(0, 0, 0, 0);
        let c = self.constraint_rect();
        let mx = self.margin_x();
        let my = self.margin_y();
        let avail = c.bottom.wrapping_sub(c.top).wrapping_sub(mx.wrapping_shl(1));
        g.content_w = 0;
        g.content_h = 0;
        let title = self.title.borrow().as_str().as_bytes().to_vec();
        let text = self.text.borrow().as_str().as_bytes().to_vec();
        if !title.is_empty() {
            // Measures the title text area with `calculate_text_area_ex`, using (0, 250, avail).
            let f = self.title_font.borrow().clone();
            if let Some(f) = f
                && f.calculate_text_area_ex(&title, &mut l184, 0, 250, avail)
            {
                g.content_w = l184.right.wrapping_add(4).wrapping_sub(l184.left);
                g.content_h = l184.bottom.wrapping_sub(l184.top);
            }
        }
        g.title_band = g.content_h.wrapping_add(my).wrapping_add(3);
        if !text.is_empty() {
            let f = self.text_font.borrow().clone();
            if let Some(f) = f
                && f.calculate_text_area_ex(&text, &mut l72, 0, 250, avail)
            {
                let w = l72.right.wrapping_sub(l72.left);
                if g.content_w < w {
                    g.content_w = w;
                }
                if g.content_h > 0 {
                    g.content_h = g.content_h.wrapping_add(4);
                }
                g.content_h = l72.bottom.wrapping_sub(l72.top).wrapping_add(g.content_h);
            }
        }
        let meter = self.meter_image.borrow().clone();
        g.meter[3] = match &meter {
            None => {
                g.meter[0] = 0;
                g.meter[1] = 0;
                g.meter[2] = 0;
                0
            }
            Some(m) => {
                let meter_total_w = (m.width().cast_signed()).wrapping_mul(self.meter_count().cast_signed());
                let meter_half_h = (m.height() >> 1).cast_signed();
                if (g.content_w.cast_unsigned()) < (meter_total_w.cast_unsigned()) {
                    g.content_w = meter_total_w;
                }
                g.content_h = meter_half_h.wrapping_add(g.content_h).wrapping_add(8);
                let meter_x = ((g.content_w.wrapping_sub(meter_total_w)).cast_unsigned() >> 1).cast_signed();
                let title_h = l184.bottom.wrapping_sub(l184.top);
                g.meter[0] = meter_x;
                g.meter[2] = meter_x.wrapping_add(meter_total_w);
                g.meter[1] = title_h.wrapping_add(4);
                title_h.wrapping_add(meter_half_h).wrapping_add(4)
            }
        };
        g.box_w = g.content_w.wrapping_add(icon_w).wrapping_add(mx.wrapping_mul(2));
        g.box_h = (if g.content_h < icon_h { icon_h } else { g.content_h }).wrapping_add(my.wrapping_mul(2));
        g.content_h = g.content_h.wrapping_add(2);

        // The content buffer is reused if it has the size `box_w` by `box_h` (sic: it initializes with
        // `content_w`/`content_h`,
        // so it is almost always recreated).
        let cur = self.content_buffer.borrow().clone();
        let reuse =
            cur.as_ref().is_some_and(|b| b.width().cast_signed() == g.box_w && b.height().cast_signed() == g.box_h);
        if !reuse {
            if let Some(gs) = services::gs() {
                drop(self.content_buffer.borrow_mut().take());
                *self.content_buffer.borrow_mut() = gs.create_buffer();
            }
            let cb = self.content_buffer.borrow().clone();
            let Some(b) = cb else { return };
            b.init(g.content_w.cast_unsigned(), g.content_h.cast_unsigned(), 1);
        }
        let Some(cb) = self.content_buffer.borrow().clone() else { return };
        if cb.lock(LOCK_FLAGS) {
            let bg = self.background_image.borrow().clone();
            if let Some(bg) = bg {
                let bg = wbuf(&bg);
                let bg_w = g.box_h.wrapping_sub(g.content_h) / 2;
                let bg_h = g.title_band.wrapping_sub(bg_w);
                let bg_margin = g.content_h.wrapping_sub(bg_h);
                if bg_h > 0 {
                    let src = rect(bg_piece_w, bg_piece_h, bg_piece_w << 1, bg_piece_h << 1);
                    let dst = rect(0, 0, g.content_w, bg_h);
                    av_win::controls::graph::rzdraw::draw_blt_tiled(&cb, &bg, &src, &dst, 0, 0, None);
                }
                if bg_margin > 0 {
                    let src = rect(bg_piece_w, bg_piece_h << 1, bg_piece_w << 1, bg_piece_h.wrapping_mul(3));
                    let dst = rect(0, g.content_h.wrapping_sub(bg_margin), g.content_w, g.content_h);
                    av_win::controls::graph::rzdraw::draw_blt_tiled(&cb, &bg, &src, &dst, 0, 0, None);
                }
            }
        }
        // Calls `lock_surface_for_font_use` on the title's font, draws the title and text paragraphs,
        // then calls the unlock on the title's font (sic).
        let tf = self.title_font.borrow().clone();
        let Some(tf) = tf else { return };
        if !tf.lock_surface_for_font_use(&cb) {
            return;
        }
        let color = cb.convert_rgb_value_to_native(0, 0, 0);
        if !title.is_empty() {
            l184 = rect(0, 0, l184.right.wrapping_sub(l184.left), l184.bottom.wrapping_sub(l184.top));
            tf.draw_text_paragraph(&cb, &l184, &title, 0, color, TEXT_FLAGS, None, None);
        }
        if !text.is_empty() {
            l72 = rect(0, 0, l72.right.wrapping_sub(l72.left), l72.bottom.wrapping_sub(l72.top));
            if !title.is_empty() {
                let d = l184.bottom.wrapping_sub(l184.top).wrapping_add(4);
                l72.top = l72.top.wrapping_add(d);
                l72.bottom = l72.bottom.wrapping_add(d);
            }
            if self.meter_image.borrow().is_some() {
                let d = g.meter[3].wrapping_sub(g.meter[1]).wrapping_add(4);
                l72.top = l72.top.wrapping_add(d);
                l72.bottom = l72.bottom.wrapping_add(d);
            }
            let xf = self.text_font.borrow().clone();
            if let Some(xf) = xf {
                xf.draw_text_paragraph(&cb, &l72, &text, 0, color, TEXT_FLAGS, None, None);
            }
        }
        tf.unlock_surface_for_font_use(&cb);
    }

    /// Paint phase 2 (bit 2): sets the arrow's side and the position of the frame, of the buffer's area and of the arrow. Returns the dirty bits updated.
    pub fn layout(&self, g: &mut CalloutGeom, mut dirty: u8, piece_w: i32, piece_h: i32) -> u8 {
        let c = self.constraint_rect();
        let p = self.point_of_interest();
        let a = self.avoidance_rect();
        let (px, py) = (p.x, p.y);
        let below = py.wrapping_sub(c.top);
        let above = c.bottom.wrapping_sub(py);
        let left = px.wrapping_sub(c.left);
        let right = c.right.wrapping_sub(px);
        let side: u8 = if above > piece_w && below > piece_w && left < piece_w {
            2
        } else if above > piece_w && below > piece_w && right < piece_w {
            0
        } else if below <= g.box_h.wrapping_sub(a.top) {
            if above <= a.bottom.wrapping_add(g.box_h) {
                if left <= g.box_w.wrapping_sub(a.left) {
                    if right > a.right.wrapping_add(g.box_w) { 2 } else { 1 }
                } else {
                    0
                }
            } else {
                3
            }
        } else {
            1
        };
        if Some(side) != self.arrow_side() {
            self.put_arrow_side(Some(side));
            dirty |= 4;
        }
        let half6 = ((piece_w.cast_unsigned()) >> 1).cast_signed();
        let half_h6 = ((piece_w.wrapping_mul(3)).cast_unsigned() >> 1).cast_signed();
        let half_h7 = ((piece_h.wrapping_mul(3)).cast_unsigned() >> 1).cast_signed();
        // `v < lo ? lo : (v < hi ? v : hi)`: the floor beats the ceiling.
        let clamp = |v: i32, lo: i32, hi: i32| -> i32 {
            if v < lo {
                lo
            } else if v < hi {
                v
            } else {
                hi
            }
        };
        let (al, at, ar, ab);
        if side == 0 || side == 2 {
            if g.box_h < piece_w << 1 {
                g.box_h = piece_w << 1;
            }
            let fl = if side == 0 { px.wrapping_add(a.left).wrapping_sub(g.box_w) } else { px.wrapping_add(a.right) };
            let fr = if side == 0 { px.wrapping_add(a.left) } else { g.box_w.wrapping_add(fl) };
            let ft = clamp(py.wrapping_sub(g.box_h / 2), c.top, c.bottom.wrapping_sub(g.box_h));
            let fb = g.box_h.wrapping_add(ft);
            g.frame = [fl, ft, fr, fb];
            g.frame_area = g.frame;
            if side == 0 {
                g.frame_area[2] = g.frame_area[2].wrapping_add(half_h6);
            } else {
                g.frame_area[0] = g.frame_area[0].wrapping_sub(half_h6);
            }
            let y = clamp(py, ft.wrapping_add(piece_h), fb.wrapping_sub(piece_h));
            at = y.wrapping_sub(half6);
            ab = at.wrapping_add(piece_h);
            if side == 0 {
                al = half6.wrapping_sub(piece_w).wrapping_add(fr);
                ar = (piece_w << 1).wrapping_add(al);
            } else {
                ar = half6.wrapping_add(fl);
                al = ar.wrapping_sub(piece_w << 1);
            }
        } else {
            if g.box_w < piece_w.wrapping_mul(3) {
                g.box_w = piece_w.wrapping_mul(3);
            }
            if g.box_h < half_h6 {
                g.box_h = half_h6;
            }
            let arrow_len = half6.wrapping_add(piece_w);
            let fl = clamp(px.wrapping_sub(g.box_w / 2), c.left, c.right.wrapping_sub(g.box_w));
            let fr = g.box_w.wrapping_add(fl);
            let (ft, fb) = if side == 1 {
                let b = py.wrapping_add(a.top);
                (b.wrapping_sub(g.box_h), b)
            } else {
                let t = py.wrapping_add(a.bottom);
                (t, g.box_h.wrapping_add(t))
            };
            g.frame = [fl, ft, fr, fb];
            g.frame_area = g.frame;
            if side == 1 {
                g.frame_area[3] = g.frame_area[3].wrapping_add(half_h7);
            } else {
                g.frame_area[1] = g.frame_area[1].wrapping_sub(half_h7);
            }
            al = clamp(px, fl.wrapping_add(arrow_len), fr.wrapping_sub(arrow_len)).wrapping_sub(half6);
            ar = al.wrapping_add(piece_w);
            let h7 = ((piece_h.cast_unsigned()) >> 1).cast_signed();
            if side == 1 {
                at = h7.wrapping_sub(piece_h).wrapping_add(fb);
                ab = at.wrapping_add(piece_h << 1);
            } else {
                ab = h7.wrapping_add(ft);
                at = ab.wrapping_sub(piece_h << 1);
            }
        }
        if g.arrow != [al, at, ar, ab] {
            g.arrow = [al, at, ar, ab];
            dirty |= 4;
        }
        dirty
    }

    /// Paint phase 3 (bit 4): composes the frame into the frame buffer.
    fn paint_frame(&self, g: &CalloutGeom, piece_w: i32, piece_h: i32, icon_w: i32) {
        let [ox, oy, or, ob] = g.frame_area;
        let fa_w = or.wrapping_sub(ox);
        let fa_h = ob.wrapping_sub(oy);
        let a = g.arrow;
        let l184 = rect(a[0].wrapping_sub(ox), a[1].wrapping_sub(oy), a[2].wrapping_sub(ox), a[3].wrapping_sub(oy));
        let band = g.title_band;
        let cur = self.frame_buffer.borrow().clone();
        let reuse = cur.as_ref().is_some_and(|b| b.width().cast_signed() == fa_w && b.height().cast_signed() == fa_h);
        if !reuse {
            if let Some(gs) = services::gs() {
                drop(self.frame_buffer.borrow_mut().take());
                *self.frame_buffer.borrow_mut() = gs.create_buffer();
            }
            let fb = self.frame_buffer.borrow().clone();
            let Some(b) = fb else { return };
            b.init(fa_w.cast_unsigned(), fa_h.cast_unsigned(), 1);
        }
        let Some(fb) = self.frame_buffer.borrow().clone() else { return };
        if !fb.lock(LOCK_FLAGS) {
            return;
        }
        let x0 = g.frame[0].wrapping_sub(ox);
        let y0 = g.frame[1].wrapping_sub(oy);
        // Fills the whole buffer with 0 using `fill_all`.
        fb.fill_all(0, None);
        let bg = self.background_image.borrow().clone();
        if let Some(bg) = bg {
            let bg = wbuf(&bg);
            let tiled = |s: IntRect, d: IntRect| {
                av_win::controls::graph::rzdraw::draw_blt_tiled(&fb, &bg, &s, &d, 0, 0, None);
            };
            let x1 = g.frame[2].wrapping_sub(ox);
            let y1 = g.frame[3].wrapping_sub(oy);
            let top_mid_y = y0.wrapping_add(piece_h);
            let mid_h = y1.wrapping_sub(top_mid_y).wrapping_sub(band);
            let top_band_y = band.wrapping_add(y0);
            let (left_mid_x, right_mid_x, bottom_mid_y) =
                (x0.wrapping_add(piece_w), x1.wrapping_sub(piece_w), y1.wrapping_sub(piece_h));
            let (piece_w3, piece_w4, piece_h3, piece_w2) =
                (piece_w.wrapping_mul(3), piece_w.wrapping_mul(4), piece_h.wrapping_mul(3), piece_w << 1);
            if band != piece_h {
                tiled(rect(0, piece_h, piece_w, piece_h << 1), rect(x0, top_mid_y, left_mid_x, top_band_y));
                tiled(rect(piece_w3, piece_h, piece_w4, piece_h << 1), rect(right_mid_x, top_mid_y, x1, top_band_y));
                tiled(
                    rect(piece_w, piece_h, piece_w2, piece_h << 1),
                    rect(left_mid_x, top_mid_y, right_mid_x, top_band_y),
                );
            }
            if mid_h != 0 {
                let mid_top_y = bottom_mid_y.wrapping_sub(mid_h);
                tiled(rect(0, piece_h << 1, piece_w, piece_h3), rect(x0, mid_top_y, left_mid_x, bottom_mid_y));
                tiled(rect(piece_w3, piece_h << 1, piece_w4, piece_h3), rect(right_mid_x, mid_top_y, x1, bottom_mid_y));
                tiled(
                    rect(piece_w, piece_h << 1, piece_w2, piece_h3),
                    rect(left_mid_x, mid_top_y, right_mid_x, bottom_mid_y),
                );
            }
            let piece_h4 = piece_h.wrapping_mul(4);
            // The corners: blits without clipping.
            fb.blt(&*bg, &rect(0, 0, piece_w, piece_h), &rect(x0, y0, left_mid_x, top_mid_y), None);
            fb.blt(&*bg, &rect(piece_w3, 0, piece_w4, piece_h), &rect(right_mid_x, y0, x1, top_mid_y), None);
            fb.blt(&*bg, &rect(0, piece_h3, piece_w, piece_h4), &rect(x0, bottom_mid_y, left_mid_x, y1), None);
            fb.blt(&*bg, &rect(piece_w3, piece_h3, piece_w4, piece_h4), &rect(right_mid_x, bottom_mid_y, x1, y1), None);
            tiled(rect(piece_w, 0, piece_w2, piece_h), rect(left_mid_x, y0, right_mid_x, top_mid_y));
            tiled(rect(piece_w, piece_h3, piece_w2, piece_h4), rect(left_mid_x, bottom_mid_y, right_mid_x, y1));
            let src = match self.arrow_side() {
                Some(0) => Some(rect(piece_w2, piece_h4, piece_w4, piece_h.wrapping_mul(5))),
                Some(1) => Some(rect(piece_w4, piece_h << 1, piece_w.wrapping_mul(5), piece_h4)),
                Some(2) => Some(rect(0, piece_h4, piece_w2, piece_h.wrapping_mul(5))),
                Some(3) => Some(rect(piece_w4, 0, piece_w.wrapping_mul(5), piece_h << 1)),
                _ => None,
            };
            if let Some(src) = src {
                fb.blt(&*bg, &src, &l184, None);
            }
        }
        let cl = x0.wrapping_add(icon_w).wrapping_add(self.margin_x());
        let ct = (g.frame[3].wrapping_sub(g.frame[1]).wrapping_sub(g.content_h)) / 2 + y0;
        let dst = rect(cl, ct, cl.wrapping_add(g.content_w), ct.wrapping_add(g.content_h));
        let cb = self.content_buffer.borrow().clone();
        if let Some(cb) = cb {
            fb.blt(&*cb, &cb.get_buffer_area(), &dst, None);
        }
        fb.unlock(LOCK_FLAGS);
    }

    /// The whole paint pass.
    fn paint_impl(&self) -> bool {
        let bg = self.background_image.borrow().clone();
        let (piece_w, piece_h) = match &bg {
            None => (16, 16),
            Some(b) => ((b.width() / 5).cast_signed(), (b.height() / 5).cast_signed()),
        };
        let icon = self.icon.borrow().clone();
        let (icon_w, icon_h) = match &icon {
            None => (0, 0),
            Some(i) => ((i.width().cast_signed()).wrapping_add(4), i.height().cast_signed()),
        };
        let mut g = self.geom();
        if self.dirty() & 1 != 0 {
            self.paint_content(&mut g, piece_w, piece_h, icon_w, icon_h);
            self.put_geom(g);
            self.mark(6);
        }
        let mut dirty = self.dirty();
        if dirty & 2 != 0 {
            dirty = self.layout(&mut g, dirty, piece_w, piece_h);
            self.put_dirty(dirty);
            self.put_geom(g);
        }
        if dirty & 4 != 0 {
            self.paint_frame(&g, piece_w, piece_h, icon_w);
        }
        self.put_dirty(0);
        // Gets the parent window and its absolute area (`get_parent_win`, `get_area_absolute`).
        let Some(parent) = self.get_parent_win() else { return true };
        let pa = parent.get_area_absolute();
        let (px, py) = (pa.left, pa.top);
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let fb = self.frame_buffer.borrow().clone();
        if let Some(fb) = fb {
            let fa = g.frame_area;
            let dst =
                rect(fa[0].wrapping_sub(px), fa[1].wrapping_sub(py), fa[2].wrapping_sub(px), fa[3].wrapping_sub(py));
            // Blits with the draw context.
            dc.blt(&fb, &fb.get_buffer_area(), &dst);
        }
        if let Some(icon) = &icon {
            let x = g.frame[0].wrapping_add(self.margin_x());
            let w = icon.width().cast_signed();
            let y = (g.frame[3].wrapping_sub(icon_h.wrapping_add(g.frame[1]))) / 2 + g.frame[1];
            let h = icon.height().cast_signed();
            let l = x.wrapping_sub(px);
            let t = y.wrapping_sub(py);
            let ib = wbuf(icon);
            dc.blt(&ib, &icon.get_buffer_area(), &rect(l, t, w.wrapping_add(l), h.wrapping_add(t)));
        }
        let meter = self.meter_image.borrow().clone();
        let Some(meter) = meter else { return true };
        let m = g.meter;
        let meter_x = self.margin_x().wrapping_add(icon_w.wrapping_add(g.frame[0]));
        let meter_y = g.frame[1].wrapping_add(self.margin_x());
        let mut r = rect(
            m[0].wrapping_add(meter_x).wrapping_sub(px),
            m[1].wrapping_add(meter_y).wrapping_sub(py),
            meter_x.wrapping_add(m[2]).wrapping_sub(px),
            meter_y.wrapping_add(m[3]).wrapping_sub(py),
        );
        let mb = wbuf(&meter);
        let half = (meter.height() >> 1).cast_signed();
        let src = rect(0, half, meter.width().cast_signed(), half.wrapping_add(r.bottom).wrapping_sub(r.top));
        // Draws the empty meter with a tiled blit, then the filled fraction.
        dc.blt_tiled(&mb, &src, &r, 0, 0);
        let f = (r.right.wrapping_sub(r.left)).to_f32_lossy() * self.meter_fraction();
        r.right = (f.trunc_sat::<i32>()).wrapping_add(r.left);
        let src = rect(0, 0, meter.width().cast_signed(), r.bottom.wrapping_sub(r.top));
        dc.blt_tiled(&mb, &src, &r, 0, 0);
        true
    }
}

impl Drop for WinCalloutBox {
    /// Runs shutdown and releases what remains; here the fields' drops handle the release.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

impl Object for WinCalloutBox {
    // Exposed interfaces are those listed for this window. Reference counting is the base window's, with no side effect: the defaults.
    // The message-target interface is not exposed here; the window base provides it.
    framework::interfaces! { WinCalloutBox {
        dyn WinCalloutBoxInterface,
        dyn Object,
        dyn WinInterface,
    } }
}

impl WinCalloutBoxInterface for WinCalloutBox {
    /// Returns the embedded base window interface.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.win.this()
    }

    /// Swaps the background image, sets dirty flags 1|2, sets the magenta color key and invalidates itself and its parents. Negative margins become 8 and 3.
    fn set_background_image(
        &self,
        background: Option<&Rc<dyn BufferInterface>>,
        margin_x_value: i32,
        margin_y_value: i32,
    ) {
        let same = same_buf(self.background_image.borrow().as_ref(), background);
        if !same {
            let old = std::mem::replace(&mut *self.background_image.borrow_mut(), background.cloned());
            drop(old);
            self.mark(3);
            let cur = self.background_image.borrow().clone();
            if let Some(b) = cur {
                Self::set_magenta_key(&*b);
            }
            self.invalidate_self_and_parents();
        }
        self.put_margin_x(if margin_x_value >= 0 { margin_x_value } else { 8 });
        self.put_margin_y(if margin_y_value >= 0 { margin_y_value } else { 3 });
    }

    /// Returns the stored background image.
    fn get_background_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.background_image.borrow().clone()
    }

    /// If the new title equals the current one (case-sensitive), does nothing; otherwise stores a copy, sets dirty flag 1 and invalidates itself and its parents.
    fn set_title(&self, new_title: &EngineString) {
        if self.title.borrow().as_str() == new_title.as_str() {
            return;
        }
        *self.title.borrow_mut() = EngineString::from_str(new_title.as_str());
        self.mark(1);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored title.
    fn get_title(&self) -> EngineString {
        EngineString::from_str(self.title.borrow().as_str())
    }

    /// Same as `SetTitle`, for the text.
    fn set_text(&self, new_text: &EngineString) {
        if self.text.borrow().as_str() == new_text.as_str() {
            return;
        }
        *self.text.borrow_mut() = EngineString::from_str(new_text.as_str());
        self.mark(1);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored text.
    fn get_text(&self) -> EngineString {
        EngineString::from_str(self.text.borrow().as_str())
    }

    /// Replaces the title font with the system font from the window manager for this style; always sets dirty flag 1 and invalidates itself and its parents.
    fn set_title_font_style(&self, style_id: u32) {
        let f = services::wcm().and_then(|w| w.system_font(style_id.cast_signed()));
        *self.title_font.borrow_mut() = f;
        self.mark(1);
        self.invalidate_self_and_parents();
    }

    /// Same as `set_title_font_style`, for the text font.
    fn set_text_font_style(&self, style_id: u32) {
        let f = services::wcm().and_then(|w| w.system_font(style_id.cast_signed()));
        *self.text_font.borrow_mut() = f;
        self.mark(1);
        self.invalidate_self_and_parents();
    }

    /// If the image is the same as the current icon, does nothing; otherwise swaps it in, sets dirty flag 1, the magenta color key, and invalidates itself and its parents.
    fn set_icon(&self, new_icon: Option<&Rc<dyn BufferInterface>>) {
        if same_buf(self.icon.borrow().as_ref(), new_icon) {
            return;
        }
        let old = std::mem::replace(&mut *self.icon.borrow_mut(), new_icon.cloned());
        drop(old);
        self.mark(1);
        let cur = self.icon.borrow().clone();
        if let Some(b) = cur {
            Self::set_magenta_key(&*b);
        }
        self.invalidate_self_and_parents();
    }

    /// Returns the stored icon.
    fn get_icon(&self) -> Option<Rc<dyn BufferInterface>> {
        self.icon.borrow().clone()
    }

    /// Clamps the fraction to at least 0 and then at most 1 (NaN passes through). The image is swapped as in `set_icon`; the count (sets dirty flag 1) and the fraction each invalidate when they change.
    fn set_icon_meter(&self, meter_buffer: Option<&Rc<dyn BufferInterface>>, new_count: u32, fraction: f32) {
        let floored_fraction = if 0.0f32 > fraction { 0.0f32 } else { fraction };
        if !same_buf(self.meter_image.borrow().as_ref(), meter_buffer) {
            let old = std::mem::replace(&mut *self.meter_image.borrow_mut(), meter_buffer.cloned());
            drop(old);
            self.mark(1);
            let cur = self.meter_image.borrow().clone();
            if let Some(b) = cur {
                Self::set_magenta_key(&*b);
            }
            self.invalidate_self_and_parents();
        }
        let clamped_fraction = if 1.0f32 < floored_fraction { 1.0f32 } else { floored_fraction };
        if self.meter_count() != new_count {
            self.put_meter_count(new_count);
            self.mark(1);
            self.invalidate_self_and_parents();
        }
        if clamped_fraction == self.meter_fraction() {
            return;
        }
        self.put_meter_fraction(clamped_fraction);
        self.invalidate_self_and_parents();
    }

    /// If the point changed, sets dirty flag 2 and invalidates itself and its parents.
    fn set_point_of_interest(&self, new_point: &IntPoint) {
        let p = self.point_of_interest();
        if p.x == new_point.x && p.y == new_point.y {
            return;
        }
        self.put_point_of_interest(*new_point);
        self.mark(2);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored point of interest.
    fn get_point_of_interest(&self) -> IntPoint {
        self.point_of_interest()
    }

    /// If the rectangle changed, sets dirty flag 2 and invalidates itself and its parents.
    fn set_avoidance_rect(&self, new_rect: &IntRect) {
        if self.avoidance_rect() == *new_rect {
            return;
        }
        self.put_avoidance_rect(*new_rect);
        self.mark(2);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored avoidance rectangle.
    fn get_avoidance_rect(&self) -> IntRect {
        self.avoidance_rect()
    }

    /// If the rectangle changed, sets dirty flag 2 and invalidates itself and its parents.
    fn set_constraint_rect(&self, new_rect: &IntRect) {
        if self.constraint_rect() == *new_rect {
            return;
        }
        self.put_constraint_rect(*new_rect);
        self.mark(2);
        self.invalidate_self_and_parents();
    }

    /// Returns the stored constraint rectangle.
    fn get_constraint_rect(&self) -> IntRect {
        self.constraint_rect()
    }
}

impl WinInterface for WinCalloutBox {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_CALLOUT_BOX || win::base::query_interface(iid)
    }

    /// If already initialised, returns true. Otherwise sets the window ID (715885761), clears flag `0x1_0000`, sets flag 4, runs the base window's init, and fills in default fonts where missing.
    /// If the constraint rectangle is empty (right equals left), the window area becomes the main window's area, in the parent's coordinate system, and the constraint becomes that area with a 16 margin.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_id(WIN_ID);
        self.set_flag(0x1_0000, false);
        self.set_flag(4, true);
        win::base::init(self);
        if self.text_font.borrow().is_none() {
            self.set_text_font_style(DEFAULT_FONT_STYLE);
        }
        if self.title_font.borrow().is_none() {
            self.set_title_font_style(DEFAULT_FONT_STYLE);
        }
        let c = self.constraint_rect();
        if c.right != c.left {
            return true;
        }
        let Some(main) = self.win.wm().and_then(|m| m.get_main_window()) else { return true };
        let r = main.get_area();
        let Some(parent) = self.get_parent_win() else { return true };
        let p = parent.get_area_absolute();
        self.set_area_rect(&rect(
            r.left.wrapping_sub(p.left),
            r.top.wrapping_sub(p.top),
            r.right.wrapping_sub(p.left),
            r.bottom.wrapping_sub(p.top),
        ));
        self.put_constraint_rect(rect(
            r.left.wrapping_add(16),
            r.top.wrapping_add(16),
            r.right.wrapping_sub(16),
            r.bottom.wrapping_sub(16),
        ));
        true
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    fn on_paint(&self) -> bool {
        self.paint_impl()
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the callout box can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<CalloutState>();
    }

    /// Behaviour: a new box has the avoidance rectangle (-28,-28,28,28), no arrow side yet and an empty meter.
    #[test]
    fn new_state_has_constructor_defaults() {
        let s = CalloutState::new();
        assert_eq!(s.avoidance_rect, rect(-28, -28, 28, 28));
        assert_eq!((s.arrow_side, s.dirty, s.meter_count), (None, 0, 0));
    }
}
