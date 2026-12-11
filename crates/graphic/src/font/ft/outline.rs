//! `FT_Outline` and the outline helpers of `FreeType` 2.0.4
//! (src/base/ftoutln.c), with the 32-bit `FT_Pos` of the game's build.

use super::calc::mul_fix;
use framework::cast::*;

/// `FT_Vector` (26.6 pixels or font units, depending on the stage).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vector {
    pub x: i32,
    pub y: i32,
}

impl Vector {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// `FT_BBox`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BBox {
    pub x_min: i32,
    pub y_min: i32,
    pub x_max: i32,
    pub y_max: i32,
}

/// `FT_Matrix` (16.16 coefficients).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Matrix {
    pub xx: i32,
    pub xy: i32,
    pub yx: i32,
    pub yy: i32,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { xx: 0x1_0000, xy: 0, yx: 0, yy: 0x1_0000 };
}

/// `FT_Curve_Tag` values (the low two bits of a point tag).
pub mod tag {
    pub const CONIC: u8 = 0;
    pub const ON: u8 = 1;
    pub const CUBIC: u8 = 2;

    /// `FT_CURVE_TAG`.
    pub const fn curve(t: u8) -> u8 {
        t & 3
    }
}

/// `ft_outline`_* flags.
pub mod flags {
    pub const OWNER: u32 = 1;
    pub const EVEN_ODD_FILL: u32 = 2;
    pub const REVERSE_FILL: u32 = 4;
    pub const IGNORE_DROPOUTS: u32 = 8;
    pub const HIGH_PRECISION: u32 = 256;
    pub const SINGLE_PASS: u32 = 512;
}

/// `FT_Err`_* values the ported code returns (fterrors.h of 2.0.4).
pub mod err {
    pub const INVALID_ARGUMENT: i32 = 0x06;
    pub const INVALID_GLYPH_INDEX: i32 = 0x10;
    pub const INVALID_GLYPH_FORMAT: i32 = 0x12;
    pub const CANNOT_RENDER_GLYPH: i32 = 0x13;
    pub const INVALID_OUTLINE: i32 = 0x14;
    pub const INVALID_COMPOSITE: i32 = 0x15;
    pub const TOO_MANY_HINTS: i32 = 0x16;
    pub const INVALID_STREAM_OPERATION: i32 = 0x55;
    pub const RASTER_OVERFLOW: i32 = 0x62;
    pub const TABLE_MISSING: i32 = 0x8E;
}

/// `FT_Outline`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    pub points: Vec<Vector>,
    pub tags: Vec<u8>,
    /// Index of the last point of each contour (`FT_Outline.contours`).
    pub contours: Vec<i16>,
    pub flags: u32,
}

impl Outline {
    pub fn n_points(&self) -> usize {
        self.points.len()
    }

    /// `FT_Outline_Get_CBox`: the box of every point, control points
    /// included; all zero for an empty outline.
    pub fn get_cbox(&self) -> BBox {
        let Some(first) = self.points.first() else { return BBox::default() };
        let mut b = BBox { x_min: first.x, y_min: first.y, x_max: first.x, y_max: first.y };
        for v in &self.points[1..] {
            if v.x < b.x_min {
                b.x_min = v.x;
            }
            if v.x > b.x_max {
                b.x_max = v.x;
            }
            if v.y < b.y_min {
                b.y_min = v.y;
            }
            if v.y > b.y_max {
                b.y_max = v.y;
            }
        }
        b
    }

    /// `FT_Outline_Translate`.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        for v in &mut self.points {
            v.x = v.x.wrapping_add(dx);
            v.y = v.y.wrapping_add(dy);
        }
    }

    /// `FT_Outline_Transform`.
    pub fn transform(&mut self, m: &Matrix) {
        for v in &mut self.points {
            *v = vector_transform(*v, m);
        }
    }
}

/// `FT_Vector_Transform`.
pub fn vector_transform(v: Vector, m: &Matrix) -> Vector {
    Vector {
        x: mul_fix(v.x, m.xx).wrapping_add(mul_fix(v.y, m.xy)),
        y: mul_fix(v.x, m.yx).wrapping_add(mul_fix(v.y, m.yy)),
    }
}

/// The callbacks of `FT_Outline_Funcs` (shift and delta are 0 for both
/// rasterizers). A non-zero return aborts the decomposition.
pub trait OutlineSink {
    fn move_to(&mut self, to: Vector) -> i32;
    fn line_to(&mut self, to: Vector) -> i32;
    fn conic_to(&mut self, control: Vector, to: Vector) -> i32;
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) -> i32;
}

/// `FT_Outline_Decompose`: walks the contours, turning runs of conic
/// control points into conic segments through their midpoints.
pub fn decompose(outline: &Outline, sink: &mut dyn OutlineSink) -> i32 {
    let pts = &outline.points;
    let tags = &outline.tags;
    let mut first: usize = 0;
    for &last in &outline.contours {
        let last = i32::from(last).wrap::<usize>();
        // `limit` and `point` are indices; `point` may start one before
        // `first` (the C code steps the pointer back), hence isize.
        let mut limit = last.cast_signed();
        let mut v_start = pts[first];
        let mut v_control;
        let mut point = first.cast_signed();
        let t0 = tag::curve(tags[first]);
        if t0 == tag::CUBIC {
            return err::INVALID_OUTLINE;
        }
        if t0 == tag::CONIC {
            // Start at the last point if it is on the curve, else at the
            // middle of the first and last control points.
            let v_last = pts[last];
            if tag::curve(tags[last]) == tag::ON {
                v_start = v_last;
                limit -= 1;
            } else {
                v_start.x = i32::midpoint(v_start.x, v_last.x);
                v_start.y = i32::midpoint(v_start.y, v_last.y);
            }
            point -= 1;
        }
        let e = sink.move_to(v_start);
        if e != 0 {
            return e;
        }
        let mut closed = false;
        while point < limit {
            point += 1;
            let t = tag::curve(tags[point.cast_unsigned()]);
            match t {
                tag::ON => {
                    let e = sink.line_to(pts[point.cast_unsigned()]);
                    if e != 0 {
                        return e;
                    }
                }
                tag::CONIC => {
                    v_control = pts[point.cast_unsigned()];
                    loop {
                        if point < limit {
                            point += 1;
                            let t = tag::curve(tags[point.cast_unsigned()]);
                            let vec = pts[point.cast_unsigned()];
                            if t == tag::ON {
                                let e = sink.conic_to(v_control, vec);
                                if e != 0 {
                                    return e;
                                }
                                break;
                            }
                            if t != tag::CONIC {
                                return err::INVALID_OUTLINE;
                            }
                            let v_middle =
                                Vector::new(i32::midpoint(v_control.x, vec.x), i32::midpoint(v_control.y, vec.y));
                            let e = sink.conic_to(v_control, v_middle);
                            if e != 0 {
                                return e;
                            }
                            v_control = vec;
                            continue;
                        }
                        let e = sink.conic_to(v_control, v_start);
                        if e != 0 {
                            return e;
                        }
                        closed = true;
                        break;
                    }
                    if closed {
                        break;
                    }
                }
                _ => {
                    if point + 1 > limit || tag::curve(tags[(point + 1).cast_unsigned()]) != tag::CUBIC {
                        return err::INVALID_OUTLINE;
                    }
                    point += 2;
                    let vec1 = pts[(point - 2).cast_unsigned()];
                    let vec2 = pts[(point - 1).cast_unsigned()];
                    if point <= limit {
                        let e = sink.cubic_to(vec1, vec2, pts[point.cast_unsigned()]);
                        if e != 0 {
                            return e;
                        }
                        continue;
                    }
                    let e = sink.cubic_to(vec1, vec2, v_start);
                    if e != 0 {
                        return e;
                    }
                    closed = true;
                    break;
                }
            }
        }
        if !closed {
            let e = sink.line_to(v_start);
            if e != 0 {
                return e;
            }
        }
        first = last + 1;
    }
    0
}
