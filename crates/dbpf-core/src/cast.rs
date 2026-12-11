//! Named numeric conversions, the subset of the engine's `cast` helpers this crate uses. Each method body is a bare
//! `as`, so the result is bit for bit what `as` gives; the name says which of the `as` behaviours the call site
//! relies on, and this file is the only place that allows the cast lints (`clippy::cast_*`, `as_conversions`).
//!
//! | call | `as` behaviour kept | source / target |
//! |---|---|---|
//! | `x.trunc::<T>()` | keeps the low bits (wraps) | integer to integer, usually narrower |
//! | `x.wrap::<T>()` | sign- or zero-extends, then reinterprets | integer to integer, same width or wider |
//! | `x.to_f32_lossy()` | round to nearest even | integer to `f32` |

#![allow(clippy::as_conversions)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_possible_wrap)]
#![allow(clippy::cast_sign_loss)]
#![allow(clippy::cast_precision_loss)]
#![allow(clippy::cast_lossless)]

/// One `as` conversion from `Self` to `T`: the primitive pair table behind the named methods.
pub(crate) trait AsCast<T>: Copy {
    /// `self as T`.
    fn as_cast(self) -> T;
}

/// A primitive integer type (signed or unsigned, 8 to 128 bits, `isize`, `usize`).
pub(crate) trait IntPrim: Copy {}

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

impl_as_cast!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);

macro_rules! impl_to_f32 {
    ($($s:ident)*) => {
        $(
            impl AsCast<f32> for $s {
                #[inline(always)]
                fn as_cast(self) -> f32 {
                    self as f32
                }
            }
            impl IntPrim for $s {}
        )*
    };
}

impl_to_f32!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);

/// Integer to integer conversions with `as` semantics.
pub(crate) trait IntCast: IntPrim {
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
    /// extended (sign-extended when `Self` is signed, zero-extended otherwise).
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn wrap<T: IntPrim>(self) -> T
    where
        Self: AsCast<T>,
    {
        self.as_cast()
    }

    /// `self as f32`: rounds when the value has more than 24 significant bits.
    // The named conversions must compile to the bare `as`, so they are always inlined.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn to_f32_lossy(self) -> f32
    where
        Self: AsCast<f32>,
    {
        self.as_cast()
    }
}

impl<S: IntPrim> IntCast for S {}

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

    macro_rules! check_int_source {
        ($s:ty; $($t:ty)*) => {
            for &v in &int_edges!($s) {
                $(
                    assert_eq!(v.trunc::<$t>(), v as $t, "trunc {} -> {} of {}", stringify!($s), stringify!($t), v);
                    assert_eq!(v.wrap::<$t>(), v as $t);
                )*
                assert_eq!(v.to_f32_lossy().to_bits(), (v as f32).to_bits());
            }
        };
    }

    macro_rules! each_int_source {
        ($($s:ty)*) => {
            $( check_int_source!($s; i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize); )*
        };
    }

    /// Behaviour: every named conversion equals the bare `as` on the edge values of every integer pair.
    /// Why: the reader, the writer and `RefPack` must give the same bytes as the engine's copies, which use `as`.
    #[test]
    fn integer_conversions_equal_as_on_edge_values() {
        each_int_source!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);
    }

    #[test]
    fn known_results_of_the_original_idioms() {
        assert_eq!((-1i32).wrap::<u64>(), 0xffff_ffff_ffff_ffff);
        assert_eq!(0x1_2345i32.trunc::<u16>(), 0x2345);
        assert_eq!(16_777_217i32.to_f32_lossy(), 16_777_216.0);
    }
}
