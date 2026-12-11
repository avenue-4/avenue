//! Small value types `Window` passes around (IntPoint, Color) and helpers
//! over `framework::math::Rect` (IntRect).

pub use framework::math::Rect;

/// IntPoint: two ints (x at +0, y at +4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Color passed by value: `Window` stores it straight into the 32-bit
/// `fillColorRGB` / `shadeColor` fields, so the packed form is `0xAARRGGBB`
/// (as `SetFillColor(r, g, b)` builds `r << 16 | g << 8 | b`).
pub type Color = u32;

/// Packs the three colour channels into one word as `r << 16 | g << 8 | b`.
pub const fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// The inverse of [`pack_rgb`]: splits a packed word back into its red, green and blue channels.
// const fn: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_truncation)]
pub const fn unpack_rgb(c: u32) -> (u8, u8, u8) {
    ((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Rect helpers matching the inline IntRect code the original expands.
pub trait RectExt {
    fn w(&self) -> i32;
    fn h(&self) -> i32;
    /// The strict overlap test `PlotComposite` uses to decide whether a child
    /// is covered by a sibling: `r1.r > r2.l && r1.l < r2.r && r1.b > r2.t && r1.t < r2.b`.
    fn overlaps(&self, other: &Rect) -> bool;
    fn offset_by(&self, dx: i32, dy: i32) -> Rect;
    fn is_empty_area(&self) -> bool;
}

impl RectExt for Rect {
    fn w(&self) -> i32 {
        self.right - self.left
    }
    fn h(&self) -> i32 {
        self.bottom - self.top
    }
    fn overlaps(&self, o: &Rect) -> bool {
        self.right > o.left && self.left < o.right && self.bottom > o.top && self.top < o.bottom
    }
    fn offset_by(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.left + dx, self.top + dy, self.right + dx, self.bottom + dy)
    }
    fn is_empty_area(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}
