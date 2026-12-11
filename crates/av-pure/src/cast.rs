//! Named numeric conversions. Each method body is the same `as` the original's C++ cast compiled to, so the
//! result is bit for bit what a bare `as` gives; the name says which of the `as` behaviours the call site
//! relies on, and this file is the only place that allows the cast lints (`clippy::cast_*`, `as_conversions`).
//!
//! Use `use crate::cast::*;` (inside the framework crate `use crate::cast::*;`).
//!
//! | call | `as` behaviour kept | source / target |
//! |---|---|---|
//! | `x.trunc::<T>()` | keeps the low bits (wraps) | integer to integer, usually narrower |
//! | `x.wrap::<T>()` | sign- or zero-extends, then reinterprets (`i32` to `u64` is a sign extension) | integer to integer, same width or wider, signedness may change |
//! | `x.reinterpret::<T>()` | same bits, other signedness | integer to integer of the same width (std `cast_signed()` / `cast_unsigned()` exist for the matching pairs; prefer them) |
//! | `f.trunc_sat::<T>()` | toward zero, saturating, NaN is 0 | float to integer |
//! | `x.to_f32_lossy()` / `to_f64_lossy()` | round to nearest even | integer or float to float |
//! | `T::from(x)` | exact | lossless widening (`cast_lossless`) |
//!
//! `trunc`, `wrap` and `reinterpret` have the same body on purpose (the name is the documentation of the call
//! site's intent). Where the original keeps the x86 `cvttss2si` "integer indefinite" result (0x8000_0000 for NaN
//! or out of range), use `crate::x86` (`crate::x86`) instead of `trunc_sat`: a Rust `as` saturates.

#![allow(clippy::as_conversions)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_possible_wrap)]
#![allow(clippy::cast_sign_loss)]
#![allow(clippy::cast_precision_loss)]
#![allow(clippy::cast_lossless)]

/// One `as` conversion from `Self` to `T`: the primitive pair table behind the named methods.
pub trait AsCast<T>: Copy {
    /// `self as T`.
    fn as_cast(self) -> T;
}

/// A primitive integer type (signed or unsigned, 8 to 128 bits, `isize`, `usize`).
pub trait IntPrim: Copy {}
/// `f32` or `f64`.
pub trait FloatPrim: Copy {}
/// Any of the numeric primitives above.
pub trait Prim: Copy {}

macro_rules! impl_as_cast {
    ($($s:ident)*) => { impl_as_cast!(@each [$($s)*] [$($s)*]); };
    (@each [$($s:ident)*] $ts:tt) => { $( impl_as_cast!(@row $s $ts); )* };
    (@row $s:ident [$($t:ident)*]) => {
        $(
            impl AsCast<$t> for $s {
                #[inline(always)]
                fn as_cast(self) -> $t {
                    self as $t
                }
            }
        )*
    };
}

impl_as_cast!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64);

macro_rules! impl_marker {
    ($tr:ident: $($t:ty)*) => { $( impl $tr for $t {} )* };
}

impl_marker!(IntPrim: i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);
impl_marker!(FloatPrim: f32 f64);
impl_marker!(Prim: i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64);

/// Integer to integer conversions with `as` semantics.
pub trait IntCast: IntPrim {
    /// `self as T`: keeps the low bits of `self` (the value wraps when `T` is narrower or the signs differ).
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn trunc<T: IntPrim>(self) -> T
    where
        Self: AsCast<T>,
    {
        self.as_cast()
    }

    /// `self as T` where `T` is as wide as `Self` or wider and the value is meant to change signedness or be
    /// extended (sign-extended when `Self` is signed, zero-extended otherwise), e.g. `-1i32` to `u64` is
    /// `0xffff_ffff_ffff_ffff`.
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn wrap<T: IntPrim>(self) -> T
    where
        Self: AsCast<T>,
    {
        self.as_cast()
    }

    /// `self as T` where `T` has the same width as `Self`: the same bits read with the other signedness.
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn reinterpret<T: IntPrim>(self) -> T
    where
        Self: AsCast<T>,
    {
        self.as_cast()
    }
}

impl<S: IntPrim> IntCast for S {}

/// Float to integer conversion with `as` semantics.
pub trait FloatCast: FloatPrim {
    /// `self as T`: rounds toward zero; a value outside `T`'s range gives `T::MIN`/`T::MAX` (saturates) and NaN
    /// gives 0. This is NOT the x86 `cvttss2si` result (see `x86`).
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn trunc_sat<T: IntPrim>(self) -> T
    where
        Self: AsCast<T>,
    {
        self.as_cast()
    }
}

impl<S: FloatPrim> FloatCast for S {}

/// Conversion of any numeric primitive to a float, with `as` semantics (round to nearest, ties to even).
pub trait ToFloat: Prim {
    /// `self as f32`: rounds when the value has more than 24 significant bits (or is an `f64`).
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn to_f32_lossy(self) -> f32
    where
        Self: AsCast<f32>,
    {
        self.as_cast()
    }

    /// `self as f64`: rounds when the value has more than 53 significant bits (64 and 128 bit integers).
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn to_f64_lossy(self) -> f64
    where
        Self: AsCast<f64>,
    {
        self.as_cast()
    }
}

impl<S: Prim> ToFloat for S {}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! int_edges {
        ($t:ty) => {
            [
                0i64 as $t,
                1i64 as $t,
                0x7fi64 as $t,
                0x80i64 as $t,
                0xffi64 as $t,
                0x7fffi64 as $t,
                0x8000i64 as $t,
                0xffffi64 as $t,
                0x7fff_ffffi64 as $t,
                0x8000_0000u64 as $t,
                0xffff_ffffu64 as $t,
                0x7fff_ffff_ffff_ffffi64 as $t,
                0x8000_0000_0000_0000u64 as $t,
                u64::MAX as $t,
                -1i64 as $t,
                -128i64 as $t,
                -129i64 as $t,
                i64::MIN as $t,
                <$t>::MIN,
                <$t>::MAX,
                <$t>::MAX - 1,
            ]
        };
    }

    macro_rules! float_edges {
        ($t:ty) => {
            [
                0.0f64 as $t,
                -0.0f64 as $t,
                0.5f64 as $t,
                -0.5f64 as $t,
                1.5f64 as $t,
                -1.5f64 as $t,
                255.5f64 as $t,
                256.0f64 as $t,
                -129.0f64 as $t,
                65536.0f64 as $t,
                2147483647.0f64 as $t,
                2147483648.0f64 as $t,
                -2147483648.0f64 as $t,
                -2147483649.0f64 as $t,
                4294967295.0f64 as $t,
                4294967296.0f64 as $t,
                9.3e18f64 as $t,
                -9.3e18f64 as $t,
                1.8446744073709552e19f64 as $t,
                1e30f64 as $t,
                -1e30f64 as $t,
                1e-10f64 as $t,
                16777217.0f64 as $t,
                9007199254740993.0f64 as $t,
                <$t>::MAX,
                <$t>::MIN,
                <$t>::INFINITY,
                <$t>::NEG_INFINITY,
                <$t>::NAN,
            ]
        };
    }

    macro_rules! check_int_source {
        ($s:ty; $($t:ty)*) => {
            for &v in &int_edges!($s) {
                $(
                    assert_eq!(v.trunc::<$t>(), v as $t, "trunc {} -> {} of {}", stringify!($s), stringify!($t), v);
                    assert_eq!(v.wrap::<$t>(), v as $t);
                    assert_eq!(v.reinterpret::<$t>(), v as $t);
                )*
                assert_eq!(v.to_f32_lossy().to_bits(), (v as f32).to_bits());
                assert_eq!(v.to_f64_lossy().to_bits(), (v as f64).to_bits());
            }
        };
    }

    macro_rules! check_float_source {
        ($s:ty; $($t:ty)*) => {
            for &v in &float_edges!($s) {
                $(
                    assert_eq!(v.trunc_sat::<$t>(), v as $t, "trunc_sat {} -> {} of {}", stringify!($s), stringify!($t), v);
                )*
                assert_eq!(v.to_f32_lossy().to_bits(), (v as f32).to_bits());
                assert_eq!(v.to_f64_lossy().to_bits(), (v as f64).to_bits());
            }
        };
    }

    macro_rules! each_int_source {
        ($($s:ty)*) => {
            $( check_int_source!($s; i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize); )*
        };
    }

    macro_rules! each_float_source {
        ($($s:ty)*) => {
            $( check_float_source!($s; i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize); )*
        };
    }

    #[test]
    fn integer_conversions_equal_as_on_edge_values() {
        each_int_source!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);
    }

    #[test]
    fn float_conversions_equal_as_on_edge_values() {
        each_float_source!(f32 f64);
    }

    #[test]
    fn known_results_of_the_original_idioms() {
        assert_eq!((-1i32).wrap::<u64>(), 0xffff_ffff_ffff_ffff);
        assert_eq!(0x1_2345i32.trunc::<u16>(), 0x2345);
        assert_eq!(0x8000_0000u32.reinterpret::<i32>(), i32::MIN);
        assert_eq!(f32::NAN.trunc_sat::<i32>(), 0);
        assert_eq!(f32::INFINITY.trunc_sat::<i32>(), i32::MAX);
        assert_eq!((-1.5f32).trunc_sat::<u32>(), 0);
        assert_eq!((-1.5f64).trunc_sat::<i32>(), -1);
        assert_eq!(16_777_217i32.to_f32_lossy(), 16_777_216.0);
        assert_eq!(1e40f64.to_f32_lossy(), f32::INFINITY);
    }
}
