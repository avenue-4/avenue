//! Rotary knob drawn from a strip of frames (`knobImage`): a value in [min, max] picks frame 1..frameCount-1, and frame 0 is the disabled frame.
//! The base window is embedded at offset 8 of the struct (0x190 bytes in total).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::draw::{BufferInterface, FontInterface};
use av_win::win::{WinInterface, WinRef, Window};
use framework::cast::*;
use framework::math::Rect;

/// Interface ID of the knob interface (`0x0bcb_f1df`).
pub const IID_IGZ_WIN_KNOB: u32 = 0x0bcb_f1df;
/// Default font style: the starting value, and the fallback `init` uses when no system font is available.
pub const DEFAULT_FONT_STYLE: u32 = 0x6896_3c4c;
/// Window flag cleared by `init`; `init` also sets flag 4.
const INIT_FLAG_CLEAR: u32 = 0x1_0000;
const INIT_FLAG_SET: u32 = 4;
/// Bit that the constructor sets in the flags of `win` (byte 2 of the window flag word).
const CTOR_FLAG: u32 = 0x20 << 16;

/// Current frame, split out so it can be tested. With no image, no frames, or the knob disabled, the frame is 0.
/// With `max > min`, the frame is `(frame_count - 1) * ((value - min) / (max - min))` truncated to an integer, plus 1, capped at `frame_count - 1`, and 1 if that sum is 0. A NaN bound or value fails the `max > min` test and gives 0.
pub fn recalc_frame(
    has_image: bool,
    frame_count: u32,
    enabled: impl FnOnce() -> bool,
    min: f32,
    max: f32,
    value: f32,
) -> u32 {
    if !has_image || frame_count == 0 || !enabled() {
        return 0;
    }
    if !(max > min) {
        return 0;
    }
    let range = max - min;
    let t = (value - min) / range;
    let last = frame_count.wrapping_sub(1);
    let f = (u64::from(last).to_f32_lossy()) * t;
    let raw_frame = (av_win::controls::value_support::cvttss2si64(f).trunc::<u32>()).wrapping_add(1);
    let capped_frame = if raw_frame <= last { raw_frame } else { last };
    if raw_frame != 0 { capped_frame } else { 1 }
}

/// Clamps `x` into `[min, max]`: `x < min ? min : (max < x ? max : x)`.
pub fn clamp_value(x: f32, min: f32, max: f32) -> f32 {
    if x < min {
        min
    } else if max < x {
        max
    } else {
        x
    }
}

pub struct WinKnob {
    me: Weak<WinKnob>,
    /// The base window.
    pub win: Window,
    /// Image buffer shown on the knob.
    pub knob_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The font the knob uses.
    pub font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Written only by the constructor, which sets it to 0.
    pub unused_168: Cell<u64>,
    pub frame_count: Cell<u32>,
    pub min_value: Cell<f32>,
    pub max_value: Cell<f32>,
    pub value: Cell<f32>,
    /// Currently shown frame (quadro atual).
    pub current_frame: Cell<u32>,
    pub font_style: Cell<u32>,
    pub knob_flags: Cell<u32>,
}

impl WinKnob {
    /// Constructor: builds the base window, then starts with no image, zero frames, min 0.0, max 1.0, value 0.0, the default font style, and frame 0. Also sets bit 0x20 in a byte of the base window.
    pub fn new() -> Rc<WinKnob> {
        let rc = Rc::new_cyclic(|me| WinKnob {
            me: me.clone(),
            win: Window::new(),
            knob_image: RefCell::new(None),
            font: RefCell::new(None),
            unused_168: Cell::new(0),
            frame_count: Cell::new(0),
            min_value: Cell::new(0.0),
            max_value: Cell::new(1.0),
            value: Cell::new(0.0),
            current_frame: Cell::new(0),
            font_style: Cell::new(DEFAULT_FONT_STYLE),
            knob_flags: Cell::new(0),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc.win.set_flags_raw(rc.win.flags() | CTOR_FLAG);
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn av_iface::gz::WinKnobInterface>));
        rc
    }

    /// Returns the knob as its base window reference.
    pub fn as_igz_win(&self) -> Option<WinRef> {
        self.me.upgrade().map(|r| r as WinRef)
    }

    /// Replaces the image. When one is given, sets transparency using magenta (255, 0, 255) converted to the native pixel format, then invalidates this window and its parents.
    pub fn set_knob_image(&self, image: Option<Rc<dyn BufferInterface>>) {
        let same = match (&*self.knob_image.borrow(), &image) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.knob_image.replace(image);
        drop(old);
        let img = self.knob_image.borrow().clone();
        if let Some(img) = img {
            let gs = av_win::services::gs().expect("RZ::GS()");
            img.set_transparency(gs.convert_rgb_value_to_native(255, 0, 255));
        }
        self.invalidate_self_and_parents();
    }

    /// Returns the current knob image.
    pub fn get_knob_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.knob_image.borrow().clone()
    }

    /// Applies the system font for `style`; without a font, nothing changes. Returns nothing.
    pub fn set_font_style(&self, style: u32) {
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let Some(font) = wcm.system_font(style.cast_signed()) else { return };
        self.font_style.set(style);
        let same = self.font.borrow().as_ref().is_some_and(|f| Rc::ptr_eq(f, &font));
        if !same {
            let old = self.font.replace(Some(font));
            drop(old);
        }
        self.invalidate_self_and_parents();
    }

    /// Returns the current font style.
    pub fn get_font_style(&self) -> u32 {
        self.font_style.get()
    }

    /// Recomputes the current frame (see [`recalc_frame`]). If the frame changed, stores it and invalidates this window and its parents.
    pub fn recalc_current_frame(&self) {
        let v = recalc_frame(
            self.knob_image.borrow().is_some(),
            self.frame_count.get(),
            || self.is_enabled(),
            self.min_value.get(),
            self.max_value.get(),
            self.value.get(),
        );
        if self.current_frame.get() == v {
            return;
        }
        self.current_frame.set(v);
        self.invalidate_self_and_parents();
    }

    pub fn set_frame_count(&self, n: u32) {
        if self.frame_count.get() == n {
            return;
        }
        self.frame_count.set(n);
        self.recalc_current_frame();
    }

    /// Returns the number of frames.
    pub fn get_frame_count(&self) -> u32 {
        self.frame_count.get()
    }

    /// Sets the minimum value. The current value is clamped to the new range: `value < x ? x : (max < value ? max : value)`.
    pub fn set_min_value(&self, x: f32) {
        if self.min_value.get() == x {
            return;
        }
        self.min_value.set(x);
        let max = self.max_value.get();
        let v = self.value.get();
        self.value.set(if v < x {
            x
        } else if max < v {
            max
        } else {
            v
        });
        self.recalc_current_frame();
    }

    /// Returns the minimum value.
    pub fn get_min_value(&self) -> f32 {
        self.min_value.get()
    }

    /// Sets the maximum value. The current value is clamped to the new range: `value < min ? min : (x < value ? x : value)`.
    pub fn set_max_value(&self, x: f32) {
        if self.max_value.get() == x {
            return;
        }
        self.max_value.set(x);
        let min = self.min_value.get();
        let v = self.value.get();
        self.value.set(if v < min {
            min
        } else if x < v {
            x
        } else {
            v
        });
        self.recalc_current_frame();
    }

    /// Returns the maximum value.
    pub fn get_max_value(&self) -> f32 {
        self.max_value.get()
    }

    pub fn set_value(&self, x: f32) {
        let v = clamp_value(x, self.min_value.get(), self.max_value.get());
        if self.value.get() == v {
            return;
        }
        self.value.set(v);
        self.recalc_current_frame();
    }

    /// Returns the current value.
    pub fn get_value(&self) -> f32 {
        self.value.get()
    }

    pub fn set_knob_flag(&self, mask: u32, on: bool) {
        let f = self.knob_flags.get();
        self.knob_flags.set(if on { f | mask } else { f & !mask });
    }

    pub fn get_knob_flag(&self, mask: u32) -> bool {
        self.knob_flags.get() & mask != 0
    }

    /// Swaps the font in `font`, taking a reference to the new one and releasing the old one,
    /// and returns the current one.
    fn assign_font(&self, f: Option<Rc<dyn FontInterface>>) -> Option<Rc<dyn FontInterface>> {
        let same = match (&*self.font.borrow(), &f) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.font.replace(f);
            drop(old);
        }
        self.font.borrow().clone()
    }
}

impl Drop for WinKnob {
    /// Shuts the knob down, releasing its held references, then drops the base window.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

impl Object for WinKnob {
    // Interfaces this knob answers to. AddRef and Release come from the base window with no side effect, so the defaults apply. The message-target interface is not listed here; the window base provides it.
    framework::interfaces! { WinKnob {
        dyn av_iface::gz::WinKnobInterface,
        dyn Object,
        dyn WinInterface,
    } }
}

impl WinInterface for WinKnob {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZ_WIN_KNOB || av_win::win::base::query_interface(iid)
    }

    /// Initialises the knob: clears and sets the window flags, runs the base window's init, and sets the font from the stored style. Without a font, the default style is used.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_flag(INIT_FLAG_CLEAR, false);
        self.set_flag(INIT_FLAG_SET, true);
        av_win::win::base::init(self);
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let f = wcm.system_font(self.font_style.get().cast_signed());
        if self.assign_font(f).is_some() {
            return true;
        }
        let f = wcm.system_font(DEFAULT_FONT_STYLE.cast_signed());
        self.assign_font(f);
        true
    }

    /// Releases the held image and the second held reference, then shuts down the base window.
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        let img = self.knob_image.borrow_mut().take();
        drop(img);
        let f = self.font.borrow_mut().take();
        drop(f);
        av_win::win::base::shutdown(self)
    }

    /// Paints the knob. The frame width is the window width divided by the frame count. Copies the current frame's slice of the image strip, from x = frame * fw to frame * fw + fw over the full height, to the origin of the drawing context. Frame 0 is used when the knob is disabled.
    fn on_paint(&self) -> bool {
        let img = self.knob_image.borrow().clone();
        let n = self.frame_count.get();
        let Some(img) = img else { return true };
        if n == 0 {
            return true;
        }
        let h = img.height().cast_signed();
        let fw = (img.width() / n).cast_signed();
        let frame = if self.is_enabled() { self.current_frame.get().cast_signed() } else { 0 };
        let x = frame.wrapping_mul(fw);
        let src = Rect { left: x, top: 0, right: x.wrapping_add(fw), bottom: h };
        let dst = Rect { left: 0, top: 0, right: fw, bottom: h };
        let dc = self.win.draw_context_ref().expect("cGZWin+0xa0 draw context");
        dc.blt(&img, &src, &dst);
        true
    }

    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the frame strip, the frame
    /// count, the frame shown and whether the knob is enabled (and the range, value, font and flags, kept with
    /// them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use av_win::controls::paint_hash;
        use std::hash::Hash;
        paint_hash::buffer(self.knob_image.borrow().as_ref(), h);
        (self.frame_count.get(), self.current_frame.get(), self.is_enabled()).hash(h);
        for v in [self.min_value.get(), self.max_value.get(), self.value.get()] {
            paint_hash::f32_bits(v, h);
        }
        (self.font_style.get(), self.knob_flags.get()).hash(h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        true
    }
}

/// Knob interface implementation for the player-drive input control, which drives the same slots (show and update). It reaches this knob through `query_object` with the knob interface ID.
impl av_iface::gz::WinKnobInterface for WinKnob {
    /// Wraps the image as the base window's graphic buffer type and sets it. A new wrapper is made on each call, so the same-image check only matches when the image is null.
    fn set_knob_image(&self, image: Option<Rc<dyn av_iface::BufferInterface>>) {
        let img = image.map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn BufferInterface>);
        WinKnob::set_knob_image(self, img);
    }
    /// Sets the frame count.
    fn set_frame_count(&self, n: u32) {
        WinKnob::set_frame_count(self, n);
    }
    /// Sets the minimum value.
    fn set_min_value(&self, x: f32) {
        WinKnob::set_min_value(self, x);
    }
    /// Sets the maximum value.
    fn set_max_value(&self, x: f32) {
        WinKnob::set_max_value(self, x);
    }
    /// Sets the value.
    fn set_value(&self, x: f32) {
        WinKnob::set_value(self, x);
    }
}

#[cfg(test)]
mod tests_f21_drive_knob {
    //! The knob interface the player-drive input control reaches from the knob window, and the
    //! mini-map interface of the mini map: each window publishes its interface when it is created.
    use super::*;
    use framework::concrete_slot::role_of;

    #[test]
    fn drive_knob_reaches_the_knob() {
        let _ = av_win::testing::setup(64, 64);
        let k = WinKnob::new();
        let win: av_win::WinRef = k.clone();
        let d = role_of::<dyn av_iface::gz::WinKnobInterface, _>(&win).expect("a knob window");
        d.set_frame_count(6);
        d.set_min_value(-1.0);
        d.set_max_value(4.0);
        d.set_value(2.5);
        d.set_knob_image(None);
        assert_eq!(k.get_frame_count(), 6);
        assert_eq!(k.get_min_value(), -1.0);
        assert_eq!(k.get_value(), 2.5);
        assert!(k.get_knob_image().is_none());
        assert!(role_of::<dyn WinMiniMapInterface, _>(&win).is_none());
    }

    #[test]
    fn drive_mini_map_is_the_published_interface() {
        let _ = av_win::testing::setup(64, 64);
        let m = crate::win_mini_map::WinMiniMap::new();
        let win: av_win::WinRef = m.clone();
        let f = role_of::<dyn WinMiniMapInterface, _>(&win).expect("a mini map window");
        assert!(std::ptr::addr_eq(Rc::as_ptr(&f), Rc::as_ptr(&m)));
        assert!(role_of::<dyn av_iface::gz::WinKnobInterface, _>(&win).is_none());
    }
}
