//! The frame of the tertiary (catalog) menu: a strip of scroll arrows on the right and a background image on the left, composed into a buffer of its own and blitted to the buffer drawn to. Layout: the vtable pointer at offset 0, the window base at offset 8, then the fields below (offsets from the object start).

use av_iface::msg::{self, MessageId};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::{IID_WIN_TERTIARY_MENU_FRAME, Object, WinTertiaryMenuFrameInterface};
use av_win::controls::graph::rzdraw::draw_blt_tiled;
use av_win::draw::{BufferInterface, lock_flags};
use av_win::rz::CallbackTimer;
use av_win::win::{WinInterface, WinRef, Window};
use framework::math::Rect;

use crate::win_aura_bar::to_gz_buffer;

/// Initial delay, in milliseconds, before a held scroll arrow starts repeating.
pub const K_INITIAL_SCROLL_REPEAT_PERIOD_MS: u32 = 300;
/// Period, in milliseconds, between repeats once a held scroll arrow is repeating.
pub const K_SCROLL_REPEAT_PERIOD_MS: u32 = 100;
/// The message posted to the notification target by `gz_on_mouse_down_l` and `scroll_content_callback`; p1 is -1 for up or 1 for down.
pub const MSG_SCROLL_CONTENT: u32 = <msg::ScrollContent as MessageId>::ID;

/// `SetCapture` (Window): the window manager's SetCapture(this).
pub(crate) fn set_capture(w: &dyn WinInterface) -> bool {
    match (w.get_window_manager(), w.win().this()) {
        (Some(wm), Some(me)) => wm.set_capture(Some(&me)),
        _ => false,
    }
}

/// `ReleaseCapture` (Window): the window manager's ReleaseCapture(this).
pub(crate) fn release_capture(w: &dyn WinInterface) -> bool {
    match (w.get_window_manager(), w.win().this()) {
        (Some(wm), Some(me)) => wm.release_capture(Some(&me)),
        _ => false,
    }
}

/// `AmCapturing` (Window): the window manager's capture is this window.
pub(crate) fn am_capturing(w: &dyn WinInterface) -> bool {
    match w.get_window_manager().and_then(|wm| wm.get_capture()) {
        Some(c) => av_win::win::same(&c, w),
        None => false,
    }
}

/// An arrow button of the tertiary menu frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Arrow {
    #[default]
    None,
    Up,
    Down,
}

/// Plain-data state of the tertiary menu frame (everything except the window, buffers and timer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TertiaryFrameState {
    /// Arrow column width.
    arrow_w: i32,
    /// Arrow height.
    arrow_h: i32,
    /// Tiled strip height (image height - 2 * arrow height).
    tile_h: i32,
    /// Frame image width.
    frame_w: i32,
    /// Frame image height.
    frame_h: i32,
    /// The last three integers passed to `set_background`.
    width_inset_17c: i32,
    anchor_dx_180: i32,
    anchor_dy_184: i32,
    /// Frame image top.
    frame_top: i32,
    /// Content rectangle.
    content: Rect,
    /// Whether the composed buffer must be drawn again.
    dirty: bool,
    /// Up and down arrow enabled flags.
    arrow_up: bool,
    arrow_down: bool,
    /// Arrow under the mouse.
    hover: Arrow,
    /// Arrow pressed.
    pressed: Arrow,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TertiaryFrameState>();
};

pub struct WinTertiaryMenuFrame {
    me: Weak<WinTertiaryMenuFrame>,
    /// The base window.
    pub win: Window,
    /// The background image (holds a reference).
    background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The composed frame.
    composite: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Plain-data state; never borrowed across a window, timer or buffer call.
    st: RefCell<TertiaryFrameState>,
    /// The callback timer.
    timer: CallbackTimer,
}

impl WinTertiaryMenuFrame {
    /// Constructs the base window and a callback timer; zeroes `background` and `composite`, and the
    /// region from `dirty` through the arrow flags.
    /// The ints from `arrow_w` through `content` are zeroed here.
    pub fn new() -> Rc<WinTertiaryMenuFrame> {
        let rc = Rc::new_cyclic(|me| WinTertiaryMenuFrame {
            me: me.clone(),
            win: Window::new(),
            background: RefCell::new(None),
            composite: RefCell::new(None),
            st: RefCell::default(),
            timer: CallbackTimer::new(),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn WinTertiaryMenuFrameInterface>));
        rc
    }

    fn width(&self) -> i32 {
        let a = self.win.area();
        a.right.wrapping_sub(a.left)
    }

    fn height(&self) -> i32 {
        let a = self.win.area();
        a.bottom.wrapping_sub(a.top)
    }

    /// Shuts the frame down: returns true straight away when not initialised; otherwise releases
    /// `background` and `composite`, stops the timer, and shuts down the base window.
    fn shutdown_impl(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        let b = self.background.borrow_mut().take();
        drop(b);
        let c = self.composite.borrow_mut().take();
        drop(c);
        self.timer.stop();
        av_win::win::base::shutdown(self)
    }

    /// Returns the base window at offset 8 as the window interface.
    pub fn as_win_ref(&self) -> Option<WinRef> {
        self.me.upgrade().map(|r| r as WinRef)
    }

    /// Sets the background image: replaces `background` when it changes, taking a reference on the
    /// new one and releasing the old. Stores a at `arrow_w` and b at `arrow_h`, sets `tile_h` to the
    /// image height minus 2b, stores c, d, e, f, g from `frame_w` onward, and marks the window dirty.
    #[allow(clippy::too_many_arguments)]
    pub fn set_background(
        &self,
        img: Option<Rc<dyn BufferInterface>>,
        a: i32,
        b: i32,
        c: i32,
        d: i32,
        e: i32,
        f: i32,
        g: i32,
    ) {
        let same = crate::win_aura_bar::same_gz_buffer(self.background.borrow().as_ref(), img.as_ref());
        if !same {
            let old = std::mem::replace(&mut *self.background.borrow_mut(), img);
            drop(old);
        }
        // The original calls Height through the (new) image without a null check.
        let image = self.background.borrow().clone().expect("SetBackgroundImage: null image");
        let h = image.height().cast_signed();
        {
            let mut st = self.st.borrow_mut();
            st.arrow_w = a;
            st.arrow_h = b;
            st.tile_h = h.wrapping_sub(b << 1);
            st.frame_w = c;
            st.frame_h = d;
            st.width_inset_17c = e;
            st.anchor_dx_180 = f;
            st.anchor_dy_184 = g;
            st.dirty = true;
        }
    }

    /// Places the window to the left of x, vertically centred on y and clamped to [top, bottom], then sets its area and the content rect and marks it dirty.
    pub fn position(&self, content_w: i32, content_h: i32, x: i32, y: i32, top: i32, bottom: i32) {
        let s = *self.st.borrow();
        let ah = s.arrow_h;
        let w = s.arrow_w.wrapping_add(s.frame_w).wrapping_sub(s.width_inset_17c);
        let fh = s.frame_h;
        let h = (if fh > content_h { fh } else { content_h }).wrapping_add(ah.wrapping_mul(2));
        let l = x.wrapping_sub(s.anchor_dx_180);
        let cy = y.wrapping_sub(s.anchor_dy_184);
        let centered_top = (fh / 2).wrapping_add(cy).wrapping_sub(h / 2);
        let clamped_top = if centered_top < top { top } else { centered_top };
        let max_top = bottom.wrapping_sub(h);
        let bounded_top = if clamped_top < max_top { clamped_top } else { max_top };
        let arrow_limit = cy.wrapping_sub(ah);
        let upper_bound = if bounded_top < arrow_limit { bounded_top } else { arrow_limit };
        let lower_bound = ah.wrapping_add(fh).wrapping_sub(h).wrapping_add(cy);
        let t = if upper_bound > lower_bound { upper_bound } else { lower_bound };
        self.set_area(l, t, l.wrapping_add(w), t.wrapping_add(h));
        let content_left = w.wrapping_sub(content_w.wrapping_add(s.arrow_w) / 2);
        let content_top = h.wrapping_sub(content_h) / 2;
        {
            let mut st = self.st.borrow_mut();
            st.content = Rect {
                left: content_left.wrapping_sub(1),
                top: content_top,
                right: content_w.wrapping_add(content_left).wrapping_sub(1),
                bottom: content_top.wrapping_add(content_h),
            };
            st.frame_top = cy.wrapping_sub(t);
            st.dirty = true;
        }
    }

    /// While an arrow is pressed, posts the scroll message to the notification target with -1 for up or 1 for down, then sets the timer period to the repeat period.
    pub fn scroll_content_callback(&self) -> bool {
        self.post_scroll();
        self.timer.set_period(K_SCROLL_REPEAT_PERIOD_MS)
    }

    fn post_scroll(&self) {
        let p = self.st.borrow().pressed;
        if p != Arrow::None {
            let dir: u64 = if p == Arrow::Up { u64::MAX } else { 1 };
            let target = self.get_notification_target();
            self.post_msg5(target.as_ref(), MSG_SCROLL_CONTENT, dir, 0, 0);
        }
    }

    /// Returns the content rectangle stored in `content`.
    pub fn content_rect(&self) -> Rect {
        self.st.borrow().content
    }

    /// Stores the up and down arrow enabled flags (`arrow_up` and `arrow_down`); does nothing if both
    /// are unchanged, otherwise marks the window dirty and invalidates itself and its parents.
    pub fn enable_arrows(&self, up: bool, down: bool) {
        {
            let mut st = self.st.borrow_mut();
            if st.arrow_up == up && st.arrow_down == down {
                return;
            }
            st.arrow_up = up;
            st.arrow_down = down;
            st.dirty = true;
        }
        self.invalidate_self_and_parents();
    }

    /// The four blits of `Paint` into the composed buffer (inside its Lock(0x8010)).
    fn compose(&self, s: &TertiaryFrameState, comp: &Rc<dyn BufferInterface>, bg: &Rc<dyn BufferInterface>) {
        let aw = s.arrow_w;
        let fw = s.frame_w;
        let state_x = |enabled: bool, which: Arrow| -> i32 {
            if !enabled {
                fw
            } else {
                let mut v = aw.wrapping_add(fw);
                if s.hover == which {
                    v = v.wrapping_add(aw).wrapping_add(if s.pressed == which { 0 } else { aw });
                }
                v
            }
        };
        let up_x = state_x(s.arrow_up, Arrow::Up);
        let down_x = state_x(s.arrow_down, Arrow::Down);
        let w = self.width();
        let ah = s.arrow_h;
        // Up arrow: blit.
        let src = Rect { left: up_x, top: 0, right: up_x.wrapping_add(aw), bottom: ah };
        let dst = Rect { left: w.wrapping_sub(aw), top: 0, right: w, bottom: ah };
        comp.blt(&**bg, &src, &dst, None);
        // The strip between the arrows: DrawBltTiled.
        let src = Rect { left: fw, top: ah, right: aw.wrapping_add(fw), bottom: s.tile_h.wrapping_add(ah) };
        let dst = Rect { left: w.wrapping_sub(aw), top: ah, right: w, bottom: self.height().wrapping_sub(ah) };
        draw_blt_tiled(comp, bg, &src, &dst, 0, 0, None);
        // Down arrow.
        let th = s.tile_h;
        let src = Rect {
            left: down_x,
            top: th.wrapping_add(ah),
            right: aw.wrapping_add(down_x),
            bottom: th.wrapping_add(ah.wrapping_mul(2)),
        };
        let h = self.height();
        let dst = Rect { left: w.wrapping_sub(aw), top: h.wrapping_sub(ah), right: w, bottom: h };
        comp.blt(&**bg, &src, &dst, None);
        // The frame image on the left.
        let fh = s.frame_h;
        let src = Rect { left: 0, top: 0, right: fw, bottom: fh };
        let ft = s.frame_top;
        let dst = Rect { left: 0, top: ft, right: fw, bottom: fh.wrapping_add(ft) };
        comp.blt(&**bg, &src, &dst, None);
    }
}

impl Drop for WinTertiaryMenuFrame {
    /// Shuts the frame down, destroys the timer, releases `composite` and `background`, then
    /// destroys the base window.
    fn drop(&mut self) {
        self.shutdown_impl();
        self.timer.stop();
        let c = self.composite.borrow_mut().take();
        drop(c);
        let b = self.background.borrow_mut().take();
        drop(b);
    }
}

impl Object for WinTertiaryMenuFrame {
    // Interface faces are declared by the `com_class` macro below; AddRef and Release come from the base window with no extra side effects.
    // The message-target interface is not a face here: the window base provides it.
    framework::interfaces! { WinTertiaryMenuFrame {
        dyn WinTertiaryMenuFrameInterface,
        dyn Object,
        dyn WinInterface,
    } }
}

impl WinTertiaryMenuFrameInterface for WinTertiaryMenuFrame {
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.as_win_ref()
    }
    fn set_background_image(
        &self,
        background: Option<&Rc<dyn av_iface::BufferInterface>>,
        x: i32,
        y: i32,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        opacity: i32,
    ) {
        let b = background.and_then(to_gz_buffer);
        self.set_background(b, x, y, left, top, right, bottom, opacity);
    }
    fn position_frame(&self, width: i32, height: i32, x: i32, y: i32, inset_x: i32, inset_y: i32) {
        self.position(width, height, x, y, inset_x, inset_y);
    }
    fn get_content_rect(&self, out_rect: &mut av_iface::IntRect) {
        *out_rect = self.content_rect();
    }
    fn enable_scroll_arrow(&self, can_scroll_back: bool, can_scroll_forward: bool) {
        self.enable_arrows(can_scroll_back, can_scroll_forward);
    }
}

impl WinInterface for WinTertiaryMenuFrame {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_TERTIARY_MENU_FRAME || av_win::win::base::query_interface(iid)
    }

    /// Initialises the frame: returns true straight away when already initialised; otherwise sets flag 4 and clears flag `0x1_0000`, initialises the base window, and returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_flag(4, true);
        self.set_flag(0x1_0000, false);
        av_win::win::base::init(self);
        true
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Clears the dirty flag. If there is no composed buffer, or its width or height differs from the window's, and the graphics system exists, releases the old buffer and creates a new one; if no buffer is available, returns true. Initialises the buffer at the window size, then locks it (`Lock(0x8001)`) to fill it with 0 and unlocks, and locks it (`Lock(0x8010)`) to draw the four blits.
    /// When a composed buffer exists, locks the buffer the window draws to with `Lock(0x8010)`, blits the whole composed buffer into the window's draw area, and unlocks.
    fn on_paint(&self) -> bool {
        let dirty = std::mem::take(&mut self.st.borrow_mut().dirty);
        if dirty {
            let gs = av_win::services::gs();
            let fits = match self.composite.borrow().as_ref() {
                Some(c) => c.width().cast_signed() == self.width() && c.height().cast_signed() == self.height(),
                None => false,
            };
            if !fits {
                if let Some(gs) = gs {
                    let old = self.composite.borrow_mut().take();
                    drop(old);
                    let nb = gs.create_buffer();
                    *self.composite.borrow_mut() = nb;
                }
                let Some(c) = self.composite.borrow().clone() else { return true };
                c.init(self.width().cast_unsigned(), self.height().cast_unsigned(), 1);
            }
            let Some(c) = self.composite.borrow().clone() else { return true };
            if c.lock(lock_flags::WRITE_DISCARD) {
                c.fill_all(0, None);
                c.unlock(lock_flags::WRITE_DISCARD);
            }
            if c.lock(lock_flags::WRITE_BLT) {
                // The original reads `background` without a null check.
                let bg = self.background.borrow().clone().expect("GZPaint: null background");
                let snap = *self.st.borrow();
                self.compose(&snap, &c, &bg);
                c.unlock(lock_flags::WRITE_BLT);
            }
        }
        let Some(c) = self.composite.borrow().clone() else { return true };
        let Some(dst) = self.win.buffer_to_draw_to_ref() else { return true };
        if !dst.lock(lock_flags::WRITE_BLT) {
            return true;
        }
        let src = c.get_buffer_area();
        let area = self.win.area_to_draw_to();
        dst.blt(&*c, &src, &area, None);
        dst.unlock(lock_flags::WRITE_BLT);
        true
    }

    /// Only in Avenue (live play): the paint is pure once the frame is composed (while it is marked dirty, the
    /// paint composes it again first). Then hashes everything it reads: the composed frame and the background it
    /// is made from, and the layout, arrow and hover state that compose it.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use av_win::controls::paint_hash;
        use std::hash::Hash;
        let st = *self.st.borrow();
        if st.dirty {
            return false;
        }
        (st.arrow_w, st.arrow_h, st.tile_h, st.frame_w, st.frame_h, st.frame_top).hash(h);
        (st.width_inset_17c, st.anchor_dx_180, st.anchor_dy_184).hash(h);
        paint_hash::rect(&st.content, h);
        (st.arrow_up, st.arrow_down, st.hover as u8, st.pressed as u8).hash(h);
        paint_hash::buffer(self.composite.borrow().as_ref(), h);
        paint_hash::buffer(self.background.borrow().as_ref(), h);
        true
    }

    /// Only the arrow column counts as inside: the rightmost pixels, as wide as `arrow_w`.
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        if (y | x) < 0 {
            return false;
        }
        let w = self.width();
        if w <= x || self.height() <= y {
            return false;
        }
        w.wrapping_sub(self.st.borrow().arrow_w) <= x
    }

    /// Converts the screen point to window coordinates, then tests it with the window-coordinate check.
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        let (mut x, mut y) = (x, y);
        self.screen_to_window_coordinates(&mut x, &mut y);
        WinInterface::is_point_in_window_window_coordinates(self, x, y)
    }

    /// Works out which arrow is under the mouse: 0 when left of the column, 1 when above the top of
    /// the content rectangle, 2 when below its bottom, otherwise 0. If the hovered arrow changed,
    /// marks the window dirty and invalidates itself and its parents. Returns true.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (content, arrow_w) = {
            let st = self.st.borrow();
            (st.content, st.arrow_w)
        };
        let new = if self.width().wrapping_sub(arrow_w) > x {
            Arrow::None
        } else if content.top > y {
            Arrow::Up
        } else if content.bottom < y {
            Arrow::Down
        } else {
            Arrow::None
        };
        {
            let mut st = self.st.borrow_mut();
            if st.hover == new {
                return true;
            }
            st.hover = new;
            st.dirty = true;
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Clears the hovered arrow when the mouse leaves; if one was hovered, marks the window dirty and invalidates itself and its parents. Returns true.
    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        {
            let mut st = self.st.borrow_mut();
            if st.hover == Arrow::None {
                return true;
            }
            st.hover = Arrow::None;
            st.dirty = true;
        }
        self.invalidate_self_and_parents();
        true
    }

    /// When over an arrow: records it as pressed, marks dirty and invalidates itself and its parents, posts the scroll message, sets the timer's callback to `scroll_content_callback`, starts it periodically with the initial repeat period on this window, and captures the mouse. Returns true.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        {
            let mut st = self.st.borrow_mut();
            if st.hover == Arrow::None {
                return true;
            }
            st.pressed = st.hover;
            st.dirty = true;
        }
        self.invalidate_self_and_parents();
        self.post_scroll();
        let me = self.me.clone();
        self.timer.set_callback_function(Some(Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.scroll_content_callback();
            }
        })));
        self.timer.start_periodic(
            K_INITIAL_SCROLL_REPEAT_PERIOD_MS,
            self.me.upgrade().map(|me| av_win::rz::KeepAlive::Win(me)),
        );
        set_capture(self);
        true
    }

    /// Releases mouse capture; if an arrow was pressed, clears it, marks dirty and invalidates itself and its parents; stops the timer. Returns true.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        release_capture(self);
        let was_pressed = {
            let mut st = self.st.borrow_mut();
            let was = st.pressed != Arrow::None;
            if was {
                st.pressed = Arrow::None;
                st.dirty = true;
            }
            was
        };
        if was_pressed {
            self.invalidate_self_and_parents();
        }
        self.timer.stop();
        true
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<TertiaryFrameState>();
    }

    #[test]
    fn default_state_is_zeroed_with_no_arrow_active() {
        let s = TertiaryFrameState::default();
        assert!(!s.dirty && !s.arrow_up && !s.arrow_down);
        assert_eq!((s.hover, s.pressed), (Arrow::None, Arrow::None));
        assert_eq!(s.content, Rect { left: 0, top: 0, right: 0, bottom: 0 });
    }

    #[test]
    fn enable_arrows_marks_dirty_only_on_change() {
        let f = WinTertiaryMenuFrame::new();
        f.enable_arrows(false, false);
        assert!(!f.st.borrow().dirty);
        f.enable_arrows(true, false);
        let st = *f.st.borrow();
        assert!(st.arrow_up && !st.arrow_down && st.dirty);
    }
}
