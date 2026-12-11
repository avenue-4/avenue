//! Writes one exemplar line as `name=value\r\n` into the serial record, as raw bytes with no size prefix (via `SerialRecord::set_bytes`).
//! The formatted text is not length-limited: names are never truncated, and no fixed-size buffer is used.
//! Formatting stops at the first NUL byte of the `EngineString` name.

use std::ffi::c_char;

use av_iface::{EngineString, PersistResourceKey, VariantInterface};
use persist::SerialRecord;

use crate::remove_unnecessary_floating_point_digits::remove_unnecessary_floating_point_digits;
use framework::cast::*;

/// The bytes that the original's `%s` copies: the EngineString's buffer up to the first NUL.
fn c_str(name: &EngineString) -> &[u8] {
    let b = name.as_str().as_bytes();
    match b.iter().position(|&c| c == 0) {
        Some(n) => &b[..n],
        None => b,
    }
}

/// Writes `name=Key:{0x<group>,0x<instance>,0x<type>}\r\n`, with each value as 8-digit lowercase hex, in group, instance, type order.
/// The formatted bytes are written to the record as raw bytes.
pub fn write_entry_key(record: &mut SerialRecord, name: &EngineString, key: &PersistResourceKey) {
    let mut buf = c_str(name).to_vec();
    buf.extend_from_slice(
        format!("=Key:{{0x{:08x},0x{:08x},0x{:08x}}}\r\n", key.group_id, key.instance_id, key.type_id).as_bytes(),
    );
    record.set_bytes(&buf);
}

/// Writes `name=0x<value>\r\n`, with the value as 8-digit lowercase hex, to the record as raw bytes.
pub fn write_entry_uint(record: &mut SerialRecord, name: &EngineString, value: u32) {
    let mut buf = c_str(name).to_vec();
    buf.extend_from_slice(format!("=0x{value:08x}\r\n").as_bytes());
    record.set_bytes(&buf);
}

/// Formats the float with standard `%f` rules (same digits and `inf`/`nan` spelling as C's printf, in the "C" locale), then trims unnecessary trailing digits.
/// The result is the trimmed text up to its first NUL byte.
fn float_text(v: f32) -> Vec<u8> {
    let mut b = [0u8; 128];
    // SAFETY: the buffer is 128 bytes and the formatter stops there; "%f" takes one double.
    let n = unsafe {
        framework::string::c_locale::snprintf_f64(
            b.as_mut_ptr().cast::<c_char>(),
            b.len(),
            c"%f".as_ptr(),
            f64::from(v),
        )
    };
    remove_unnecessary_floating_point_digits(&mut b, n);
    let len = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..len].to_vec()
}

/// Returns `"True"` or `"False"` for a byte, `"False"` when the byte is zero.
fn bool_text(b: u8) -> &'static [u8] {
    if b == 0 { b"False" } else { b"True" }
}

/// The array cases: `prefix:%d:{` with the count, then each element but the last as `item,` and
/// the last as `last`. `elem(i)` yields element `i`; an array shorter than its count reads as zeros.
fn write_array<T: Copy>(
    record: &mut SerialRecord,
    prefix: &str,
    count: u32,
    elem: impl Fn(usize) -> T,
    item: impl Fn(T) -> String,
    last: impl Fn(T) -> String,
) {
    record.set_bytes(format!("{prefix}:{}:{{", count.cast_signed()).as_bytes());
    if count == 0 {
        return;
    }
    let mut v = elem(0);
    for i in 0..count - 1 {
        record.set_bytes(item(v).as_bytes());
        v = elem(i as usize + 1);
    }
    record.set_bytes(last(v).as_bytes());
}

/// Writes one property in text form, piece by piece, to the record as raw bytes:
/// - a header `0x<id>:{"<name>"}=`;
/// - for scalar types 1 to 10 and 17: `Type:<type>:{` followed by the count and then the value. Signed 8- and 16-bit values are sign-extended before hex formatting, so -1 prints `0xffffffff`. 64-bit values are written as `0x` plus two 32-bit words;
/// - for array types 0x8001 to 0x800a and 0x8011: `Type:<type>:{` followed by the elements;
/// - for type 0x800e: the string value, written as `String:<type>:{"<text>"` with the count always 0;
/// - for any other type: nothing.
///   Then `}\r\n` closes the entry.
///   Known quirks kept: Sint64 (type 9) is read through the unsigned 64-bit accessor. In arrays, 64-bit elements other than the last lose their `0x` prefix.
///   Floats are formatted by [`float_text`].
pub fn write_entry_variant(record: &mut SerialRecord, id: u32, name: &EngineString, value: &dyn VariantInterface) {
    let mut head = format!("0x{id:08x}:{{\"").into_bytes();
    head.extend_from_slice(c_str(name));
    head.extend_from_slice(b"\"}=");
    record.set_bytes(&head);
    let count = value.get_count();
    let n = count.cast_signed();
    let hex64 = |v: u64| format!("{:08x}{:08x}", (v >> 32) as u32, v.trunc::<u32>());
    match value.get_type() {
        0x8001 => {
            record.set_bytes(format!("Bool:{n}:{{").as_bytes());
            if count != 0 {
                let a = value.bool_values();
                // A short array reads as 0.
                let elem = |i: usize| u8::from(a.get(i).copied().unwrap_or_default());
                let mut v = elem(0);
                for i in 0..count - 1 {
                    let mut item = bool_text(v).to_vec();
                    item.push(b',');
                    record.set_bytes(&item);
                    v = elem(i as usize + 1);
                }
                // memcpy of "True"/"False" and length 4 + (value == 0).
                record.set_bytes(bool_text(v));
            }
        }
        0x8002 => write_array(
            record,
            "Uint8",
            count,
            {
                let a = value.uint8_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{v:02x},"),
            |v| format!("0x{v:02x}"),
        ),
        0x8003 => write_array(
            record,
            "Sint8",
            count,
            {
                let a = value.sint8_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{:02x},", i32::from(v).cast_unsigned()),
            |v| format!("0x{:02x}", i32::from(v).cast_unsigned()),
        ),
        0x8004 => write_array(
            record,
            "Uint16",
            count,
            {
                let a = value.uint16_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{v:04x},"),
            |v| format!("0x{v:04x}"),
        ),
        0x8005 => write_array(
            record,
            "Sint16",
            count,
            {
                let a = value.sint16_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{:04x},", i32::from(v).cast_unsigned()),
            |v| format!("0x{:04x}", i32::from(v).cast_unsigned()),
        ),
        0x8006 => write_array(
            record,
            "Uint32",
            count,
            {
                let a = value.uint32_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{v:08x},"),
            |v| format!("0x{v:08x}"),
        ),
        0x8007 => write_array(
            record,
            "Sint32",
            count,
            {
                let a = value.sint32_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("0x{:08x},", v.cast_unsigned()),
            |v| format!("0x{:08x}", v.cast_unsigned()),
        ),
        0x8008 => write_array(
            record,
            "Uint64",
            count,
            {
                let a = value.uint64_values();
                move |i| a.get(i).copied().unwrap_or_default()
            },
            |v| format!("{},", hex64(v)),
            |v| format!("0x{}", hex64(v)),
        ),
        0x8009 => write_array(
            record,
            "Sint64",
            count,
            {
                // Sint64 is read through the unsigned accessor.
                let a = value.sint64_values();
                move |i| a.get(i).copied().unwrap_or_default().cast_unsigned()
            },
            |v| format!("{},", hex64(v)),
            |v| format!("0x{}", hex64(v)),
        ),
        0x8011 => write_array(
            record,
            "UintPtr",
            count,
            {
                let a = value.uint_ptr_values();
                move |i| a.get(i).copied().unwrap_or_default() as u64
            },
            |v| format!("{},", hex64(v)),
            |v| format!("0x{}", hex64(v)),
        ),
        0x800a => {
            record.set_bytes(format!("Float32:{n}:{{").as_bytes());
            if count != 0 {
                let a = value.float32_values();
                // A short array reads as 0.
                let elem = |i: usize| a.get(i).copied().unwrap_or_default();
                let mut text = float_text(elem(0));
                for i in 0..count - 1 {
                    let mut item = text.clone();
                    item.push(b',');
                    record.set_bytes(&item);
                    text = float_text(elem(i as usize + 1));
                }
                record.set_bytes(&text);
            }
        }
        0x800e => {
            let mut s = EngineString::new();
            value.get_val_string(&mut s);
            let mut b = b"String:0:{\"".to_vec();
            b.extend_from_slice(c_str(&s));
            b.push(b'"');
            record.set_bytes(&b);
        }
        1 => {
            // SAFETY: a type-1 variant keeps its value in `as_bool`'s storage, live while `value` is.
            let v = unsafe { *(value.as_bool() as *const u8) };
            let mut b = format!("Bool:{n}:{{").into_bytes();
            b.extend_from_slice(bool_text(v));
            record.set_bytes(&b);
        }
        // SAFETY: the variant's type says `as_uint8` points at its live scalar value.
        2 => record.set_bytes(format!("Uint8:{n}:{{0x{:02x}", unsafe { *value.as_uint8() }).as_bytes()),
        3 => {
            // SAFETY: the variant's type says `as_sint8` points at its live scalar value.
            let v = unsafe { *value.as_sint8() };
            record.set_bytes(format!("Sint8:{n}:{{0x{:02x}", i32::from(v).cast_unsigned()).as_bytes());
        }
        // SAFETY: the variant's type says `as_uint16` points at its live scalar value.
        4 => record.set_bytes(format!("Uint16:{n}:{{0x{:04x}", unsafe { *value.as_uint16() }).as_bytes()),
        5 => {
            // SAFETY: the variant's type says `as_sint16` points at its live scalar value.
            let v = unsafe { *value.as_sint16() };
            record.set_bytes(format!("Sint16:{n}:{{0x{:04x}", i32::from(v).cast_unsigned()).as_bytes());
        }
        // SAFETY: the variant's type says `as_uint32` points at its live scalar value.
        6 => record.set_bytes(format!("Uint32:{n}:{{0x{:08x}", unsafe { *value.as_uint32() }).as_bytes()),
        7 => {
            // SAFETY: the variant's type says `as_sint32` points at its live scalar value.
            let v = unsafe { *value.as_sint32() };
            record.set_bytes(format!("Sint32:{n}:{{0x{:08x}", v.cast_unsigned()).as_bytes());
        }
        // SAFETY: the variant's type says `as_uint64` points at its live scalar value.
        8 => record.set_bytes(format!("Uint64:{n}:{{0x{}", hex64(unsafe { *value.as_uint64() })).as_bytes()),
        // SAFETY: the variant's type says `as_uint64` points at its live scalar value.
        9 => record.set_bytes(format!("Sint64:{n}:{{0x{}", hex64(unsafe { *value.as_uint64() })).as_bytes()),
        // SAFETY: the variant's type says `as_uint_ptr` points at its live scalar value.
        17 => record.set_bytes(format!("UintPtr:{n}:{{0x{}", hex64(unsafe { *value.as_uint_ptr() } as u64)).as_bytes()),
        10 => {
            let mut b = format!("Float32:{n}:{{").into_bytes();
            // SAFETY: a type-10 variant's `as_float32` points at its live float value.
            let f = unsafe { *value.as_float32() };
            b.extend_from_slice(&float_text(f));
            record.set_bytes(&b);
        }
        _ => {}
    }
    record.set_bytes(b"}\r\n");
}
