//! `GenericBufferClip` and `GenericBufferClipStretch`: the clipping that the blit entry points and draw helpers perform before calling their `NoClip` variants.

use framework::math::Rect;

use crate::blt::surf::cvtt_i32;
use crate::buffer::BufferInterface;
use framework::cast::*;

/// Clips `dst` to the target's buffer area (right and bottom against the area, left and top against 0) and then to `clip`, moving the matching edges of `src` by the same amounts. Returns false when nothing is left.
/// The alpha-blit wrapper defers to this function.
pub fn generic_buffer_clip(target: &dyn BufferInterface, src: &mut Rect, dst: &mut Rect, clip: Option<&Rect>) -> bool {
    let area = target.get_buffer_area();
    if dst.right > area.right {
        let d = dst.right.wrapping_sub(area.right);
        dst.right = dst.right.wrapping_sub(d);
        src.right = src.right.wrapping_sub(d);
        if dst.right <= dst.left {
            return false;
        }
    }
    if dst.left < 0 {
        let d = dst.left;
        dst.left = 0;
        src.left = src.left.wrapping_sub(d);
        if dst.left >= dst.right {
            return false;
        }
    }
    // The original asks for the buffer area a second time here.
    let area = target.get_buffer_area();
    if dst.bottom > area.bottom {
        let d = dst.bottom.wrapping_sub(area.bottom);
        dst.bottom = dst.bottom.wrapping_sub(d);
        src.bottom = src.bottom.wrapping_sub(d);
        if dst.bottom <= dst.top {
            return false;
        }
    }
    if dst.top < 0 {
        let d = dst.top;
        dst.top = 0;
        src.top = src.top.wrapping_sub(d);
        if dst.top >= dst.bottom {
            return false;
        }
    }
    if let Some(c) = clip {
        if dst.right > c.right {
            let d = dst.right.wrapping_sub(c.right);
            dst.right = c.right;
            src.right = src.right.wrapping_sub(d);
        }
        if c.left > dst.left {
            let d = c.left.wrapping_sub(dst.left);
            dst.left = c.left;
            src.left = src.left.wrapping_add(d);
        }
        if dst.bottom > c.bottom {
            let d = dst.bottom.wrapping_sub(c.bottom);
            dst.bottom = c.bottom;
            src.bottom = src.bottom.wrapping_sub(d);
        }
        if c.top > dst.top {
            let d = c.top.wrapping_sub(dst.top);
            dst.top = c.top;
            src.top = src.top.wrapping_add(d);
        }
    }
    dst.left < dst.right && dst.top < dst.bottom
}

/// GenericBufferClipStretch(BufferInterface*, IntRect& src, IntRect& dst,
/// const IntRect* clip): clips `dst` like [`generic_buffer_clip`] but
/// against `Width()/Height()`, and when anything was cut, rescales `src` with
/// the dst/src ratio in single precision.
///
/// Returns false when nothing is left, and also when a 2:1 reduction
/// (ratio exactly 0.5) would leave a span of one pixel. A `src` that
/// collapses to zero width or height is widened by one pixel: towards the
/// right/bottom when it starts at 0, else towards the left/top.
pub fn generic_buffer_clip_stretch(
    target: &dyn BufferInterface,
    src: &mut Rect,
    dst: &mut Rect,
    clip: Option<&Rect>,
) -> bool {
    let dst_left0 = dst.left;
    let dst_top0 = dst.top;
    let src_w = src.right.wrapping_sub(src.left);
    let src_h = src.bottom.wrapping_sub(src.top);
    let dst_right0 = dst.right;
    let dst_bottom0 = dst.bottom;

    // The excess is tested by its sign after a wrapping subtraction
    // (`sub; test; jle`), not by comparing the two values.
    let excess = dst_right0.wrapping_sub(target.width().cast_signed());
    let mut changed = false;
    if excess > 0 {
        dst.right = dst.right.wrapping_sub(excess);
        changed = true;
        if dst.right <= dst.left {
            return false;
        }
    }
    if dst.left < 0 {
        dst.left = 0;
        changed = true;
        if dst.right <= 0 {
            return false;
        }
    }
    let excess = dst.bottom.wrapping_sub(target.height().cast_signed());
    if excess > 0 {
        dst.bottom = dst.bottom.wrapping_sub(excess);
        changed = true;
        if dst.bottom <= dst.top {
            return false;
        }
    }
    if dst.top < 0 {
        dst.top = 0;
        changed = true;
        if dst.bottom <= 0 {
            return false;
        }
    }
    if let Some(c) = clip {
        if dst.right > c.right {
            dst.right = c.right;
            changed = true;
        }
        if c.left > dst.left {
            dst.left = c.left;
            changed = true;
        }
        if dst.bottom > c.bottom {
            dst.bottom = c.bottom;
            changed = true;
        }
        if c.top > dst.top {
            dst.top = c.top;
            changed = true;
        }
    }
    if dst.right <= dst.left {
        return false;
    }
    let w = dst.right.wrapping_sub(dst.left);
    if dst.bottom <= dst.top {
        return false;
    }
    let h = dst.bottom.wrapping_sub(dst.top);
    if !changed {
        return true;
    }

    let sx = src_w.to_f32_lossy() / dst_right0.wrapping_sub(dst_left0).to_f32_lossy();
    if sx == 0.5 && w == 1 {
        return false;
    }
    let sy = src_h.to_f32_lossy() / dst_bottom0.wrapping_sub(dst_top0).to_f32_lossy();
    if sy == 0.5 && h == 1 {
        return false;
    }
    let dl = dst.left.wrapping_sub(dst_left0);
    if dl != 0 {
        src.left = src.left.wrapping_add(cvtt_i32(dl.to_f32_lossy() * sx));
    }
    let dt = dst.top.wrapping_sub(dst_top0);
    if dt != 0 {
        src.top = cvtt_i32(dt.to_f32_lossy() * sy).wrapping_add(src.top);
    }
    src.right = cvtt_i32(sx * dst.right.wrapping_sub(dst.left).to_f32_lossy() + src.left.to_f32_lossy());
    src.bottom = cvtt_i32(sy * dst.bottom.wrapping_sub(dst.top).to_f32_lossy() + src.top.to_f32_lossy());
    if src.left == src.right {
        if src.left == 0 {
            src.right = src.right.wrapping_add(1);
        } else {
            src.left = src.left.wrapping_sub(1);
        }
    }
    if src.top == src.bottom {
        if src.top == 0 {
            src.bottom = src.bottom.wrapping_add(1);
        } else {
            src.top = src.top.wrapping_sub(1);
        }
    }
    true
}
