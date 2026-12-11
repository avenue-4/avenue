use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use crate::thread_state::THREAD_STATE;
use av_iface::*;
use av_win::win::{WinInterface, Window, redraw_skip};
use framework::math::Rect;

mod visible_bands;
use visible_bands::VisibleBands;

#[cfg(test)]
mod tests;

/// Draws the edge of a blit using `graphic::blt::draw_extra::rz_draw_blt_edge`, unwrapping the destination buffer from `graphic_bind::GBuf`. A destination that is not a graphic buffer (the av_win test rasterizer) has no graphic surface, so it does not receive the edge.
/// The draw bypasses the wrapper's damage report, so the areas it can write ([`edge_areas`]) are reported here: on
/// the screen the frame path then uploads the border and clears it again under the 3D view once it goes away.
pub(crate) fn blt_edge(
    dst: &Rc<dyn av_win::draw::BufferInterface>,
    src: &Rc<dyn BufferInterface>,
    src_rect: &Rect,
    dst_rect: &Rect,
    center: bool,
) {
    if let Some(g) = dst.graphic_buffer() {
        graphic::blt::draw_extra::draw_blt_edge(&*g, &**src, src_rect, dst_rect, center);
        let cell = (src_rect.right - src_rect.left, src_rect.bottom - src_rect.top);
        for r in edge_areas(dst_rect, cell, center) {
            av_win::graphic_bind::note_direct_write(&**dst, &r);
        }
    }
}

/// The areas an edge draw of `dst` with cells of `cell` (width, height) can write: the top and bottom cell rows
/// (corners included) and the left and right cell columns between them, or the whole middle band when the centre is
/// filled. A window narrower or shorter than two cells makes the corners reach past `dst`; the rows cover them. An
/// area can be empty.
fn edge_areas(dst: &Rect, cell: (i32, i32), center: bool) -> [Rect; 4] {
    let (cw, ch) = cell;
    let (l, t, r, b) = (dst.left, dst.top, dst.right, dst.bottom);
    let (x0, x1) = (l.min(r - cw), r.max(l + cw));
    let top = Rect { left: x0, top: t, right: x1, bottom: t + ch };
    let bottom = Rect { left: x0, top: b - ch, right: x1, bottom: b };
    if center {
        let middle = Rect { left: x0, top: t + ch, right: x1, bottom: b - ch };
        return [top, bottom, middle, Rect::default()];
    }
    let left = Rect { left: l, top: t + ch, right: l + cw, bottom: b - ch };
    let right = Rect { left: r - cw, top: t + ch, right: r, bottom: b - ch };
    [top, bottom, left, right]
}

/// An alert border window, built on a `Window` base.
/// Holds the alert border image and its render properties.
pub struct WinAlertBorder {
    pub base: Window,
    pub image: RefCell<Option<Rc<dyn BufferInterface>>>,
    pub render_properties: Option<Rc<dyn RenderPropertiesInterface>>,
    /// Live play only: which part of each border cell of the current image shows anything.
    visible_bands: RefCell<Option<VisibleBands>>,
}

/// Index of the render property read when painting: property records are 64 bytes each, with the value at offset 0x38, so the index is (0x8b8 - 0x38) / 64 = 34. The byte offset of this property is 2232.
pub const RENDER_PROP_ALERT_BORDER: u32 = (0x8b8 - 0x38) / 64;

impl WinAlertBorder {
    /// Constructor: keeps a reference to the render properties.
    pub fn new() -> Rc<Self> {
        let rc = av_win::win::finish_new(Self {
            base: Window::new(),
            image: RefCell::new(None),
            render_properties: ctx().try_render_properties(),
            visible_bands: RefCell::new(None),
        });
        THREAD_STATE.with(|tls| tls.alert_borders.publish(&rc));
        rc
    }

    /// The alert border behind a window handle, read from this crate's typed slot. None for a
    /// window this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinAlertBorder>> {
        THREAD_STATE.with(|tls| tls.alert_borders.get(handle))
    }
    /// Replaces the image. When an image is given, sets its transparency to magenta (255, 0, 255), converted to the native pixel format. Then invalidates this window and its parents.
    /// Only in Avenue (live play): when the image changes, the edge cells the old one painted on the screen are
    /// reported exposed, so the frame path clears them even when the border was skipped and kept its pixels.
    pub fn set_image(&self, img: Option<&Rc<dyn BufferInterface>>) {
        let same = match (self.image.borrow().as_ref(), img) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same
            && redraw_skip::active()
            && self.base.buffer_to_draw_to_ref().is_some_and(|b| redraw_skip::is_screen(&b))
        {
            for r in self.border_areas() {
                av_win::exposed::record(r);
            }
        }
        *self.image.borrow_mut() = img.cloned();
        *self.visible_bands.borrow_mut() = None;
        if let Some(b) = self.image.borrow().as_ref() {
            let c = b.convert_rgb_value_to_native(255, 0, 255);
            b.set_transparency(c);
        }
        self.invalidate_self_and_parents();
    }
    /// Paints the alert border. If there is an image and the render property at index 34 is set, locks the destination buffer with flags 0x8010. If the lock succeeds, draws the image's edge into the rect (0, 0, w/3, h/3) using the window's stored rect and the flag `false`, where `w` and `h` are the image's unsigned width and height divided by 3. Then unlocks the buffer. Always returns true.
    pub fn paint_border(&self) -> bool {
        let buf = self.base.buffer_to_draw_to_ref();
        if framework::clock::deterministic() {
            return self.paint_border_with(buf, blt_edge);
        }
        self.paint_border_with(buf, |dst, src, src_rect, dst_rect, center| {
            self.blt_edge_visible(dst, src, src_rect, dst_rect, center);
        })
    }
    /// The screen areas (logical pixels) [`Self::paint_border`] can write: the edge cells of the area it draws to when
    /// it has an image and the alert border render property is on, else nothing.
    fn border_areas(&self) -> Vec<Rect> {
        let Some(img) = self.image.borrow().clone() else { return Vec::new() };
        if !self.render_properties.as_ref().is_some_and(|rp| rp.bool_value(RENDER_PROP_ALERT_BORDER)) {
            return Vec::new();
        }
        let cell = ((img.width() / 3).cast_signed(), (img.height() / 3).cast_signed());
        edge_areas(&self.base.area_to_draw_to(), cell, false)
            .into_iter()
            .filter(|r| r.left < r.right && r.top < r.bottom)
            .collect()
    }
    /// The body of [`Self::paint_border`] with the destination buffer and the edge-drawing function passed in, so tests can record the calls made.
    pub fn paint_border_with(
        &self,
        buf: Option<Rc<dyn av_win::draw::BufferInterface>>,
        blt_edge: impl FnOnce(&Rc<dyn av_win::draw::BufferInterface>, &Rc<dyn BufferInterface>, &Rect, &Rect, bool),
    ) -> bool {
        let Some(img) = self.image.borrow().clone() else { return true };
        // The original reads render_properties->f18 without checking for null; without spRenderProperties the port does not draw.
        match self.render_properties.as_ref() {
            Some(rp) if rp.bool_value(RENDER_PROP_ALERT_BORDER) => {}
            _ => return true,
        }
        // The original reads the buffer without checking for null.
        let Some(buf) = buf else { return true };
        if !buf.lock(av_win::draw::lock_flags::WRITE_BLT) {
            return true;
        }
        let w = img.width() / 3;
        let h = img.height() / 3;
        let src = Rect { left: 0, top: 0, right: w.cast_signed(), bottom: h.cast_signed() };
        blt_edge(&buf, &img, &src, &self.base.area_to_draw_to(), false);
        buf.unlock(av_win::draw::lock_flags::WRITE_BLT);
        true
    }
}

// Reference counting is done by the `Rc`, with no side effects, so these use the defaults. The interface lookup is the window's (below).
impl Object for WinAlertBorder {}

impl WinAlertBorderInterface for WinAlertBorder {
    /// Returns this window as an `WinInterface`.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.base.this()
    }
    fn set_image(&self, image: Option<&Rc<dyn BufferInterface>>) {
        WinAlertBorder::set_image(self, image);
    }
}

impl WinInterface for WinAlertBorder {
    av_win::impl_win_plumbing!(base);
    // Interface query: answers the alert-border interface (IID 0xca5d3290) first, then defers to the window's own interfaces.
    av_win::win_interface_ids! { WinAlertBorder { dyn WinAlertBorderInterface } }
    /// Answers the window interface IDs and the alert-border IID 0xca5d3290.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_ALERT_BORDER || av_win::win::base::query_interface(iid)
    }
    fn on_paint(&self) -> bool {
        self.paint_border()
    }
    /// Only in Avenue (live play): the border paints its edge cells only (nothing while the game runs), so its plot
    /// is no screen write over the whole view it covers.
    fn paint_screen_areas(&self, out: &mut Vec<Rect>) -> bool {
        out.extend(self.border_areas());
        true
    }
    /// Only in Avenue (live play): the border draws the same pixels for the same image (its identity, size and
    /// content) and the same alert border render property.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use std::hash::Hash;
        match self.image.borrow().as_ref() {
            Some(img) => {
                Rc::as_ptr(img).cast::<()>().hash(h);
                (img.width(), img.height(), img.get_change_counter()).hash(h);
            }
            None => 0usize.hash(h),
        }
        self.render_properties.as_ref().is_some_and(|rp| rp.bool_value(RENDER_PROP_ALERT_BORDER)).hash(h);
        true
    }
}
// Reference counting is done by the `Rc`. `as_igz_win` returns this window.
// Dropping the window releases its render-properties and image references.

/// The class itself as a face keyed by its CLSID `0xca5d_3294` (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only, the original's interface lookup does not
/// answer a CLSID), for the contract tests that read the WinAlertBorder state the layout made.
impl framework::object::InterfaceId for WinAlertBorder {
    const IID: u32 = 0xca5d_3294;
}
framework::role_slot!(WinAlertBorder);
