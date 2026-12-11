//! The few numeric casts the host makes on purpose, each named so the loss is visible at the call site.
//! Plain `as` casts. (The rewrite had these in `x86_math::narrow`; the port keeps its own copy, inferred from the
//! call sites: `i64`/`u64` to `f64`, `usize` to `i64`, `u64` to `u32`, `u32` to `f32`.)

// This module is the one place the host casts on purpose; the crate has no `framework` dependency.
/// An integer that `lossy_f64` accepts.
pub trait ToF64 {
    /// `self as f64`.
    fn to_f64(self) -> f64;
}
impl ToF64 for i64 {
    #[allow(clippy::cast_precision_loss)]
    fn to_f64(self) -> f64 {
        self as f64
    }
}
impl ToF64 for u64 {
    #[allow(clippy::cast_precision_loss)]
    fn to_f64(self) -> f64 {
        self as f64
    }
}
impl ToF64 for usize {
    #[allow(clippy::cast_precision_loss)]
    fn to_f64(self) -> f64 {
        self as f64
    }
}

/// `value as f64`: rounds above 2^53.
pub fn lossy_f64<T: ToF64>(value: T) -> f64 {
    value.to_f64()
}

/// `value as f32`: rounds above 2^24.
#[allow(clippy::cast_precision_loss)]
pub fn lossy_f32(value: u32) -> f32 {
    value as f32
}

/// `value as i64`: wraps above `i64::MAX`.
#[allow(clippy::cast_possible_wrap)]
pub fn wrap_i64(value: usize) -> i64 {
    value as i64
}

/// `value as u32`: keeps the low 32 bits.
#[allow(clippy::cast_possible_truncation)]
pub fn truncate_u32(value: u64) -> u32 {
    value as u32
}
