//! fn:operator: port of the original game module (sheet R3-O0-09).

use av_iface::{GridRect, OStream};

/// Writes the rect's four members in order as signed 32-bit values, ignoring each write's result.
/// Returns the stream so calls can be chained.
pub fn write_rect_i32<'a>(s: &'a dyn OStream, r: &GridRect<i32>) -> &'a dyn OStream {
    s.set_sint32(r.x1);
    s.set_sint32(r.y1);
    s.set_sint32(r.x2);
    s.set_sint32(r.y2);
    s
}
