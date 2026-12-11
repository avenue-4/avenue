//! Math helpers.
//! These are simple utility functions used throughout the engine.
/// 2D vector — used everywhere as Vector2
use crate::cast::*;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

impl Vector2 {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(&self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn length_squared(&self) -> f32 {
        self.x * self.x + self.y * self.y
    }

    pub fn normalize(&self) -> Self {
        let len = self.length();
        if len == 0.0 {
            return *self;
        }
        Self { x: self.x / len, y: self.y / len }
    }

    pub fn dot(&self, other: &Self) -> f32 {
        self.x * other.x + self.y * other.y
    }
}

impl std::ops::Add for Vector2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self { x: self.x + rhs.x, y: self.y + rhs.y }
    }
}

impl std::ops::Sub for Vector2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self { x: self.x - rhs.x, y: self.y - rhs.y }
    }
}

impl std::ops::Mul<f32> for Vector2 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self { x: self.x * rhs, y: self.y * rhs }
    }
}

/// 3D vector — Vector3
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector3 {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn length(&self) -> f32 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }

    pub fn length_squared(&self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    pub fn normalize(&self) -> Self {
        let len = self.length();
        if len == 0.0 {
            return *self;
        }
        Self { x: self.x / len, y: self.y / len, z: self.z / len }
    }

    pub fn dot(&self, other: &Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(&self, other: &Self) -> Self {
        Self {
            x: self.y * other.z - self.z * other.y,
            y: self.z * other.x - self.x * other.z,
            z: self.x * other.y - self.y * other.x,
        }
    }
}

impl std::ops::Add for Vector3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self { x: self.x + rhs.x, y: self.y + rhs.y, z: self.z + rhs.z }
    }
}

impl std::ops::Sub for Vector3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self { x: self.x - rhs.x, y: self.y - rhs.y, z: self.z - rhs.z }
    }
}

impl std::ops::Mul<f32> for Vector3 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self { x: self.x * rhs, y: self.y * rhs, z: self.z * rhs }
    }
}

/// Axis-aligned rectangle — IntRect / `GridRect`<int>
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// `GridRect::UnionRect`
    pub fn union_rect(&self, other: &Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let r = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.left < r.right && r.top < r.bottom { Some(r) } else { None }
    }
}

/// ARGB color — used in 3D color constants
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorARGB8 {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ColorARGB8 {
    pub const fn new(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { a, r, g, b }
    }

    pub fn to_u32(&self) -> u32 {
        u32::from(self.a) << 24 | u32::from(self.r) << 16 | u32::from(self.g) << 8 | u32::from(self.b)
    }

    pub fn from_u32(v: u32) -> Self {
        Self { a: (v >> 24) as u8, r: (v >> 16).trunc::<u8>(), g: (v >> 8).trunc::<u8>(), b: v.trunc::<u8>() }
    }
}

/// Matching 3D color constants from the original source
pub mod colors {
    use super::ColorARGB8;

    pub const BLACK: ColorARGB8 = ColorARGB8::new(255, 0, 0, 0);
    pub const WHITE: ColorARGB8 = ColorARGB8::new(255, 255, 255, 255);
    pub const RED: ColorARGB8 = ColorARGB8::new(255, 255, 0, 0);
    pub const GREEN: ColorARGB8 = ColorARGB8::new(255, 0, 255, 0);
    pub const BLUE: ColorARGB8 = ColorARGB8::new(255, 0, 0, 255);
    pub const CYAN: ColorARGB8 = ColorARGB8::new(255, 0, 255, 255);
    pub const YELLOW: ColorARGB8 = ColorARGB8::new(255, 255, 255, 0);
    pub const ORANGE: ColorARGB8 = ColorARGB8::new(255, 255, 165, 0);
    pub const PURPLE: ColorARGB8 = ColorARGB8::new(255, 128, 0, 128);
    pub const GRAY50: ColorARGB8 = ColorARGB8::new(255, 128, 128, 128);
}

/// Evaluates a cubic Bezier curve.
/// Used in earthquake fault line calculation and elsewhere.
pub fn eval_bezier(points: &[Vector2; 4], t: f32) -> Vector2 {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;

    let w0 = u * uu; // (1-t)^3
    let w1 = uu * 3.0 * t; // 3(1-t)^2 * t
    let w2 = u * 3.0 * tt; // 3(1-t) * t^2
    let w3 = tt * t; // t^3

    Vector2 {
        x: points[0].x * w0 + points[1].x * w1 + points[2].x * w2 + points[3].x * w3,
        y: points[0].y * w0 + points[1].y * w1 + points[2].y * w2 + points[3].y * w3,
    }
}

/// Linear interpolation
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Clamp to range
pub fn clamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}

#[cfg(test)]
mod tests;
