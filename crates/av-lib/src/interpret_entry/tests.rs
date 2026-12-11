use super::*;

fn reader(text: &str) -> ExemplarReader {
    ExemplarReader { data: text.as_bytes().to_vec(), cur: 0, end: text.len() }
}

/// Covers `InterpretEntry`, which takes a `u32` out-parameter and a variant out-parameter, implemented here by the crate's `VariantValue` type.
fn variant_of(line: &str) -> (bool, u32, crate::property::VariantCom) {
    let v = crate::property::VariantCom::new();
    let mut id = 0xdead_beef;
    let ok = interpret_entry_variant(&mut reader(line), &mut id, &v);
    (ok, id, v)
}

#[test]
fn interpret_entry_variant_failures() {
    let (ok, id, _) = variant_of("");
    assert!(!ok);
    assert_eq!(id, 0xdead_beef, "no entry: the ID is not written");
    let (ok, id, v) = variant_of("0x00000010:{\"a\"}=Uint33:0:{1}\n");
    assert!(!ok);
    assert_eq!(id, 0x10, "the ID is stored before the type is looked at");
    assert_eq!(v.get_type(), 0);
    let (ok, _, _) = variant_of("0x10:{\"a\"}=uint32:0:{1}\n");
    assert!(!ok, "type names are case-sensitive");
    let (ok, _, v) = variant_of("0x10:{\"a\"}=Uint32:0:1}\n");
    assert!(!ok, "no '{{' after the count");
    assert_eq!(v.get_type(), 0);
    let (ok, _, _) = variant_of("0x10:{\"a\"}=Uint32\n");
    assert!(!ok, "no ':' at all leaves nothing to begin with '{{'");
}

#[test]
fn interpret_entry_variant_scalars() {
    let (ok, id, v) = variant_of("0x0000abcd:{\"Name\"}=Uint32:0:{0x00001234}\n");
    assert!(ok);
    assert_eq!(id, 0xabcd);
    assert_eq!((v.get_type(), v.get_val_uint32_2()), (6, 0x1234));
    let (_, _, v) = variant_of("1:{\"a\"}=Uint8:0:{0x1ff}\n");
    assert_eq!((v.get_type(), v.get_val_uint8_2()), (2, 0xff));
    let (_, _, v) = variant_of("1:{\"a\"}=Sint8:0:{200}\n");
    assert_eq!((v.get_type(), v.get_val_sint8_2()), (3, -56));
    let (_, _, v) = variant_of("1:{\"a\"}=Uint16:0:{70000}\n");
    assert_eq!((v.get_type(), v.get_val_uint16_2()), (4, 70000u32.trunc::<u16>()));
    let (_, _, v) = variant_of("1:{\"a\"}=Sint16:0:{0xffff}\n");
    assert_eq!((v.get_type(), v.get_val_sint16_2()), (5, -1));
    let (_, _, v) = variant_of("1:{\"a\"}=Sint32:0:{0xfffffffe}\n");
    assert_eq!((v.get_type(), v.get_val_sint32_2()), (7, -2));
    let (_, _, v) = variant_of("1:{\"a\"}=Float32:0:{1.5}\n");
    assert_eq!((v.get_type(), v.get_val_float32_2()), (10, 1.5));
    let (_, _, v) = variant_of("1:{\"a\"}=Bool:0:{ \tTRUE}\n");
    assert_eq!((v.get_type(), v.get_val_bool_2()), (1, true));
    let (_, _, v) = variant_of("1:{\"a\"}=Bool:0:{False}\n");
    assert!(!v.get_val_bool_2());
    let (_, _, v) = variant_of("1:{\"a\"}=Uint64:0:{0x0000000123456789}\n");
    assert_eq!((v.get_type(), v.get_val_uint64_2()), (8, 0x1_2345_6789));
    let (_, _, v) = variant_of("1:{\"a\"}=Sint64:0:{0xfffffffffffffffe}\n");
    assert_eq!((v.get_type(), v.get_val_sint64_2()), (9, -2));
    // UintPtr values are stored through the uint64 setter, so the variant ends up Uint64.
    let (_, _, v) = variant_of("1:{\"a\"}=UintPtr:0:{0x00000000deadbeef}\n");
    assert_eq!((v.get_type(), v.get_val_uint64_2()), (8, 0xdead_beef));
}

#[test]
fn interpret_entry_variant_string() {
    let (ok, _, v) = variant_of("0x20:{\"t\"}=String:5:{\" two words \"}\n");
    assert!(ok);
    let mut s = EngineString::new();
    v.get_val_string(&mut s);
    assert_eq!(s.as_str(), " two words ", "Trim outside the quotes, one quote cut each side");
    let (_, _, v) = variant_of("0x20:{\"t\"}=String:0:{  plain }\n");
    let mut s = EngineString::new();
    v.get_val_string(&mut s);
    assert_eq!(s.as_str(), "plain");
    let (_, _, v) = variant_of("0x20:{\"t\"}=String:1:{\"}\n");
    let mut s = EngineString::new();
    v.get_val_string(&mut s);
    assert_eq!(s.as_str(), "", "a lone quote: Right(0), then no trailing quote");
}

#[test]
fn interpret_entry_variant_arrays() {
    let (ok, _, v) = variant_of("1:{\"a\"}=Uint32:3:{1, 2,0x10}\n");
    assert!(ok);
    assert_eq!((v.get_type(), v.get_count()), (0x8006, 3));
    assert_eq!(v.uint32_values(), vec![1, 2, 16]);
    let (_, _, v) = variant_of("1:{\"a\"}=Uint8:2:{300,4}\n");
    assert_eq!(v.uint8_values(), vec![44, 4]);
    let (_, _, v) = variant_of("1:{\"a\"}=Sint8:2:{255,1}\n");
    assert_eq!(v.sint8_values(), vec![-1, 1]);
    let (_, _, v) = variant_of("1:{\"a\"}=Uint16:2:{0x10000,7}\n");
    assert_eq!(v.uint16_values(), vec![0, 7]);
    let (_, _, v) = variant_of("1:{\"a\"}=Sint16:1:{0xfffe}\n");
    assert_eq!(v.sint16_values(), vec![-2]);
    let (_, _, v) = variant_of("1:{\"a\"}=Sint32:2:{0xffffffff,3}\n");
    assert_eq!(v.sint32_values(), vec![-1, 3]);
    let (_, _, v) = variant_of("1:{\"a\"}=Bool:3:{True, false ,TRUE}\n");
    assert_eq!((v.get_type(), v.get_count()), (0x8001, 3));
    assert_eq!(v.bool_values(), vec![true, false, true]);
    let (_, _, v) = variant_of("1:{\"a\"}=Float32:3:{1.5, -2,30}\n");
    assert_eq!((v.get_type(), v.get_count()), (0x800a, 3));
    assert_eq!(v.float32_values(), vec![1.5, -2.0, 30.0]);
    let (_, _, v) = variant_of("1:{\"a\"}=Uint64:2:{0x1,0xffffffffffffffff}\n");
    assert_eq!((v.get_type(), v.uint64_values()), (0x8008, vec![1, u64::MAX]));
    let (_, _, v) = variant_of("1:{\"a\"}=Sint64:1:{0xfffffffffffffffd}\n");
    assert_eq!((v.get_type(), v.sint64_values()), (0x8009, vec![-3]));
    // UintPtr arrays hold pointer-sized values.
    let (_, _, v) = variant_of("1:{\"a\"}=UintPtr:2:{0x20,0x30}\n");
    assert_eq!((v.get_type(), v.uint_ptr_values()), (0x8011, vec![0x20, 0x30]));
}
