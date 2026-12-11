use super::*;

/// Wrapping an `Object` pointer yields type 16. The reference count is incremented (one more `Rc`) and the object is handed back by `AsVoidPtr`; a null pointer still keeps type 16.
/// Converting to string gives the contained string's text if the object is a string, otherwise `"0x%016x"` of the low dword. `ConvertToXInt64` reads the low dword and `ConvertToFloat64` yields 0.
#[test]
fn unknown_variant_holds_the_reference() {
    let s: std::rc::Rc<dyn crate::Object> = crate::string::SharedString::new("abc");
    let v = VariantValue::from_unknown(Some(s.clone()));
    assert_eq!(v.type_id(), 16);
    assert_eq!(std::rc::Rc::strong_count(&s), 2);
    let back = v.as_unknown().expect("AsVoidPtr");
    assert!(std::rc::Rc::ptr_eq(&back, &s));
    drop(back);
    assert_eq!(v.get_string(), "abc");
    assert_eq!(v.as_f64(), Some(0.0));
    let addr = std::rc::Rc::as_ptr(&s).cast::<()>() as usize;
    assert_eq!(v.as_i64(), Some(i64::from((addr.trunc::<u32>()).cast_signed())));
    assert_eq!(v, VariantValue::from_unknown(Some(s.clone())));
    drop(v);
    assert_eq!(std::rc::Rc::strong_count(&s), 1);

    let n = VariantValue::from_unknown(None);
    assert_eq!(n.type_id(), 16);
    assert!(n.as_unknown().is_none());
    assert_eq!(n.get_string(), "0x0000000000000000");
    assert!(VariantValue::Uint32(1).as_unknown().is_none());
}

/// Scalar type ids are set by the constructors and the `SetVal*` setters.
#[test]
fn test_type_ids_match_original() {
    assert_eq!(VariantValue::None.type_id(), 0);
    assert_eq!(VariantValue::Bool(true).type_id(), 1); // 0x1_0000 >> 16, L146
    assert_eq!(VariantValue::Uint8(0).type_id(), 2); // 0x20000, L56
    assert_eq!(VariantValue::Sint8(0).type_id(), 3);
    assert_eq!(VariantValue::Uint16(0).type_id(), 4); // 0x40000, L64
    assert_eq!(VariantValue::Sint16(0).type_id(), 5);
    assert_eq!(VariantValue::Uint32(0).type_id(), 6); // 0x60000, L72
    assert_eq!(VariantValue::Sint32(0).type_id(), 7); // 0x70000, L80
    assert_eq!(VariantValue::Uint64(0).type_id(), 8); // 0x80000, L88
    assert_eq!(VariantValue::Sint64(0).type_id(), 9); // 0x90000, L101
    assert_eq!(VariantValue::Float32(0.0).type_id(), 10); // 0xA0000, L108
    assert_eq!(VariantValue::Float64(0.0).type_id(), 11); // 0xB0000, L116
    assert_eq!(VariantValue::Char(0).type_id(), 12); // SetValChar
    assert_eq!(VariantValue::WideChar(0).type_id(), 13); // SetValUnicodeChar
    assert_eq!(VariantValue::RZChar(0).type_id(), 14); // SetValChar
    assert_eq!(VariantValue::VoidPtr(0).type_id(), 15); // 0xF0000, L40
    assert_eq!(VariantValue::UintPtr(0).type_id(), 17); // 0x110000, L95
    for (v, id) in [
        (VariantValue::Char(0), VariantTypeId::Char),
        (VariantValue::WideChar(0), VariantTypeId::RZUnicodeChar),
        (VariantValue::RZChar(0), VariantTypeId::RZChar),
        (VariantValue::VoidPtr(0), VariantTypeId::VoidPtr),
        (VariantValue::UintPtr(0), VariantTypeId::UintPtr),
        (VariantValue::String(String::new()), VariantTypeId::String),
    ] {
        assert_eq!(v.type_id(), id as u16);
    }
}

/// Ref* array setters. A string is stored as an `RZChar` array: constructing from a string reference yields `RefChar`, and `get_val_String` checks for type `0x800e`.
#[test]
fn test_array_type_ids() {
    assert_eq!(VariantValue::ArrayBool(vec![]).type_id(), 0x8001); // RefBool
    assert_eq!(VariantValue::ArrayUint8(vec![]).type_id(), 0x8002); // RefUint8
    assert_eq!(VariantValue::ArraySint8(vec![]).type_id(), 0x8003); // RefSint8
    assert_eq!(VariantValue::ArrayUint16(vec![]).type_id(), 0x8004);
    assert_eq!(VariantValue::ArraySint16(vec![]).type_id(), 0x8005);
    assert_eq!(VariantValue::ArrayUint32(vec![]).type_id(), 0x8006);
    assert_eq!(VariantValue::ArraySint32(vec![]).type_id(), 0x8007);
    assert_eq!(VariantValue::ArrayUint64(vec![]).type_id(), 0x8008);
    assert_eq!(VariantValue::ArraySint64(vec![]).type_id(), 0x8009);
    assert_eq!(VariantValue::ArrayFloat32(vec![]).type_id(), 0x800A);
    assert_eq!(VariantValue::ArrayFloat64(vec![]).type_id(), 0x800B);
    assert_eq!(VariantValue::ArrayChar(vec![]).type_id(), 0x800C); // RefChar
    assert_eq!(VariantValue::ArrayWideChar(vec![]).type_id(), 0x800D); // RefUnicodeChar
    assert_eq!(VariantValue::String(String::new()).type_id(), 0x800E); // RefChar
    assert_eq!(VariantValue::ArrayVoidPtr(vec![]).type_id(), 0x800F); // RefVoidPtr
    assert!(VariantValue::String("x".into()).is_array());
    assert_eq!(VariantValue::String("abc".into()).count(), 3);
}

/// Scalar cases of string conversion.
#[test]
fn test_get_string_scalars() {
    assert_eq!(VariantValue::None.get_string(), "");
    // Bool converts to the short-string forms "1" / "0" (tags `0x3102` / `0x3002`).
    assert_eq!(VariantValue::Bool(true).get_string(), "1");
    assert_eq!(VariantValue::Bool(false).get_string(), "0");
    assert_eq!(VariantValue::Char(b'A').get_string(), "A");
    assert_eq!(VariantValue::RZChar(b'z').get_string(), "z");
    assert_eq!(VariantValue::WideChar(0x41).get_string(), "A");
    assert_eq!(VariantValue::WideChar(0x263A).get_string(), "?"); // 0x3F02
    // VoidPtr: Sprintf("0x%016x"), %x keeps the low dword.
    assert_eq!(VariantValue::VoidPtr(0x1234).get_string(), "0x0000000000001234");
    assert_eq!(VariantValue::VoidPtr(0x7fff_5678_abcd).get_string(), "0x000000005678abcd");
    // UintPtr (17) has no explicit arm and falls to the default, which resizes the output to 0.
    assert_eq!(VariantValue::UintPtr(99).get_string(), "");
}

/// Array cases of string conversion are dispatched through a jump table indexed by `type - 0x8001`.
#[test]
fn test_get_string_arrays() {
    assert_eq!(VariantValue::ArrayUint32(vec![7, 8]).get_string(), "7");
    assert_eq!(VariantValue::ArraySint16(vec![-3]).get_string(), "-3");
    assert_eq!(VariantValue::ArrayUint8(vec![]).get_string(), "0"); // count 0 -> "0"
    assert_eq!(VariantValue::ArrayBool(vec![true]).get_string(), "1");
    assert_eq!(VariantValue::ArrayBool(vec![]).get_string(), "0");
    assert_eq!(VariantValue::ArrayChar(b"hi".to_vec()).get_string(), "hi");
    assert_eq!(VariantValue::ArrayWideChar("ok".encode_utf16().collect()).get_string(), "ok");
    assert_eq!(VariantValue::ArrayVoidPtr(vec![1, 2]).get_string(), ""); // Array output is cleared by resizing to 0.
    assert_eq!(VariantValue::ArrayString(vec!["a".into(), "b".into()]).get_string(), "a");
    assert_eq!(VariantValue::ArrayString(vec![]).get_string(), "0x0000000000000000");
}

/// `get_val_String` returns true only for type `0x800E`. The `ConvertToString` fallback fills the string and returns 0.
#[test]
fn test_get_val_string_flag() {
    assert_eq!(VariantValue::String("abc".into()).get_val_string(), (true, "abc".into()));
    assert_eq!(VariantValue::Uint32(5).get_val_string(), (false, "5".into()));
    assert_eq!(VariantValue::VoidPtr(16).get_val_string(), (false, "0x0000000000000010".into()));
}

/// Converting to float64: Char and `RZChar` are read as signed, `RZUnicodeChar` as unsigned.
#[test]
fn test_char_to_float() {
    assert_eq!(VariantValue::Char(0xFF).get_f64(), Some(-1.0));
    assert_eq!(VariantValue::RZChar(0x41).get_f64(), Some(65.0));
    assert_eq!(VariantValue::WideChar(0xFFFF).get_f64(), Some(65535.0));
}

#[test]
fn test_from_impls() {
    let v: VariantValue = 42u32.into();
    assert_eq!(v, VariantValue::Uint32(42));

    let v: VariantValue = 3.14f64.into();
    assert_eq!(v, VariantValue::Float64(3.14));

    let v: VariantValue = "hello".into();
    assert_eq!(v, VariantValue::String("hello".into()));
}

#[test]
fn test_coercion_int_to_float() {
    let v = VariantValue::Uint32(42);
    assert_eq!(v.get_f64(), Some(42.0));
    assert_eq!(v.get_f32(), Some(42.0));
}

#[test]
fn test_coercion_float_to_int() {
    let v = VariantValue::Float64(3.7);
    assert_eq!(v.get_i32(), Some(3));
    assert_eq!(v.get_u8(), Some(3));
}

#[test]
fn test_coercion_bool_to_int() {
    let v = VariantValue::Bool(true);
    assert_eq!(v.get_i32(), Some(1));
    assert_eq!(v.get_u32(), Some(1));
    let v = VariantValue::Bool(false);
    assert_eq!(v.get_i32(), Some(0));
}

#[test]
fn test_coercion_int_to_bool() {
    let v = VariantValue::Uint32(42);
    assert_eq!(v.get_bool(), Some(true));
    let v = VariantValue::Uint32(0);
    assert_eq!(v.get_bool(), Some(false));
}

#[test]
fn test_coercion_widening() {
    let v = VariantValue::Uint8(255);
    assert_eq!(v.get_u32(), Some(255));
    assert_eq!(v.get_u64(), Some(255));
    assert_eq!(v.get_i64(), Some(255));
}

#[test]
fn test_coercion_narrowing() {
    let v = VariantValue::Uint32(256);
    assert_eq!(v.get_u8(), Some(0)); // truncation, matching C cast
}

#[test]
fn test_get_string_from_numeric() {
    assert_eq!(VariantValue::Uint32(42).get_string(), "42");
    assert_eq!(VariantValue::Sint32(-7).get_string(), "-7");
}

#[test]
fn test_array_count() {
    let v = VariantValue::ArrayUint32(vec![1, 2, 3]);
    assert_eq!(v.count(), 3);
    assert!(v.is_array());
}

#[test]
fn test_scalar_count() {
    let v = VariantValue::Uint32(42);
    assert_eq!(v.count(), 1);
    assert!(!v.is_array());
}

/// Type 0 is outside 1..=14, so `ConvertTypes` (L578) takes the text path:
/// `ConvertToString` gives "" and `ConvertFromString` parses it as the
/// unsigned 0 (`Atoi64A`("") = 0) and succeeds.
#[test]
fn test_none() {
    let v = VariantValue::None;
    assert_eq!(v.type_id(), 0);
    assert_eq!(v.count(), 0);
    assert_eq!(v.get_bool(), Some(false));
    assert_eq!(v.get_u32(), Some(0));
    assert_eq!(v.get_f64(), Some(0.0));
}

/// Converting to a 64-bit integer: types 2, 11 and 13 (Sint8, Char, `RZChar`) sign-extend a single byte. The default arm reinterprets the first four bytes of the stored double as an `i32`.
#[test]
fn test_as_i64_matches_convert_to_xint64() {
    assert_eq!(VariantValue::Char(0xFF).as_i64(), Some(-1));
    assert_eq!(VariantValue::RZChar(0x80).as_i64(), Some(-128));
    assert_eq!(VariantValue::WideChar(0xFFFF).as_i64(), Some(0xFFFF));
    assert_eq!(VariantValue::VoidPtr(0x1_8000_0000).as_i64(), Some(i64::from(i32::MIN)));
    assert_eq!(VariantValue::UintPtr(0xFFFF_FFFF).as_i64(), Some(-1));
    assert_eq!(VariantValue::UintPtr(0x7FFF_FFFF).as_i64(), Some(0x7FFF_FFFF));
    // (long)float with cvttss2si: out of range -> 0x8000000000000000.
    assert_eq!(VariantValue::Float64(1e300).as_i64(), Some(i64::MIN));
    assert_eq!(VariantValue::Float64(-2.9).as_i64(), Some(-2));
    assert_eq!(VariantValue::Char(0xFF).get_i32(), Some(-1));
}

/// Source types outside 1..=14 are converted via text: `to_string` first, then `convert_from_string`.
#[test]
fn test_convert_types_through_string() {
    // VoidPtr prints "0x%016x"; "0x" + hex digit at [2] -> AtoUint64HexA.
    assert_eq!(VariantValue::VoidPtr(0x1234).get_u32(), Some(0x1234));
    // UintPtr prints "" -> 0.
    assert_eq!(VariantValue::UintPtr(99).get_u32(), Some(0));
    // Arrays: the first element's text.
    assert_eq!(VariantValue::ArrayUint32(vec![7, 8]).get_u32(), Some(7));
    assert_eq!(VariantValue::ArraySint16(vec![-3]).get_i32(), Some(-3));
    // '-' in the mantissa -> signed kind; to u32 keeps the low dword.
    assert_eq!(VariantValue::ArraySint16(vec![-3]).get_u32(), Some((-3i32).cast_unsigned()));
    // Floats print through FtoaEnglish ("2..5000..."), which
    // AtofEnglishA reads up to the second '.': 2.0.
    assert_eq!(VariantValue::ArrayFloat64(vec![2.5]).get_f64(), Some(2.0));
    assert_eq!(VariantValue::ArrayFloat64(vec![2.5]).get_u32(), Some(2));
    // Strings.
    assert_eq!(VariantValue::String("42".into()).get_u32(), Some(42));
    assert_eq!(VariantValue::String("true".into()).get_bool(), Some(true));
    assert_eq!(VariantValue::String("True".into()).get_u32(), Some(0)); // Find is case-sensitive
    assert_eq!(VariantValue::String("0x1F".into()).get_u32(), Some(0x1f));
    assert_eq!(VariantValue::String("1.5e2".into()).get_f64(), Some(150.0));
    assert_eq!(VariantValue::String("-7".into()).get_i64(), Some(-7));
    assert_eq!(VariantValue::String("abc".into()).get_i32(), Some(0));
    // Float to Sint32 uses the 32-bit truncating conversion (`cvttsd2si`).
    assert_eq!(VariantValue::String("5e9".into()).get_i32(), Some(i32::MIN));
    // Float to Uint32 goes through the 64-bit conversion and truncates to 32 bits.
    assert_eq!(VariantValue::String("5e9".into()).get_u32(), Some(5_000_000_000u64.trunc::<u32>()));
    // Char targets are set to 0.
    assert_eq!(convert_from_string("65", VariantTypeId::Char), Some(VariantValue::Char(0)));
    // UintPtr and no-type targets take the default branch and return false.
    assert_eq!(convert_from_string("1", VariantTypeId::UintPtr), None);
    // VoidPtr targets parse the text as hex, with an optional "0x" prefix.
    assert_eq!(convert_from_string("0x1f", VariantTypeId::VoidPtr), Some(VariantValue::VoidPtr(0x1f)));
    assert_eq!(convert_from_string("  10", VariantTypeId::VoidPtr), Some(VariantValue::VoidPtr(0x10)));
    assert_eq!(convert_from_string("1.5e3", VariantTypeId::VoidPtr), Some(VariantValue::VoidPtr(1)));
    assert_eq!(convert_from_string("zz", VariantTypeId::VoidPtr), Some(VariantValue::VoidPtr(0)));
    assert_eq!(convert_from_string("1", VariantTypeId::None), None);
}

/// Float text is FtoaEnglish(v, buf, 64, 24) (`ConvertToString` case 10/11).
#[test]
fn test_get_string_float_uses_rzftoa() {
    assert_eq!(VariantValue::Float64(2.5).get_string(), "2..50000000000000000000000");
    assert_eq!(VariantValue::Float32(0.5).get_string(), "05..00000000000000000000000");
    assert_eq!(VariantValue::ArrayFloat64(vec![-2.5]).get_string(), "--2..50000000000000000000000");
    assert_eq!(VariantValue::ArrayFloat32(vec![]).get_string(), "0");
}

#[test]
fn test_clone_equality() {
    let original = VariantValue::Float64(3.14);
    let cloned = original.clone();
    assert_eq!(original, cloned);
}

#[test]
fn test_default_is_none() {
    assert_eq!(VariantValue::default(), VariantValue::None);
}

/// A COM object answering one IID as a `Marker`, and a string for `ConvertToString`.
struct Obj {
    text: Option<&'static str>,
}
trait Marker {
    fn tag(&self) -> u32;
}
crate::interface_id!(dyn Marker = 0x1234);
impl Marker for Obj {
    fn tag(&self) -> u32 {
        0x5eed
    }
}
impl crate::Object for Obj {
    crate::interfaces! { Obj {
        dyn Marker,
        id IID_VARIANT_STRING => |o| o.text.map(|t| crate::answer!(dyn crate::string::StringInterface, crate::string::SharedString::new(t))),
    } }
}
fn obj(text: Option<&'static str>) -> std::rc::Rc<Obj> {
    std::rc::Rc::new(Obj { text })
}

/// An object-pointer variant is type 16 whether or not the pointer is null. Copying it shares the object (`AddRef`). `GetValUnknown` acts as the interface lookup: the requested IID answers, while another IID, a null pointer or another type do not.
#[test]
fn unknown_type_16_and_get_val_unknown() {
    let o = obj(None);
    let v = VariantValue::from(Some(o.clone() as std::rc::Rc<dyn crate::Object>));
    assert_eq!(v.type_id(), VariantTypeId::Object as u16);
    assert_eq!(v.count(), 1);
    assert!(!v.is_array());
    let copy = v.clone();
    assert_eq!(std::rc::Rc::strong_count(&o), 3);
    assert_eq!(copy, v);
    assert_eq!(v.get_val_unknown::<dyn Marker>().map(|m| m.tag()), Some(0x5eed));
    let null = VariantValue::from(None::<std::rc::Rc<dyn crate::Object>>);
    assert_eq!(null.type_id(), 16);
    assert!(null.get_val_unknown::<dyn Marker>().is_none());
    assert!(VariantValue::VoidPtr(0x1234).get_val_unknown::<dyn Marker>().is_none());
    assert_ne!(null, v);
    assert_eq!(null, VariantValue::from(None::<std::rc::Rc<dyn crate::Object>>));
}

/// `ConvertToString` for type 16 gives the string object's text, or else `"0x%016x"` of the pointer's low dword (0 for null). `ConvertToXInt64` reads that dword, and `ConvertToFloat64` gives 0.0.
#[test]
fn unknown_conversions() {
    let null = VariantValue::from(None::<std::rc::Rc<dyn crate::Object>>);
    assert_eq!(null.get_string(), "0x0000000000000000");
    assert_eq!(null.as_i64(), Some(0));
    assert_eq!(null.as_f64(), Some(0.0));
    let s = VariantValue::from(Some(obj(Some("hello")) as std::rc::Rc<dyn crate::Object>));
    assert_eq!(s.get_val_string(), (false, "hello".into()));
    let o = obj(None);
    let addr = std::rc::Rc::as_ptr(&o).cast::<()>() as usize;
    let p = VariantValue::from(Some(o as std::rc::Rc<dyn crate::Object>));
    assert_eq!(p.get_string(), format!("0x{:016x}", addr.trunc::<u32>()));
    assert_eq!(p.as_i64(), Some(i64::from((addr.trunc::<u32>()).cast_signed())));
}
