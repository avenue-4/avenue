//! The aura meter: a window that fills the left `value` fraction of its area with the fill colour or, when an image is set, tiles one row of the image picked by `value`.
//! Its own reference count is kept separately from the window's. The value is stored as an f64 and the image as an optional buffer.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{IID_WIN_AURA_BAR, Object, WinAuraBarInterface};
use av_win::controls::graph::rzdraw::draw_blt_tiled;
use av_win::draw::{BufferInterface, lock_flags};
use av_win::win::{WinInterface, WinRef, Window};
use framework::math::Rect;

pub(crate) use framework::x86::cvttsd2si;

/// The av_iface interfaces pass `graphic::buffer::BufferInterface`; `Window` draws on
/// `av_win::draw::BufferInterface`: the bridge is `av_win::graphic_bind::GBuf`. A new wrapper per call,
/// so `same_gz_buffer` compares the wrapped buffer (the original's `v3 != a2` pointer test).
// Kept as `Option` because it is used as an `and_then` step by callers in other files.
#[allow(clippy::unnecessary_wraps, reason = "used as a function value with and_then")]
pub(crate) fn to_gz_buffer(b: &Rc<dyn av_iface::BufferInterface>) -> Option<Rc<dyn BufferInterface>> {
    Some(Rc::new(av_win::graphic_bind::GBuf(b.clone())))
}

/// Pointer identity of two buffers, seeing through `GBuf` wrappers.
pub(crate) fn same_gz_buffer(a: Option<&Rc<dyn BufferInterface>>, b: Option<&Rc<dyn BufferInterface>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => {
            Rc::ptr_eq(x, y)
                || match (x.graphic_buffer(), y.graphic_buffer()) {
                    (Some(gx), Some(gy)) => Rc::ptr_eq(&gx, &gy),
                    _ => false,
                }
        }
        (None, None) => true,
        _ => false,
    }
}

/// Without an image, the fill area is the window's area with its right edge moved to `right = (int)((double)(right - left) * value + 0.5) + left`, so the width is scaled by `value` and rounded to the nearest pixel.
pub(crate) fn fill_rect(area: Rect, value: f64) -> Rect {
    let left = area.left;
    let scaled_width = f64::from(area.right.wrapping_sub(left)) * value + 0.5;
    Rect { right: cvttsd2si(scaled_width).wrapping_add(left), ..area }
}

/// With an image, the source row for the tiled blit is centred horizontally: `left = ((imgR - imgL) - (dstR - dstL)) >> 1`. Its top is `(int)((double)(imgB - 1 - imgT) * value + 0.5)`, and it is as wide as the destination and one pixel high.
pub(crate) fn tiled_src_rect(img: Rect, dst: Rect, value: f64) -> Rect {
    let dw = dst.right.wrapping_sub(dst.left);
    let l = img.right.wrapping_sub(img.left).wrapping_sub(dw) >> 1;
    let t = cvttsd2si(f64::from(img.bottom.wrapping_sub(1).wrapping_sub(img.top)) * value + 0.5);
    Rect { left: l, top: t, right: l.wrapping_add(dw), bottom: t.wrapping_add(1) }
}

pub struct WinAuraBar {
    #[allow(
        dead_code,
        reason = "the self handle the original's InterfaceLookup hands out; nothing in the port reads it yet"
    )]
    me: Weak<WinAuraBar>,
    /// The underlying window, a `Window`.
    pub win: Window,
    /// The value, in [0, 1].
    value: Cell<f64>,
    /// The image buffer, held with a reference count.
    image: RefCell<Option<Rc<dyn BufferInterface>>>,
}

thread_local! {
    /// The aura bars this crate created, kept typed next to the window handles they are held through.
    static AURA_BARS: av_iface::concrete_slot::ConcreteSlot<WinAuraBar> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinAuraBar {
    /// Creates the bar with a value of 0.5 and no image, and with its own reference count initialised.
    pub fn new() -> Rc<WinAuraBar> {
        let rc = Rc::new_cyclic(|me| WinAuraBar {
            me: me.clone(),
            win: Window::new(),
            value: Cell::new(f64::from_bits(0x3fe0_0000_0000_0000)),
            image: RefCell::new(None),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        AURA_BARS.with(|s| s.publish(&rc));
        rc
    }

    /// The aura bar behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinAuraBar>> {
        AURA_BARS.with(|s| s.get(handle))
    }

    /// Setting the image takes a reference to the new image and drops the old one, but only when the image actually changes. Then the window and its parents are invalidated so they repaint.
    pub fn set_image_buffer(&self, img: Option<Rc<dyn BufferInterface>>) {
        let same = same_gz_buffer(self.image.borrow().as_ref(), img.as_ref());
        if !same {
            let old = std::mem::replace(&mut *self.image.borrow_mut(), img);
            drop(old);
        }
        self.invalidate_self_and_parents();
    }

    /// Values below 0 are clamped to 0 and values above 1 are clamped to 1. NaN passes through unchanged. The value is stored, then the window and its parents are invalidated so they repaint.
    pub fn set_value_f64(&self, x: f64) {
        let v = if x < 0.0 {
            0.0
        } else if x > 1.0 {
            1.0
        } else {
            x
        };
        self.value.set(v);
        self.invalidate_self_and_parents();
    }

    /// Returns the current value.
    pub fn value(&self) -> f64 {
        self.value.get()
    }
}

impl Drop for WinAuraBar {
    /// The image reference is released as the field drops, and then the base window's Drop runs.
    fn drop(&mut self) {
        let img = self.image.borrow_mut().take();
        drop(img);
    }
}

impl Object for WinAuraBar {
    // Exposes the interfaces this class declares. AddRef and Release come from the base window with no extra side effect, so the defaults apply.
    // `MessageTarget` is not exposed here; the window base provides it.
    framework::interfaces! { WinAuraBar {
        dyn Object,
        dyn WinInterface,
        dyn WinAuraBarInterface,
        struct WinAuraBar,
    } }
}

impl WinAuraBarInterface for WinAuraBar {
    /// Exposed as interface method slot 3: sets the image.
    fn set_image(&self, buffer: Option<&Rc<dyn av_iface::BufferInterface>>) {
        let b = buffer.and_then(to_gz_buffer);
        self.set_image_buffer(b);
    }
    /// Exposed as interface method slot 4: sets the value.
    fn set_value(&self, fraction: f64) {
        self.set_value_f64(fraction);
    }
    /// Exposed as interface method slot 5: gets the value.
    fn get_value(&self) -> f64 {
        self.value()
    }
}

impl WinInterface for WinAuraBar {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == 1 || iid == IID_WIN_AURA_BAR || av_win::win::base::query_interface(iid)
    }

    /// Paints the bar into the window's drawing buffer.
    /// Without an image: locks the buffer with flags 0x8001, fills the fill area (computed as above) with the fill colour clipped to it, then unlocks.
    /// With an image: locks with flags 0x8010, takes a one-pixel-high source row with `top = (int)((double)(imgB - 1 - imgT) * value + 0.5)`, centred horizontally with `(imgW - dstW) >> 1` and as wide as the destination, tiles it into the fill area with a tiled blit, then unlocks.
    /// If the lock fails, returns true without painting.
    fn on_paint(&self) -> bool {
        // The original reads this without a null check.
        let Some(buf) = self.win.buffer_to_draw_to_ref() else { return true };
        let img = self.image.borrow().clone();
        let flags = match img {
            None => {
                if !buf.lock(lock_flags::WRITE_DISCARD) {
                    return true;
                }
                let r = fill_rect(self.win.area_to_draw_to(), self.value.get());
                let color = self.get_fill_color_native();
                buf.fill_all(color, Some(&r));
                lock_flags::WRITE_DISCARD
            }
            Some(img) => {
                if !buf.lock(lock_flags::WRITE_BLT) {
                    return true;
                }
                let dst = self.win.area_to_draw_to();
                let src = tiled_src_rect(img.get_buffer_area(), dst, self.value.get());
                draw_blt_tiled(&buf, &img, &src, &dst, 0, 0, None);
                lock_flags::WRITE_BLT
            }
        };
        buf.unlock(flags);
        true
    }

    /// Only in Avenue (live play): the paint is pure (it writes inside the window: the value is kept in [0, 1]).
    /// Hashes everything it reads: the value, the tiled image and the fill colour.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use av_win::controls::paint_hash;
        use std::hash::Hash;
        paint_hash::f64_bits(self.value.get(), h);
        paint_hash::buffer(self.image.borrow().as_ref(), h);
        (self.get_fill_color_native(), self.get_fill_color_rgb()).hash(h);
        true
    }
}

/// The class itself as a face keyed by its CLSID 0xaa5d16a9 (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only, the original's interface lookup does not
/// answer a CLSID), for the contract tests that read the WinAuraBar state the layout made.
impl framework::object::InterfaceId for WinAuraBar {
    const IID: u32 = 0xaa5d_16a9;
}
framework::role_slot!(WinAuraBar);
