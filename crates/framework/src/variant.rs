//! Dynamic typed value holding a u16 type id, a u32 element count, and the value or array pointer.
//! Scalar ids are 0..=17. Arrays set the 0x8000 flag on the element id, and 0x8000 alone is a raw `void` buffer. A string is not a scalar: it is the `RZChar` array 0x800E.
/// Type ids. Scalars: 1 Bool, 2 Uint8, 4 Uint16, 6 Uint32, 7 Sint32, 8 Uint64, 9 Sint64, 10 Float32, 11 Float64, 12 Char, 13 `RZUnicodeChar`, 14 `RZChar`, 15 `VoidPtr`, 16 Object, 17 `UintPtr`.
/// Array ids are the element id with 0x8000 set (0x8001..=0x8011 for the scalar elements), and 0x8000 alone is a raw void buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum VariantTypeId {
    None = 0,
    Bool = 1,
    Uint8 = 2,
    Sint8 = 3,
    Uint16 = 4,
    Sint16 = 5,
    Uint32 = 6,
    Sint32 = 7,
    Uint64 = 8,
    Sint64 = 9,
    Float32 = 10,
    Float64 = 11,
    Char = 12,
    RZUnicodeChar = 13,
    RZChar = 14,
    VoidPtr = 15,
    Object = 16,
    UintPtr = 17,
    /// `RefVoid`: raw byte buffer.
    Void = 0x8000,
    /// `RefChar`: what the original calls a string.
    String = 0x800E,
}

pub const ARRAY_FLAG: u16 = 0x8000;

/// Dynamic typed value matching the original VariantValue.
///
/// Scalars are stored inline; arrays store a Vec of the element type.
/// Type coercion: numeric types convert via integer widening (through i64)
/// or float conversion (through f64), matching ConvertTypes/ConvertToXInt64/ConvertToFloat64.
#[derive(Clone, Debug, Default)]
pub enum VariantValue {
    #[default]
    None,
    Bool(bool),
    Uint8(u8),
    Sint8(i8),
    Uint16(u16),
    Sint16(i16),
    Uint32(u32),
    Sint32(i32),
    Uint64(u64),
    Sint64(i64),
    Float32(f32),
    Float64(f64),
    /// `RZChar` array (0x800E), the original's string.
    String(String),
    /// `char` (12).
    Char(u8),
    /// `RZUnicodeChar` (13).
    WideChar(u16),
    /// `RZChar` (14).
    RZChar(u8),
    VoidPtr(usize),
    /// Type 16 holds an Object object. Building from one takes a reference to it, and `AsVoidPtr` returns that pointer. The `Rc` is the reference.
    Object(VariantUnknown),
    /// `unsigned long` (17).
    UintPtr(usize),

    ArrayBool(Vec<bool>),
    ArrayUint8(Vec<u8>),
    ArraySint8(Vec<i8>),
    ArrayUint16(Vec<u16>),
    ArraySint16(Vec<i16>),
    ArrayUint32(Vec<u32>),
    ArraySint32(Vec<i32>),
    ArrayUint64(Vec<u64>),
    ArraySint64(Vec<i64>),
    ArrayFloat32(Vec<f32>),
    ArrayFloat64(Vec<f64>),
    /// No original equivalent (a list of strings); numbered as the
    /// `Object` array 0x8010, whose `ConvertToString` reads the first
    /// element as a StringInterface.
    ArrayString(Vec<String>),
    ArrayChar(Vec<u8>),
    ArrayWideChar(Vec<u16>),
    ArrayVoidPtr(Vec<usize>),
}

/// The object a type-16 variant holds, kept as a counted reference.
/// Cloning it adds one more reference to the same object.
#[derive(Clone, Default)]
pub struct VariantUnknown(pub Option<std::rc::Rc<dyn crate::Object>>);

impl VariantUnknown {
    /// The object's address.
    pub fn addr(&self) -> usize {
        self.0.as_ref().map_or(0, |u| std::rc::Rc::as_ptr(u).cast::<()>() as usize)
    }
}

impl std::fmt::Debug for VariantUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Object@{:#x}", self.addr())
    }
}

impl VariantValue {
    /// Building from an Object gives type 16 with the object reference-counted (an `Rc` clone). Null keeps a null pointer, still of type 16.
    pub fn from_unknown(u: Option<std::rc::Rc<dyn crate::Object>>) -> Self {
        Self::Object(VariantUnknown(u))
    }

    /// Returns the stored Object pointer of a type-16 variant.
    pub fn as_unknown(&self) -> Option<std::rc::Rc<dyn crate::Object>> {
        match self {
            Self::Object(u) => u.0.clone(),
            _ => None,
        }
    }

    /// Type ID matching the original's type field.
    pub fn type_id(&self) -> u16 {
        match self {
            Self::None => 0,
            Self::Bool(_) => 1,
            Self::Uint8(_) => 2,
            Self::Sint8(_) => 3,
            Self::Uint16(_) => 4,
            Self::Sint16(_) => 5,
            Self::Uint32(_) => 6,
            Self::Sint32(_) => 7,
            Self::Uint64(_) => 8,
            Self::Sint64(_) => 9,
            Self::Float32(_) => 10,
            Self::Float64(_) => 11,
            Self::Char(_) => 12,
            Self::WideChar(_) => 13,
            Self::RZChar(_) => 14,
            Self::VoidPtr(_) => 15,
            Self::Object(_) => 16,
            Self::UintPtr(_) => 17,
            Self::ArrayBool(_) => ARRAY_FLAG | 1,
            Self::ArrayUint8(_) => ARRAY_FLAG | 2,
            Self::ArraySint8(_) => ARRAY_FLAG | 3,
            Self::ArrayUint16(_) => ARRAY_FLAG | 4,
            Self::ArraySint16(_) => ARRAY_FLAG | 5,
            Self::ArrayUint32(_) => ARRAY_FLAG | 6,
            Self::ArraySint32(_) => ARRAY_FLAG | 7,
            Self::ArrayUint64(_) => ARRAY_FLAG | 8,
            Self::ArraySint64(_) => ARRAY_FLAG | 9,
            Self::ArrayFloat32(_) => ARRAY_FLAG | 0xA,
            Self::ArrayFloat64(_) => ARRAY_FLAG | 0xB,
            Self::ArrayChar(_) => ARRAY_FLAG | 0xC,
            Self::ArrayWideChar(_) => ARRAY_FLAG | 0xD,
            Self::String(_) => ARRAY_FLAG | 0xE,
            Self::ArrayVoidPtr(_) => ARRAY_FLAG | 15,
            Self::ArrayString(_) => ARRAY_FLAG | 16,
        }
    }

    pub fn is_array(&self) -> bool {
        self.type_id() & ARRAY_FLAG != 0
    }

    /// Element count — 1 for scalars, vec len for arrays (a string counts
    /// its bytes, as `RefChar` stores them).
    // Arms with equal bodies bind different element types, so they cannot be merged.
    #[allow(clippy::match_same_arms)]
    pub fn count(&self) -> usize {
        match self {
            Self::None => 0,
            Self::String(v) => v.len(),
            Self::ArrayBool(v) => v.len(),
            Self::ArrayUint8(v) => v.len(),
            Self::ArraySint8(v) => v.len(),
            Self::ArrayUint16(v) => v.len(),
            Self::ArraySint16(v) => v.len(),
            Self::ArrayUint32(v) => v.len(),
            Self::ArraySint32(v) => v.len(),
            Self::ArrayUint64(v) => v.len(),
            Self::ArraySint64(v) => v.len(),
            Self::ArrayFloat32(v) => v.len(),
            Self::ArrayFloat64(v) => v.len(),
            Self::ArrayString(v) => v.len(),
            Self::ArrayChar(v) => v.len(),
            Self::ArrayWideChar(v) => v.len(),
            Self::ArrayVoidPtr(v) => v.len(),
            _ => 1,
        }
    }

    /// The integer each scalar type reads as. Char and `RZChar` sign-extend a byte, Bool and Uint8 zero-extend it. Floats truncate toward zero, and out-of-range values give `i64::MIN`.
    /// Everything else, `VoidPtr` and `UintPtr` included, yields the low 32 bits sign-extended. `None` for arrays.
    pub fn as_i64(&self) -> Option<i64> {
        Some(match self {
            Self::None => 0,
            Self::Bool(v) => i64::from(*v),
            Self::Uint8(v) => i64::from(*v),
            Self::Sint8(v) => i64::from(*v),
            Self::Char(v) | Self::RZChar(v) => i64::from((*v).cast_signed()),
            Self::Uint16(v) | Self::WideChar(v) => i64::from(*v),
            Self::Sint16(v) => i64::from(*v),
            Self::Uint32(v) => i64::from(*v),
            Self::Sint32(v) => i64::from(*v),
            Self::Uint64(v) => (*v).cast_signed(),
            Self::Sint64(v) => *v,
            Self::Float32(v) => cvtt_i64(f64::from(*v)),
            Self::Float64(v) => cvtt_i64(*v),
            Self::VoidPtr(v) | Self::UintPtr(v) => i64::from(((*v).trunc::<u32>()).cast_signed()),
            Self::Object(u) => i64::from((u.addr().trunc::<u32>()).cast_signed()),
            _ => return None,
        })
    }

    /// The float each scalar type reads as. Char and `RZChar` read as signed bytes, `RZUnicodeChar` as u16. None, `VoidPtr` and `UintPtr` give 0.0. `None` for arrays.
    pub fn as_f64(&self) -> Option<f64> {
        Some(match self {
            Self::Bool(v) => {
                if *v {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Uint8(v) => f64::from(*v),
            Self::Sint8(v) => f64::from(*v),
            Self::Uint16(v) | Self::WideChar(v) => f64::from(*v),
            Self::Sint16(v) => f64::from(*v),
            Self::Uint32(v) => f64::from(*v),
            Self::Sint32(v) => f64::from(*v),
            Self::Uint64(v) => (*v).to_f64_lossy(),
            Self::Sint64(v) => (*v).to_f64_lossy(),
            Self::Float32(v) => f64::from(*v),
            Self::Float64(v) => *v,
            Self::Char(v) | Self::RZChar(v) => f64::from((*v).cast_signed()),
            Self::None | Self::VoidPtr(_) | Self::UintPtr(_) | Self::Object(_) => 0.0,
            _ => return None,
        })
    }

    /// Converts this value to a scalar target type, returning `None` where conversion fails.
    /// When source and target are both in 1..=14, the value goes through `as_f64` (float targets) or `as_i64` and is truncated to the target's width.
    /// Any other source (None, `VoidPtr`, `UintPtr`, arrays, strings) or target goes through text: [`get_string`], then [`convert_from_string`].
    pub fn convert_types(&self, target: VariantTypeId) -> Option<VariantValue> {
        let t = target as u16;
        if (1..=14).contains(&self.type_id()) && (1..=14).contains(&t) {
            use VariantTypeId as T;
            if matches!(target, T::Float32 | T::Float64) {
                let f = self.as_f64()?;
                return Some(if target == T::Float64 { Self::Float64(f) } else { Self::Float32(f.to_f32_lossy()) });
            }
            let x = self.as_i64()?;
            return Some(match target {
                T::Bool => Self::Bool(x != 0),
                T::Uint8 => Self::Uint8(x.trunc::<u8>()),
                T::Sint8 => Self::Sint8(x.trunc::<i8>()),
                T::Char => Self::Char(x.trunc::<u8>()),
                T::RZChar => Self::RZChar(x.trunc::<u8>()),
                T::Uint16 => Self::Uint16(x.trunc::<u16>()),
                T::Sint16 => Self::Sint16(x.trunc::<i16>()),
                T::RZUnicodeChar => Self::WideChar(x.trunc::<u16>()),
                T::Uint32 => Self::Uint32(x.trunc::<u32>()),
                T::Sint32 => Self::Sint32(x.trunc::<i32>()),
                T::Uint64 => Self::Uint64(x.cast_unsigned()),
                T::Sint64 => Self::Sint64(x),
                _ => unreachable!(),
            });
        }
        convert_from_string(&self.get_string(), target)
    }

    // Typed getters: `GetValX` returns the value when the type already is X,
    // otherwise ConvertTypes into a temporary of type X (e.g. GetValBool
    // L547, GetValFloat64 L1109).

    pub fn get_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Bool)? {
                Self::Bool(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_u8(&self) -> Option<u8> {
        match self {
            Self::Uint8(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Uint8)? {
                Self::Uint8(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_i8(&self) -> Option<i8> {
        match self {
            Self::Sint8(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Sint8)? {
                Self::Sint8(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_u16(&self) -> Option<u16> {
        match self {
            Self::Uint16(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Uint16)? {
                Self::Uint16(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_i16(&self) -> Option<i16> {
        match self {
            Self::Sint16(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Sint16)? {
                Self::Sint16(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_u32(&self) -> Option<u32> {
        match self {
            Self::Uint32(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Uint32)? {
                Self::Uint32(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_i32(&self) -> Option<i32> {
        match self {
            Self::Sint32(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Sint32)? {
                Self::Sint32(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_u64(&self) -> Option<u64> {
        match self {
            Self::Uint64(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Uint64)? {
                Self::Uint64(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_i64(&self) -> Option<i64> {
        match self {
            Self::Sint64(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Sint64)? {
                Self::Sint64(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_f32(&self) -> Option<f32> {
        match self {
            Self::Float32(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Float32)? {
                Self::Float32(v) => Some(v),
                _ => None,
            },
        }
    }

    pub fn get_f64(&self) -> Option<f64> {
        match self {
            Self::Float64(v) => Some(*v),
            _ => match self.convert_types(VariantTypeId::Float64)? {
                Self::Float64(v) => Some(v),
                _ => None,
            },
        }
    }

    /// Writes the text into the out string and returns a flag. The flag is true only for the `RZChar` array. Every other type gets its string form and returns false, even though the string is filled.
    pub fn get_val_string(&self) -> (bool, String) {
        (matches!(self, Self::String(_)), self.get_string())
    }

    /// Asks the held Object object for the interface `T`. Only type 16 with a non-null pointer forwards the query. Other types, or null, give `None`.
    pub fn get_val_unknown<T: crate::object::InterfaceId + ?Sized>(&self) -> Option<std::rc::Rc<T>> {
        match self {
            Self::Object(VariantUnknown(Some(u))) => crate::object::role::<T, _>(u),
            _ => None,
        }
    }

    /// The text produced for any type. Floats format through [`ftoa_english`] with a 64-byte buffer and precision 24, regardless of its flag. The text is taken up to the first NUL byte.
    // Each arm keeps its own comment about the original's per-type behaviour.
    #[allow(clippy::match_same_arms)]
    pub fn get_string(&self) -> String {
        fn bytes(b: &[u8]) -> String {
            String::from_utf8_lossy(b).into_owned()
        }
        // Numeric arrays format their first element. An empty one gives "0".
        fn first<T: ToString>(v: &[T]) -> String {
            v.first().map_or_else(|| "0".into(), T::to_string)
        }
        match self {
            // case 0: erase.
            Self::None => String::new(),
            // Bool scalar: "1" when true, "0" when false.
            Self::Bool(v) => if *v { "1" } else { "0" }.into(),
            Self::Uint8(v) => v.to_string(),
            Self::Sint8(v) => v.to_string(),
            Self::Uint16(v) => v.to_string(),
            Self::Sint16(v) => v.to_string(),
            Self::Uint32(v) => v.to_string(),
            Self::Sint32(v) => v.to_string(),
            Self::Uint64(v) => v.to_string(),
            Self::Sint64(v) => v.to_string(),
            Self::Float32(v) => ftoa(f64::from(*v)),
            Self::Float64(v) => ftoa(*v),
            // cases 12 / 14: one-character string.
            Self::Char(v) | Self::RZChar(v) => bytes(&[*v]),
            // case 13: the char if <= 255, else "?" (`0x3F02`).
            Self::WideChar(v) => {
                if *v <= 255 {
                    bytes(&[(*v).trunc::<u8>()])
                } else {
                    "?".into()
                }
            }
            // case 15: Sprintf("0x%016x", ptr). `%x` reads a 32-bit int, so
            // on x86_64 only the low dword of the pointer is printed.
            Self::VoidPtr(v) => format!("0x{:016x}", (*v).trunc::<u32>()),
            // Type 16 takes its text from the object's string interface when it has one. Otherwise, or when null, it formats the pointer as `0x` followed by 16 hex digits.
            Self::Object(u) => u.string().unwrap_or_else(|| format!("0x{:016x}", u.addr().trunc::<u32>())),
            // Type 17 (UintPtr) has no text, so the string is emptied.
            Self::UintPtr(_) => String::new(),

            // Arrays dispatch on their element type. Bool arrays (0x8001) give "1" if the first element is set, otherwise "0", and "0" when empty.
            Self::ArrayBool(v) => if v.first() == Some(&true) { "1" } else { "0" }.into(),
            Self::ArrayUint8(v) => first(v),
            Self::ArraySint8(v) => first(v),
            Self::ArrayUint16(v) => first(v),
            Self::ArraySint16(v) => first(v),
            Self::ArrayUint32(v) => first(v),
            Self::ArraySint32(v) => first(v),
            Self::ArrayUint64(v) => first(v),
            Self::ArraySint64(v) => first(v),
            Self::ArrayFloat32(v) => v.first().map_or_else(|| "0".into(), |x| ftoa(f64::from(*x))),
            Self::ArrayFloat64(v) => v.first().map_or_else(|| "0".into(), |x| ftoa(*x)),
            // Char and RZChar arrays (0x800C, 0x800E) are read as bytes.
            Self::ArrayChar(v) => bytes(v),
            Self::String(v) => v.clone(),
            // 0x800D: WideStringToString.
            Self::ArrayWideChar(v) => String::from_utf16_lossy(v),
            // Void pointer arrays (0x800F) give an empty string.
            Self::ArrayVoidPtr(_) => String::new(),
            // String arrays (0x8010) give the first element. With no elements, they give `0x` followed by 16 zeros, as for a null array pointer.
            Self::ArrayString(v) => v.first().cloned().unwrap_or_else(|| format!("0x{:016x}", 0)),
        }
    }
}

use crate::xglobal::{atoi64, atou64_hex, ftoa_english, parse_float_english};

/// `FtoaEnglishA(v, l120, 64, 24)` as `ConvertToString` calls it.
fn ftoa(v: f64) -> String {
    ftoa_english(v, 64, 24).1
}

use crate::x86::cvttsd2si64 as cvtt_i64;

use crate::cast::*;
use crate::x86::cvttsd2si as cvtt_i32;

/// Double to u64 conversion: values at or above 2^63 are converted after subtracting 2^63, then the top bit is set again with XOR.
fn cvtt_u64(f: f64) -> u64 {
    const TWO63: f64 = 9.223_372_036_854_776e18;
    if f >= TWO63 { (cvtt_i64(f - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 } else { cvtt_i64(f).cast_unsigned() }
}

/// What the text was parsed as by [`convert_from_string`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Parsed {
    /// Kind 2 (%r13): "t"/"true"/"f"/"false", "0x" hex, unsigned decimal.
    Unsigned(u64),
    /// Kind 1 (%r12): decimal with a '-' in the mantissa.
    Signed(i64),
    /// Kind 3 (%xmm0): has '.' or an exponent.
    Float(f64),
}

/// The classification step of [`convert_from_string`], run before the value is built.
fn parse_variant_text(s: &[u8]) -> Parsed {
    // Case-sensitive check that the text starts with the literal.
    match s {
        b"t" | b"true" => return Parsed::Unsigned(1),
        b"f" | b"false" => return Parsed::Unsigned(0),
        _ => {}
    }
    // len >= 3, s[2] is a hex digit (__runetype & 0x1_0000, `testb $1,
    // 0x3e(..)`) and the text starts with "0x".
    if s.len() >= 3 && s[2].is_ascii_hexdigit() && s.starts_with(b"0x") {
        return Parsed::Unsigned(atou64_hex(s));
    }
    // Scan tracking '.', '-' and 'e'/'E'. It stops at a repeated '.' or '-' within the same part, or at an 'e' that is repeated or has no digit before it.
    let (mut digit, mut exp, mut dot_m, mut dot_e, mut neg_m, mut neg_e) = (false, false, false, false, false, false);
    for &c in s {
        if c.is_ascii_digit() {
            digit = true;
        }
        if c == b'.' {
            let seen = if exp { &mut dot_e } else { &mut dot_m };
            if *seen {
                break;
            }
            *seen = true;
        }
        if c == b'-' {
            let seen = if exp { &mut neg_e } else { &mut neg_m };
            if *seen {
                break;
            }
            *seen = true;
        }
        if c == b'e' || c == b'E' {
            if exp || !digit {
                break;
            }
            exp = true;
        }
    }
    let _ = (dot_e, neg_e);
    if !(exp || dot_m) {
        let v = atoi64(s);
        return if neg_m { Parsed::Signed(v) } else { Parsed::Unsigned(v.cast_unsigned()) };
    }
    Parsed::Float(parse_float_english(s))
}

/// Parses text into a scalar target type. Returns `None` when the target is None or `UintPtr`.
/// `VoidPtr` stores the raw text parsed as hexadecimal and returns `Some`. Object and array targets are not modeled.
pub fn convert_from_string(text: &str, target: VariantTypeId) -> Option<VariantValue> {
    use VariantTypeId as T;
    use VariantValue as V;
    let p = parse_variant_text(text.as_bytes());
    // The integer the three kinds give, for the integer targets that read a
    // 32-bit `cvttsd2si` of a float.
    let int32 = |p: Parsed| match p {
        Parsed::Unsigned(u) => u.cast_signed(),
        Parsed::Signed(i) => i,
        Parsed::Float(f) => i64::from(cvtt_i32(f)),
    };
    let bits = |p: Parsed| match p {
        Parsed::Unsigned(u) => u,
        Parsed::Signed(i) => i.cast_unsigned(),
        Parsed::Float(_) => unreachable!(),
    };
    Some(match target {
        // Bool: true when the parsed value is non-zero. Floats compare against zero.
        T::Bool => V::Bool(match p {
            Parsed::Float(f) => f != 0.0,
            _ => bits(p) != 0,
        }),
        T::Uint8 => V::Uint8(int32(p).trunc::<u8>()),
        T::Sint8 => V::Sint8(int32(p).trunc::<i8>()),
        T::Uint16 => V::Uint16(int32(p).trunc::<u16>()),
        T::Sint16 => V::Sint16(int32(p).trunc::<i16>()),
        // Floats are converted with the 64-bit truncating conversion.
        T::Uint32 => V::Uint32(match p {
            Parsed::Float(f) => cvtt_i64(f).trunc::<u32>(),
            _ => bits(p).trunc::<u32>(),
        }),
        T::Sint32 => V::Sint32(int32(p).trunc::<i32>()),
        T::Uint64 => V::Uint64(match p {
            Parsed::Float(f) => cvtt_u64(f),
            _ => bits(p),
        }),
        T::Sint64 => V::Sint64(match p {
            Parsed::Float(f) => cvtt_i64(f),
            _ => bits(p).cast_signed(),
        }),
        T::Float32 => V::Float32(match p {
            Parsed::Unsigned(u) => u.to_f32_lossy(),
            Parsed::Signed(i) => i.to_f32_lossy(),
            Parsed::Float(f) => f.to_f32_lossy(),
        }),
        T::Float64 => V::Float64(match p {
            Parsed::Unsigned(u) => u.to_f64_lossy(),
            Parsed::Signed(i) => i.to_f64_lossy(),
            Parsed::Float(f) => f,
        }),
        // Char is set to 0.
        T::Char => V::Char(0),
        T::RZUnicodeChar => V::WideChar(0),
        T::RZChar => V::RZChar(0),
        // The raw text, not the parsed number, goes through the hex parser.
        T::VoidPtr => V::VoidPtr(crate::xglobal::atou64_hex(text.as_bytes()).wrap::<usize>()),
        _ => return None,
    })
}

impl PartialEq for VariantValue {
    // Arms with equal bodies bind different element types, so they cannot be merged.
    #[allow(clippy::match_same_arms)]
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Uint8(a), Self::Uint8(b)) => a == b,
            (Self::Sint8(a), Self::Sint8(b)) => a == b,
            (Self::Uint16(a), Self::Uint16(b)) => a == b,
            (Self::Sint16(a), Self::Sint16(b)) => a == b,
            (Self::Uint32(a), Self::Uint32(b)) => a == b,
            (Self::Sint32(a), Self::Sint32(b)) => a == b,
            (Self::Uint64(a), Self::Uint64(b)) => a == b,
            (Self::Sint64(a), Self::Sint64(b)) => a == b,
            (Self::Float32(a), Self::Float32(b)) => a.to_bits() == b.to_bits(),
            (Self::Float64(a), Self::Float64(b)) => a.to_bits() == b.to_bits(),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Char(a), Self::Char(b)) => a == b,
            (Self::WideChar(a), Self::WideChar(b)) => a == b,
            (Self::RZChar(a), Self::RZChar(b)) => a == b,
            (Self::VoidPtr(a), Self::VoidPtr(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a.addr() == b.addr(),
            (Self::UintPtr(a), Self::UintPtr(b)) => a == b,
            (Self::ArrayBool(a), Self::ArrayBool(b)) => a == b,
            (Self::ArrayUint8(a), Self::ArrayUint8(b)) => a == b,
            (Self::ArraySint8(a), Self::ArraySint8(b)) => a == b,
            (Self::ArrayUint16(a), Self::ArrayUint16(b)) => a == b,
            (Self::ArraySint16(a), Self::ArraySint16(b)) => a == b,
            (Self::ArrayUint32(a), Self::ArrayUint32(b)) => a == b,
            (Self::ArraySint32(a), Self::ArraySint32(b)) => a == b,
            (Self::ArrayUint64(a), Self::ArrayUint64(b)) => a == b,
            (Self::ArraySint64(a), Self::ArraySint64(b)) => a == b,
            (Self::ArrayFloat32(a), Self::ArrayFloat32(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            (Self::ArrayFloat64(a), Self::ArrayFloat64(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            (Self::ArrayString(a), Self::ArrayString(b)) => a == b,
            (Self::ArrayChar(a), Self::ArrayChar(b)) => a == b,
            (Self::ArrayWideChar(a), Self::ArrayWideChar(b)) => a == b,
            (Self::ArrayVoidPtr(a), Self::ArrayVoidPtr(b)) => a == b,
            _ => false,
        }
    }
}

// From impls matching the original constructors
impl From<bool> for VariantValue {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}
impl From<u8> for VariantValue {
    fn from(v: u8) -> Self {
        Self::Uint8(v)
    }
}
impl From<i8> for VariantValue {
    fn from(v: i8) -> Self {
        Self::Sint8(v)
    }
}
impl From<u16> for VariantValue {
    fn from(v: u16) -> Self {
        Self::Uint16(v)
    }
}
impl From<i16> for VariantValue {
    fn from(v: i16) -> Self {
        Self::Sint16(v)
    }
}
impl From<u32> for VariantValue {
    fn from(v: u32) -> Self {
        Self::Uint32(v)
    }
}
impl From<i32> for VariantValue {
    fn from(v: i32) -> Self {
        Self::Sint32(v)
    }
}
impl From<u64> for VariantValue {
    fn from(v: u64) -> Self {
        Self::Uint64(v)
    }
}
impl From<i64> for VariantValue {
    fn from(v: i64) -> Self {
        Self::Sint64(v)
    }
}
impl From<f32> for VariantValue {
    fn from(v: f32) -> Self {
        Self::Float32(v)
    }
}
impl From<f64> for VariantValue {
    fn from(v: f64) -> Self {
        Self::Float64(v)
    }
}
impl From<String> for VariantValue {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}
impl From<&str> for VariantValue {
    fn from(v: &str) -> Self {
        Self::String(v.to_owned())
    }
}

use crate::Object;
use crate::string::EngineString;
use std::ffi::{c_char, c_void};
use std::rc::Rc;

/// Declares the typed array reader and writer pairs of [`VariantInterface`] for one element type each:
/// the reader copies the array out through the `ref_*` getter, the writer replaces it through the
/// `ref_*_2` setter.
macro_rules! typed_array_access {
    ($($ty:ty: $get:ident, $set:ident, $raw:ident, $raw_set:ident;)*) => { $(
        #[doc = concat!("The variant's array as `", stringify!($ty), "` values (`get_count()` of them); empty when the variant holds no array.")]
        fn $get(&self) -> Vec<$ty> {
            read_array(self, self.$raw().cast_const())
        }

        #[doc = concat!("Makes the variant a `", stringify!($ty), "` array holding a copy of `values`.")]
        fn $set(&self, values: &[$ty]) {
            self.$raw_set(values.as_ptr(), array_len(values));
        }
    )* };
}

/// Interface ID: `0x60fd4d2b` (1627213099).
pub const IID_IGZ_VARIANT: u32 = 0x60fd4d2b;
/// Port implementer: `crate::variant::VariantValue` (VariantValue; cSCProperty in the game).
#[av_derive::fakeable]
pub trait VariantInterface: Object {
    fn get_type(&self) -> u32;
    fn get_count(&self) -> u32;
    fn erase(&self) -> bool;
    fn copy_from(&self, variant: &dyn VariantInterface) -> bool;
    fn create_copy(&self, out_variant: &mut Option<Rc<dyn VariantInterface>>) -> bool;
    fn can_get_val(&self, get_val: u32) -> bool;
    fn get_val_bool(&self, out_val_bool: &mut bool) -> u32;
    fn get_val_bool_2(&self) -> bool;
    fn set_val_bool(&self, val_bool: bool) -> u32;
    fn get_val_uint8(&self, out_val_uint8: &mut u8) -> u32;
    fn get_val_uint8_2(&self) -> u8;
    fn set_val_uint8(&self, val_uint8: u8) -> u32;
    fn get_val_sint8(&self, out_val_sint8: &mut i8) -> u32;
    fn get_val_sint8_2(&self) -> i8;
    fn set_val_sint8(&self, val_sint8: i8) -> u32;
    fn get_val_uint16(&self, out_val_uint16: &mut u16) -> u32;
    fn get_val_uint16_2(&self) -> u16;
    fn set_val_uint16(&self, val_uint16: u16) -> u32;
    fn get_val_sint16(&self, out_val_sint16: &mut i16) -> u32;
    fn get_val_sint16_2(&self) -> i16;
    fn set_val_sint16(&self, val_sint16: i16) -> u32;
    fn get_val_uint32(&self, out_val_uint32: &mut u32) -> u32;
    fn get_val_uint32_2(&self) -> u32;
    fn set_val_uint32(&self, val_uint32: u32) -> u32;
    fn get_val_sint32(&self, out_val_sint32: &mut i32) -> u32;
    fn get_val_sint32_2(&self) -> i32;
    fn set_val_sint32(&self, val_sint32: i32) -> u32;
    fn get_val_uint64(&self, out_val_uint64: &mut u64) -> u32;
    fn get_val_uint64_2(&self) -> u64;
    fn set_val_uint64(&self, val_uint64: u64) -> u32;
    fn get_val_sint64(&self, out_val_sint64: &mut i64) -> u32;
    fn get_val_sint64_2(&self) -> i64;
    fn set_val_sint64(&self, val_sint64: i64) -> u32;
    fn get_val_uint_ptr(&self, out_val_uint_ptr: &mut usize) -> u32;
    fn get_val_uint_ptr_2(&self) -> usize;
    fn set_val_uint_ptr(&self, val_uint_ptr: usize) -> u32;
    fn get_val_float32(&self, out_val_float32: &mut f32) -> u32;
    fn get_val_float32_2(&self) -> f32;
    fn set_val_float32(&self, val_float32: f32);
    fn get_val_float64(&self, out_val_float64: &mut f64) -> u32;
    fn get_val_float64_2(&self) -> f64;
    fn set_val_float64(&self, val_float64: f64);
    fn get_val_char(&self, out_val_char: &mut i8) -> u32;
    fn get_val_char_2(&self) -> i8;
    fn set_val_char(&self, val_char: i8) -> u32;
    fn get_val_rz_unicode_char(&self, out_val_rz_unicode_char: &mut u16) -> u32;
    fn get_val_rz_unicode_char_2(&self) -> u16;
    fn set_val_rz_unicode_char(&self, val_rz_unicode_char: u16) -> u32;
    fn get_val_rz_char(&self, out_val_rz_char: &mut i8) -> u32;
    fn get_val_rz_char_2(&self) -> i8;
    fn set_val_rz_char(&self, val_rz_char: i8) -> u32;
    fn get_val_void_ptr(&self, out_ptr: &mut *mut c_void) -> bool;
    fn get_val_void_ptr_2(&self) -> *mut c_void;
    fn set_val_void_ptr(&self, value: *mut c_void) -> u32;
    fn create_val_string(&self, out_string: &mut Option<EngineString>) -> bool;
    /// Copies the value into `out_string`; the flag returned by `get_val_string_flag` is dropped here.
    fn get_val_string(&self, out_string: &mut EngineString);
    /// Returns true when the `RZChar` array was copied as is, and false when it was converted with `ConvertToString`.
    /// The default implementation fills the output via `get_val_string` and derives the flag from the type code (0x800e is the `RZChar` array; a type-16 string object is not distinguished from it). This implementation returns the real flag.
    fn get_val_string_flag(&self, out_string: &mut EngineString) -> bool {
        self.get_val_string(out_string);
        self.get_type() == 0x800e
    }
    fn set_val_string(&self, string: &EngineString);
    fn get_val_void(&self, out_buf: *mut c_void, out_val_void: &mut u32) -> bool;
    fn set_val_void(&self, value: *const c_void, val_void: u32);
    fn get_val_unknown(&self, value: u32, out_unknown: &mut Option<Rc<dyn Object>>) -> bool;
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>>;
    /// Vtable slot 64: sets the value from an optional unknown-interface reference and returns a `u32`.
    fn set_val_unknown(&self, unknown: Option<&Rc<dyn Object>>) -> u32;
    /// Vtable slot 65: returns a mutable `bool` pointer to the stored value.
    fn as_bool(&self) -> *mut bool;
    /// Vtable slot 66: const accessor returning the stored value as a `bool`.
    fn as_bool_2(&self) -> bool;
    /// Vtable slot 67: returns a mutable `u8` pointer to the stored value.
    fn as_uint8(&self) -> *mut u8;
    /// Vtable slot 68: const accessor returning the stored value as a `u8`.
    fn as_uint8_2(&self) -> u8;
    /// Vtable slot 69: returns a mutable `i8` pointer to the stored value.
    fn as_sint8(&self) -> *mut i8;
    /// Vtable slot 70: const accessor returning the stored value as an `i8`.
    fn as_sint8_2(&self) -> i8;
    /// Vtable slot 71: returns a mutable `u16` pointer to the stored value.
    fn as_uint16(&self) -> *mut u16;
    /// Vtable slot 72: const accessor returning the stored value as a `u16`.
    fn as_uint16_2(&self) -> u16;
    /// Vtable slot 73: returns a mutable `i16` pointer to the stored value.
    fn as_sint16(&self) -> *mut i16;
    /// Vtable slot 74: const accessor returning the stored value as an `i16`.
    fn as_sint16_2(&self) -> i16;
    /// Vtable slot 75: returns a mutable `u32` pointer to the stored value.
    fn as_uint32(&self) -> *mut u32;
    /// Vtable slot 76: const accessor returning the stored value as a `u32`.
    fn as_uint32_2(&self) -> u32;
    /// Vtable slot 77: returns a mutable `i32` pointer to the stored value.
    fn as_sint32(&self) -> *mut i32;
    /// Vtable slot 78: const accessor returning the stored value as an `i32`.
    fn as_sint32_2(&self) -> i32;
    /// Vtable slot 79: returns a mutable `u64` pointer to the stored value.
    fn as_uint64(&self) -> *mut u64;
    /// Vtable slot 80: const accessor returning the stored value as a `u64`.
    fn as_uint64_2(&self) -> u64;
    /// Vtable slot 81: returns a mutable `i64` pointer to the stored value.
    fn as_sint64(&self) -> *mut i64;
    /// Vtable slot 82: const accessor returning the stored value as an `i64`.
    fn as_sint64_2(&self) -> i64;
    /// Vtable slot 83: returns a mutable `usize` pointer to the stored value.
    fn as_uint_ptr(&self) -> *mut usize;
    /// Vtable slot 84: const accessor returning the stored value as a `usize`.
    fn as_uint_ptr_2(&self) -> usize;
    /// Vtable slot 85: returns a mutable `f32` pointer to the stored value.
    fn as_float32(&self) -> *mut f32;
    /// Vtable slot 86: const accessor returning the stored value as an `f32`.
    fn as_float32_2(&self) -> f32;
    /// Vtable slot 87: returns a mutable `f64` pointer to the stored value.
    fn as_float64(&self) -> *mut f64;
    /// Vtable slot 88: const accessor returning the stored value as an `f64`.
    fn as_float64_2(&self) -> f64;
    /// Vtable slot 89: returns a mutable `i8` pointer to the stored value as a char.
    fn as_char(&self) -> *mut c_char;
    /// Vtable slot 90: const accessor returning the stored value as a char (`i8`).
    fn as_char_2(&self) -> i8;
    /// Vtable slot 91: returns a mutable `u16` pointer to the stored Unicode character.
    fn as_rz_unicode_char(&self) -> *mut u16;
    /// Vtable slot 92: const accessor returning the stored value as a Unicode character (`u16`).
    fn as_rz_unicode_char_2(&self) -> u16;
    /// Vtable slot 93: returns a mutable `i8` pointer to the stored character.
    fn as_rz_char(&self) -> *mut c_char;
    /// Vtable slot 94: const accessor returning the stored value as an character (`i8`).
    fn as_rz_char_2(&self) -> i8;
    /// Vtable slot 95: returns a mutable raw void pointer to the stored value.
    fn as_void_ptr(&self) -> *mut c_void;
    /// Vtable slot 96: const accessor returning the stored value as a raw void pointer.
    fn as_void_ptr_2(&self) -> *mut c_void;
    /// Vtable slot 97: const accessor returning a mutable `bool` pointer to the stored value.
    fn ref_bool(&self) -> *mut bool;
    /// Vtable slot 98: sets the referenced value from a `bool` const pointer and a `u32` second argument.
    fn ref_bool_2(&self, values: *const bool, count: u32);
    /// Vtable slot 99: const accessor returning a mutable `u8` pointer to the stored value.
    fn ref_uint8(&self) -> *mut u8;
    /// Vtable slot 100: sets the referenced value from a `u8` const pointer and a `u32` second argument.
    fn ref_uint8_2(&self, values: *const u8, count: u32);
    /// Vtable slot 101: const accessor returning a mutable `i8` pointer to the stored value.
    fn ref_sint8(&self) -> *mut i8;
    /// Vtable slot 102: sets the referenced value from an `i8` const pointer and a `u32` second argument.
    fn ref_sint8_2(&self, values: *const i8, count: u32);
    /// Vtable slot 103: const accessor returning a mutable `u16` pointer to the stored value.
    fn ref_uint16(&self) -> *mut u16;
    fn ref_uint16_2(&self, values: *const u16, count: u32);
    fn ref_sint16(&self) -> *mut i16;
    fn ref_sint16_2(&self, values: *const i16, count: u32);
    fn ref_uint32(&self) -> *mut u32;
    fn ref_uint32_2(&self, values: *const u32, count: u32);
    fn ref_sint32(&self) -> *mut i32;
    fn ref_sint32_2(&self, values: *const i32, count: u32);
    fn ref_uint64(&self) -> *mut u64;
    fn ref_uint64_2(&self, values: *const u64, count: u32);
    fn ref_uint_ptr(&self) -> *mut usize;
    fn ref_uint_ptr_2(&self, values: *const usize, count: u32);
    fn ref_sint64(&self) -> *mut i64;
    fn ref_sint64_2(&self, values: *const i64, count: u32);
    fn ref_float32(&self) -> *mut f32;
    fn ref_float32_2(&self, values: *const f32, count: u32);
    fn ref_float64(&self) -> *mut f64;
    fn ref_float64_2(&self, values: *const f64, count: u32);
    fn ref_char(&self) -> *mut c_char;
    fn ref_char_2(&self, values: *const c_char, count: u32);
    fn ref_rz_unicode_char(&self) -> *mut u16;
    fn ref_rz_unicode_char_2(&self, values: *const u16, count: u32);
    fn ref_rz_char(&self) -> *mut c_char;
    fn ref_rz_char_2(&self, values: *const c_char, count: u32);
    fn ref_void_ptr(&self) -> *mut c_void;
    fn ref_void_ptr_2(&self, out_ptr: *mut *const c_void, count: u32);
    fn ref_void(&self) -> *mut c_void;
    fn ref_void_2(&self, out_buf: *mut c_void, count: u32);
    fn ref_igz_unknown(&self) -> *mut c_void;
    fn ref_igz_unknown_2(&self, value: u32, out_unknown: &mut Option<Rc<dyn Object>>) -> bool;
    fn ref_igz_unknown_3(&self, unknown: Option<&Rc<dyn Object>>) -> u32;
    // slot 134 cSCProperty::~cSCProperty(): Drop
    // slot 135 cSCProperty::~cSCProperty(): Drop

    /// The size in bytes of the buffer the `ref_*` getters point into for an array variant, when
    /// the implementation knows it: the typed array readers never read past it. `None` trusts
    /// `get_count()` alone.
    fn array_buffer_bytes(&self) -> Option<usize> {
        None
    }

    /// The variant's array as `bool` values (`get_count()` of them, any non-zero byte is true);
    /// empty when the variant holds no array.
    fn bool_values(&self) -> Vec<bool> {
        let bytes = read_array(self, self.ref_bool().cast_const().cast::<u8>());
        bytes.into_iter().map(|b| b != 0).collect()
    }

    /// Whether the variant's `u32` array (the values [`Self::uint32_values`] would copy out) holds
    /// `value`, read in place without copying the array.
    fn uint32_values_contain(&self, value: u32) -> bool {
        with_array(self, self.ref_uint32().cast_const(), |values| values.contains(&value))
    }

    /// Makes the variant a `bool` array holding a copy of `values`.
    fn set_bool_values(&self, values: &[bool]) {
        self.ref_bool_2(values.as_ptr(), array_len(values));
    }

    typed_array_access! {
        u8: uint8_values, set_uint8_values, ref_uint8, ref_uint8_2;
        i8: sint8_values, set_sint8_values, ref_sint8, ref_sint8_2;
        u16: uint16_values, set_uint16_values, ref_uint16, ref_uint16_2;
        i16: sint16_values, set_sint16_values, ref_sint16, ref_sint16_2;
        u32: uint32_values, set_uint32_values, ref_uint32, ref_uint32_2;
        i32: sint32_values, set_sint32_values, ref_sint32, ref_sint32_2;
        u64: uint64_values, set_uint64_values, ref_uint64, ref_uint64_2;
        i64: sint64_values, set_sint64_values, ref_sint64, ref_sint64_2;
        f32: float32_values, set_float32_values, ref_float32, ref_float32_2;
        f64: float64_values, set_float64_values, ref_float64, ref_float64_2;
        usize: uint_ptr_values, set_uint_ptr_values, ref_uint_ptr, ref_uint_ptr_2;
    }
}
crate::interface_id!(dyn VariantInterface = IID_IGZ_VARIANT);

/// The array type flag of a variant's type tag.
const VARIANT_ARRAY_FLAG: u32 = 0x8000;

/// Copies the array a `ref_*` getter of `variant` points at: `get_count()` elements of `T`, never
/// more than [`VariantInterface::array_buffer_bytes`] holds. A scalar variant, a null pointer or a zero
/// count gives an empty vector.
fn read_array<V: VariantInterface + ?Sized, T: Copy>(variant: &V, ptr: *const T) -> Vec<T> {
    with_array(variant, ptr, <[T]>::to_vec)
}

/// Runs `f` on the array a `ref_*` getter of `variant` points at, in place: `get_count()` elements
/// of `T`, never more than [`VariantInterface::array_buffer_bytes`] holds. A scalar variant, a null
/// pointer or a zero count gives an empty slice.
fn with_array<V: VariantInterface + ?Sized, T: Copy, R>(variant: &V, ptr: *const T, f: impl FnOnce(&[T]) -> R) -> R {
    let mut count = variant.get_count() as usize;
    if variant.get_type() & VARIANT_ARRAY_FLAG == 0 || ptr.is_null() || count == 0 {
        return f(&[]);
    }
    if let Some(bytes) = variant.array_buffer_bytes() {
        count = count.min(bytes / size_of::<T>());
    }
    // SAFETY: for an array variant the `ref_*` getters point at its element buffer, aligned for
    // every element type, which holds at least `count` elements of `T` (bounded above by the
    // buffer size when the implementation reports it). `f` only reads the slice and the borrow
    // ends when it returns, before the variant can be touched again.
    f(unsafe { std::slice::from_raw_parts(ptr, count) })
}

/// The element count of a slice handed to a `ref_*_2` setter.
fn array_len<T>(values: &[T]) -> u32 {
    u32::try_from(values.len()).expect("a variant array holds at most u32::MAX elements")
}

/// Interface ID of `StringInterface`, used when the text is requested from a held object. This code queries `dyn StringInterface` with this same ID. Only test fake objects register a face under this number.
#[cfg(test)]
const IID_VARIANT_STRING: u32 = 0x089b_7dc8;

impl VariantUnknown {
    /// `ConvertToString`'s the interface lookup (0x089b7dc8): the text of the StringInterface it answers.
    fn string(&self) -> Option<String> {
        let obj = self.0.as_ref()?;
        crate::object::role::<dyn crate::string::StringInterface, _>(obj).map(|s| s.to_char())
    }
}

impl From<Option<std::rc::Rc<dyn crate::Object>>> for VariantValue {
    /// Builds a type-16 variant from an optional Object. The pointer is reference-counted when present.
    fn from(v: Option<std::rc::Rc<dyn crate::Object>>) -> Self {
        Self::Object(VariantUnknown(v))
    }
}

#[cfg(test)]
mod tests;
