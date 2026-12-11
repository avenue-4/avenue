//! Only in Avenue (live play): hashing helpers for the controls' [`crate::win::WinInterface::paint_state`].
//!
//! A control declares its paint pure by hashing everything its paint reads, so the redraw skip can tell a frame
//! that would paint the same pixels from one that would not. These helpers hash the shared inputs: rectangles,
//! floats, bitmaps and fonts (which are mutable objects shared between windows, so their identity alone is not
//! enough).

use std::hash::{DefaultHasher, Hash};
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::{BufferInterface, FontInterface};

/// Hashes a rectangle's four edges.
pub fn rect(r: &Rect, h: &mut DefaultHasher) {
    (r.left, r.top, r.right, r.bottom).hash(h);
}

/// Whether `inner` lies within `outer` (a paint writing straight to its buffer, unclipped, stays inside the
/// window only when every rectangle it writes does).
pub fn within(inner: &Rect, outer: &Rect) -> bool {
    inner.left >= outer.left && inner.top >= outer.top && inner.right <= outer.right && inner.bottom <= outer.bottom
}

/// Hashes an `f32` by its bits (two values hash the same only when they are the same value).
pub fn f32_bits(v: f32, h: &mut DefaultHasher) {
    v.to_bits().hash(h);
}

/// Hashes an `f64` by its bits.
pub fn f64_bits(v: f64, h: &mut DefaultHasher) {
    v.to_bits().hash(h);
}

/// Hashes an optional bitmap a paint blits: its identity, size and (for a Graphic buffer) its change counter.
pub fn buffer(b: Option<&Rc<dyn BufferInterface>>, h: &mut DefaultHasher) {
    match b {
        Some(b) => {
            1u8.hash(h);
            crate::win::redraw_skip::hash_buffer(b, h);
        }
        None => 0u8.hash(h),
    }
}

/// Hashes an optional font a paint draws with: its identity and every setting that changes the glyphs drawn
/// (style, size, colours, antialiasing, code page and line height).
pub fn font(f: Option<&Rc<dyn FontInterface>>, h: &mut DefaultHasher) {
    match f {
        Some(f) => {
            1u8.hash(h);
            (Rc::as_ptr(f).cast::<()>() as usize).hash(h);
            (f.get_style(), f.get_size(), f.get_font_color(), f.get_font_background_color()).hash(h);
            (f.get_antialiasing(), f.get_code_page(), f.get_line_height()).hash(h);
        }
        None => 0u8.hash(h),
    }
}
