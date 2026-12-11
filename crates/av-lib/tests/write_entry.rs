//! Behaviour of the exemplar text writers in `write_entry`: the exact line each value type produces (header, type
//! name, count, hex widths, sign extension, float trimming, the 64-bit array prefix quirk), name truncation at NUL,
//! and appending several entries to one record.

use av_iface::{EngineString, PersistResourceKey, VariantInterface};
use av_lib::property::VariantCom;
use av_lib::write_entry::{write_entry_key, write_entry_uint, write_entry_variant};
use persist::SerialRecord;

fn text(r: &SerialRecord) -> String {
    String::from_utf8(r.data().to_vec()).expect("entries are UTF-8 here")
}

fn variant(set: impl FnOnce(&VariantCom)) -> VariantCom {
    let v = VariantCom::new();
    set(&v);
    v
}

/// The full line for one variant property.
fn entry(id: u32, name: &str, v: &dyn VariantInterface) -> String {
    let mut r = SerialRecord::new_writer();
    write_entry_variant(&mut r, id, &EngineString::from_str(name), v);
    text(&r)
}

/// The value part of a line for property 0x10 named "P": what follows `=` and precedes `}\r\n`.
fn value(v: &dyn VariantInterface) -> String {
    let line = entry(0x10, "P", v);
    let rest = line.strip_prefix("0x00000010:{\"P\"}=").expect("header");
    rest.strip_suffix("}\r\n").expect("terminator").to_owned()
}

// --- Keys and plain unsigned entries ----------------------------------------------------------

/// A key is written group, instance, type (not type first), each as 8 lowercase hex digits.
#[test]
fn key_entry_orders_group_instance_type() {
    let mut r = SerialRecord::new_writer();
    let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0xABCD, instance_id: 1 };
    write_entry_key(&mut r, &EngineString::from_str("Exemplar"), &key);
    assert_eq!(text(&r), "Exemplar=Key:{0x0000abcd,0x00000001,0x6534284a}\r\n");
}

/// An unsigned entry is the name, `=0x` and 8 lowercase hex digits.
#[test]
fn uint_entry_is_eight_hex_digits() {
    for (v, want) in [(0u32, "0x00000000"), (42, "0x0000002a"), (u32::MAX, "0xffffffff")] {
        let mut r = SerialRecord::new_writer();
        write_entry_uint(&mut r, &EngineString::from_str("Count"), v);
        assert_eq!(text(&r), format!("Count={want}\r\n"));
    }
}

/// Names end at their first NUL byte, may be empty, and non-ASCII names are copied byte for byte.
#[test]
fn names_stop_at_nul_and_keep_utf8() {
    let mut r = SerialRecord::new_writer();
    write_entry_uint(&mut r, &EngineString::from_str("Ab\0cd"), 1);
    write_entry_uint(&mut r, &EngineString::from_str(""), 2);
    write_entry_uint(&mut r, &EngineString::from_str("Café"), 3);
    assert_eq!(text(&r), "Ab=0x00000001\r\n=0x00000002\r\nCafé=0x00000003\r\n");
    assert_eq!(
        entry(
            1,
            "N\0ame",
            &variant(|v| {
                v.set_val_uint8(1);
            })
        ),
        "0x00000001:{\"N\"}=Uint8:0:{0x01}\r\n"
    );
}

/// Entries append to the record in call order; nothing is length-prefixed.
#[test]
fn entries_append_without_prefixes() {
    let mut r = SerialRecord::new_writer();
    write_entry_uint(&mut r, &EngineString::from_str("A"), 1);
    write_entry_variant(
        &mut r,
        2,
        &EngineString::from_str("B"),
        &variant(|v| {
            v.set_val_bool(true);
        }),
    );
    write_entry_key(
        &mut r,
        &EngineString::from_str("C"),
        &PersistResourceKey { type_id: 3, group_id: 4, instance_id: 5 },
    );
    assert_eq!(
        text(&r),
        "A=0x00000001\r\n0x00000002:{\"B\"}=Bool:0:{True}\r\n\
         C=Key:{0x00000004,0x00000005,0x00000003}\r\n"
    );
}

// --- Scalar variants --------------------------------------------------------------------------

/// The header is the property ID in 8 hex digits and the quoted name; a variant with no value writes only the header
/// and the terminator.
#[test]
fn header_and_untyped_variant() {
    assert_eq!(entry(0xdead_beef, "Name", &VariantCom::new()), "0xdeadbeef:{\"Name\"}=}\r\n");
}

/// Booleans print `True`/`False`.
#[test]
fn bool_scalar() {
    assert_eq!(
        value(&variant(|v| {
            v.set_val_bool(true);
        })),
        "Bool:0:{True"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_bool(false);
        })),
        "Bool:0:{False"
    );
}

/// Unsigned scalars are zero-padded to their width: 2, 4, 8 and 16 hex digits.
#[test]
fn unsigned_scalars_are_padded_to_their_width() {
    assert_eq!(
        value(&variant(|v| {
            v.set_val_uint8(0xa);
        })),
        "Uint8:0:{0x0a"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_uint16(0xbeef);
        })),
        "Uint16:0:{0xbeef"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_uint32(7);
        })),
        "Uint32:0:{0x00000007"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_uint64(0x1_0000_0002);
        })),
        "Uint64:0:{0x0000000100000002"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_uint_ptr(0xff);
        })),
        "UintPtr:0:{0x00000000000000ff"
    );
}

/// Signed 8- and 16-bit values are sign-extended to 32 bits before printing, so negatives take 8 digits while
/// positives keep their own width.
#[test]
fn small_signed_scalars_are_sign_extended() {
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint8(-1);
        })),
        "Sint8:0:{0xffffffff"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint8(5);
        })),
        "Sint8:0:{0x05"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint16(-2);
        })),
        "Sint16:0:{0xfffffffe"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint16(0x123);
        })),
        "Sint16:0:{0x0123"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint32(-1);
        })),
        "Sint32:0:{0xffffffff"
    );
    assert_eq!(
        value(&variant(|v| {
            v.set_val_sint64(-2);
        })),
        "Sint64:0:{0xfffffffffffffffe"
    );
}

/// Floats go through `%f` and lose unnecessary digits: trailing zeros, then a dangling dot.
#[test]
fn float_scalar_trimming() {
    for (f, want) in [
        (1.5f32, "1.5"),
        (2.0, "2"),
        (100.0, "100"),
        (0.0, "0"),
        (-0.25, "-0.25"),
        (0.1, "0.1"),
        (1e10, "10000000000"),
        (0.000_000_1, "0"),
        (f32::INFINITY, "inf"),
    ] {
        assert_eq!(value(&variant(|v| v.set_val_float32(f))), format!("Float32:0:{{{want}"), "{f}");
    }
}

/// Strings are quoted, always report count 0, and end at the first NUL.
#[test]
fn string_value() {
    assert_eq!(value(&variant(|v| v.set_val_string(&EngineString::from_str("Hello")))), "String:0:{\"Hello\"");
    assert_eq!(value(&variant(|v| v.set_val_string(&EngineString::from_str("a\0b")))), "String:0:{\"a\"");
    assert_eq!(value(&variant(|v| v.set_val_string(&EngineString::from_str("")))), "String:0:{\"\"");
}

// --- Array variants ---------------------------------------------------------------------------

/// Arrays print their count and comma-separated elements; an empty array prints only the opening brace.
#[test]
fn uint32_array_and_empty_array() {
    let a = [1u32, 2, u32::MAX];
    assert_eq!(value(&variant(|v| v.ref_uint32_2(a.as_ptr(), 3))), "Uint32:3:{0x00000001,0x00000002,0xffffffff");
    assert_eq!(value(&variant(|v| v.ref_uint32_2(a.as_ptr(), 0))), "Uint32:0:{");
    assert_eq!(value(&variant(|v| v.ref_uint32_2(a.as_ptr(), 1))), "Uint32:1:{0x00000001");
}

/// Boolean arrays print `True`/`False` per element.
#[test]
fn bool_array() {
    let a = [true, false, true];
    assert_eq!(value(&variant(|v| v.ref_bool_2(a.as_ptr(), 3))), "Bool:3:{True,False,True");
}

/// Narrow arrays keep each type's padding, and signed elements are sign-extended like the scalars.
#[test]
fn narrow_arrays() {
    let u8s = [0u8, 0x7f, 0xff];
    assert_eq!(value(&variant(|v| v.ref_uint8_2(u8s.as_ptr(), 3))), "Uint8:3:{0x00,0x7f,0xff");
    let i8s = [-1i8, 1];
    assert_eq!(value(&variant(|v| v.ref_sint8_2(i8s.as_ptr(), 2))), "Sint8:2:{0xffffffff,0x01");
    let u16s = [0x1u16, 0xffff];
    assert_eq!(value(&variant(|v| v.ref_uint16_2(u16s.as_ptr(), 2))), "Uint16:2:{0x0001,0xffff");
    let i16s = [-32_768i16, 32_767];
    assert_eq!(value(&variant(|v| v.ref_sint16_2(i16s.as_ptr(), 2))), "Sint16:2:{0xffff8000,0x7fff");
    let i32s = [-1i32, 0];
    assert_eq!(value(&variant(|v| v.ref_sint32_2(i32s.as_ptr(), 2))), "Sint32:2:{0xffffffff,0x00000000");
}

/// 64-bit array elements other than the last are printed without their `0x` prefix.
#[test]
fn wide_arrays_drop_the_prefix_except_on_the_last_element() {
    let u64s = [1u64, 2, 0xffff_ffff_0000_0000];
    assert_eq!(
        value(&variant(|v| v.ref_uint64_2(u64s.as_ptr(), 3))),
        "Uint64:3:{0000000000000001,0000000000000002,0xffffffff00000000"
    );
    let i64s = [-1i64, 3];
    assert_eq!(value(&variant(|v| v.ref_sint64_2(i64s.as_ptr(), 2))), "Sint64:2:{ffffffffffffffff,0x0000000000000003");
    let ptrs = [0x10usize];
    assert_eq!(value(&variant(|v| v.ref_uint_ptr_2(ptrs.as_ptr(), 1))), "UintPtr:1:{0x0000000000000010");
}

/// Float arrays trim each element like the scalar.
#[test]
fn float_array() {
    let fs = [1.5f32, 2.0, 0.0, -3.125];
    assert_eq!(value(&variant(|v| v.ref_float32_2(fs.as_ptr(), 4))), "Float32:4:{1.5,2,0,-3.125");
}
