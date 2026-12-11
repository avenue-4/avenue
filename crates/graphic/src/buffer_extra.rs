//! Re-creates a buffer's surfaces in another color type, using a temporary [`PixelBuffer`] and two blits, and keeps the transparent color.
//! Works on [`BufferInterface`] buffers.
//! Nothing in `SimCity` 4 reaches this: the classes that would call it are never instantiated, and no resource type is registered to them.

use crate::buffer::{BufferInterface, PixelBuffer};
use crate::color_type::BufferColorType;
use std::rc::Rc;

/// Lock flags both Blts run under (0x8010).
const LOCK_FLAGS: u32 = 0x8010;

/// `ConvertBufferFromFormatToFormat(buffer, type)`.
///
/// Same type: true, nothing touched. Otherwise, in the original's order: the
/// transparent color is read and removed, a new PixelBuffer (COM CLSID
/// 0xC470D325) gets the size and the new type and a copy of the pixels, the
/// buffer is shut down, re-initialised with the new type and gets the pixels
/// back, and the transparent color is set again, converted through RGB. A
/// failure on the way returns false with the buffer as far as it got (the
/// transparency is gone from the first step on). `new_buffer` stands for the
/// COM call (None: `GetClassObject` failed).
pub fn convert_buffer_from_format_to_format_with(
    buffer: &dyn BufferInterface,
    color_type: u32,
    new_buffer: impl FnOnce() -> Option<Rc<dyn BufferInterface>>,
) -> bool {
    if buffer.get_color_type().color_type == color_type {
        return true;
    }
    let (w, h) = (buffer.width(), buffer.height());
    let key = buffer.get_transparent_color();
    buffer.remove_transparency();
    // The original ignores ConvertNativeValueToRGB's result (its outputs stay
    // as they were on the stack when it fails; zeros here).
    let rgb = key.map(|k| buffer.convert_native_value_to_rgb(k).unwrap_or((0, 0, 0)));
    let Some(copy) = new_buffer() else { return false };
    // d_100a1c2f0: the bits per pixel of types 2..=9, or-ed into the high word.
    let ct = BufferColorType::of(color_type);
    if !copy.init(w, h, ct) {
        return false;
    }
    if copy.lock(LOCK_FLAGS) {
        copy.blt(buffer, &buffer.get_buffer_area(), &copy.get_buffer_area(), None);
        copy.unlock(LOCK_FLAGS);
    }
    buffer.shutdown();
    if !buffer.init(w, h, ct) {
        return false;
    }
    if buffer.lock(LOCK_FLAGS) {
        buffer.blt(copy.as_ref(), &copy.get_buffer_area(), &buffer.get_buffer_area(), None);
        buffer.unlock(LOCK_FLAGS);
    }
    if let Some((r, g, b)) = rgb {
        let native = buffer.convert_rgb_value_to_native(r, g, b);
        buffer.set_transparency(native);
    }
    true
}

/// [`convert_buffer_from_format_to_format_with`] with a new [`PixelBuffer`], the
/// class COM creates for CLSID 0xC470D325.
pub fn convert_buffer_from_format_to_format(buffer: &dyn BufferInterface, color_type: u32) -> bool {
    convert_buffer_from_format_to_format_with(
        buffer,
        color_type,
        || Some(PixelBuffer::new() as Rc<dyn BufferInterface>),
    )
}
