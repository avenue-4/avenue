//! Overloads that each read the next `key = value` line of a text exemplar and decode its value. Values are kept as bytes, not a string type.

use std::ffi::CString;

use av_iface::PersistResourceKey;
use framework::EngineString;

use av_iface::VariantInterface;

use crate::exemplar_reader::ExemplarReader;
use framework::cast::*;

/// A C string of `b` up to its first NUL (what the original's `char*` sees).
fn c_string(b: &[u8]) -> CString {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    CString::new(&b[..n]).expect("no NUL before n")
}

/// libc `strcasecmp` of the two strings (`framework::os`), as the original calls it.
fn str_case_eq(a: &[u8], b: &[u8]) -> bool {
    framework::os::strcasecmp(a, b) == 0
}

// Parses a number the way the exemplar reader expects: base 16 if the text starts with "0x"/"0X", or if a hex letter (A-F, a-f) appears before the first byte that is neither a digit nor a hex letter; otherwise base 10. The parsing is `strtoul` with a 64-bit result on every host. Callers keep only the low 32 bits.
fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    let cs = c_string(s);
    let b = cs.as_bytes();
    let mut base = 10;
    if b.first() == Some(&b'0') && b.get(1).map(|c| c | 0x20) == Some(b'x') {
        base = 16;
    } else {
        for &c in b {
            let v = c.wrapping_add(191);
            if v <= 37 && (270_582_939_711u64 >> (v & 63)) & 1 != 0 {
                base = 16;
                break;
            }
            if c.wrapping_sub(48) > 9 {
                break;
            }
        }
    }
    av_core::cstr::strtoul(b, base).0
}

/// Removes the bytes up to and including the first `delim`. If there is no `delim`, removes everything.
fn split_token_delimited(s: &mut Vec<u8>, delim: u8) {
    match s.iter().position(|&c| c == delim) {
        Some(p) => {
            s.drain(..=p);
        }
        None => s.clear(),
    }
}

/// Reads the next entry. Returns false unless its key equals `name` (ASCII case-insensitive) and its value begins with `Key:{` and ends with `}` (both case-sensitive). Then drops everything up to the `{` and parses three numbers, each followed by a split at `,`: the first sets the group, the second the instance, and the third the type. A missing number reads as the empty string (0).
pub fn interpret_entry_key(reader: &mut ExemplarReader, name: &EngineString, key: &mut PersistResourceKey) -> bool {
    let Some((k, v)) = reader.data_entry() else {
        return false;
    };
    if !str_case_eq(k.as_str().as_bytes(), name.as_str().as_bytes()) {
        return false;
    }
    let value = v.as_str().as_bytes();
    if !value.starts_with(b"Key:{") || !value.ends_with(b"}") {
        return false;
    }
    let mut s = value.to_vec();
    split_token_delimited(&mut s, b'{');
    key.group_id = convert_to_uint_ptr(&s).trunc::<u32>();
    split_token_delimited(&mut s, b',');
    key.instance_id = convert_to_uint_ptr(&s).trunc::<u32>();
    split_token_delimited(&mut s, b',');
    key.type_id = convert_to_uint_ptr(&s).trunc::<u32>();
    true
}

/// Reads the next entry. If its key equals `name` (ASCII case-insensitive), sets `out` to the value parsed as a number (low 32 bits) and returns true; otherwise returns false.
pub fn interpret_entry_u32(reader: &mut ExemplarReader, name: &EngineString, out: &mut u32) -> bool {
    let Some((k, v)) = reader.data_entry() else {
        return false;
    };
    if !str_case_eq(k.as_str().as_bytes(), name.as_str().as_bytes()) {
        return false;
    }
    *out = convert_to_uint_ptr(v.as_str().as_bytes()).trunc::<u32>();
    true
}

/// If `delim` is present, `out` receives the bytes before it, and `s` loses those bytes and the delimiter (returns true). Otherwise `out` is cleared and swapped with `s`, so `s` ends empty and `out` holds the old contents (returns false).
fn split_token_delimited_into(s: &mut Vec<u8>, delim: u8, out: &mut Vec<u8>) -> bool {
    if let Some(p) = s.iter().position(|&c| c == delim) {
        *out = s[..p].to_vec();
        s.drain(..=p);
        true
    } else {
        out.clear();
        std::mem::swap(s, out);
        false
    }
}

/// Removes all leading tabs and spaces.
fn ltrim(s: &mut Vec<u8>) {
    let n = s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len());
    s.drain(..n);
}

/// Removes trailing tabs and spaces.
fn rtrim(s: &mut Vec<u8>) {
    while matches!(s.last(), Some(b' ' | b'\t')) {
        s.pop();
    }
}

/// Lowercases only the bytes below 127, using the C locale's `tolower`. Higher bytes are left unchanged. The result is only read by the `BeginsWith("true")` check.
fn make_lower(s: &mut [u8]) {
    for c in s.iter_mut() {
        if *c < 127 {
            *c = c.to_ascii_lowercase();
        }
    }
}

/// Identical to [`ato_uint64_hex`], since `long` is 64-bit here.
fn ato_long_hex(s: &[u8]) -> u64 {
    framework::xglobal::atou64_hex(&c_bytes(s))
}

/// Parses hexadecimal text into a 64-bit unsigned integer.
fn ato_uint64_hex(s: &[u8]) -> u64 {
    framework::xglobal::atou64_hex(&c_bytes(s))
}

/// AtofEnglishA(char const*) (`framework::xglobal::rz_atof_english`), narrowed to float as the
/// callers do (`cvtsd2ss`).
fn atof(s: &[u8]) -> f32 {
    framework::xglobal::parse_float_english(&c_bytes(s)).to_f32_lossy()
}

/// The bytes the original's `char*` sees: up to the first NUL.
fn c_bytes(s: &[u8]) -> Vec<u8> {
    c_string(s).into_bytes()
}

/// Type codes the variant reader assigns to each type name.
const T_BOOL: u32 = 1;
const T_UINT8: u32 = 2;
const T_SINT8: u32 = 3;
const T_UINT16: u32 = 4;
const T_SINT16: u32 = 5;
const T_UINT32: u32 = 6;
const T_SINT32: u32 = 7;
const T_UINT64: u32 = 8;
const T_SINT64: u32 = 9;
const T_FLOAT32: u32 = 10;
const T_UINTPTR: u32 = 17;
/// 0x800e: the "String" type (char array).
const T_STRING: u32 = 0x800e;

/// The type names, in the order `InterpretEntry` compares them (`basic_string::compare(0, npos,
/// name, len)`, case-sensitive), with their code.
const TYPE_NAMES: [(&[u8], u32); 12] = [
    (b"Uint8", T_UINT8),
    (b"Sint8", T_SINT8),
    (b"Uint16", T_UINT16),
    (b"Sint16", T_SINT16),
    (b"Uint32", T_UINT32),
    (b"Sint32", T_SINT32),
    (b"Uint64", T_UINT64),
    (b"UintPtr", T_UINTPTR),
    (b"Sint64", T_SINT64),
    (b"Float32", T_FLOAT32),
    (b"String", T_STRING),
    (b"Bool", T_BOOL),
];

/// One element of an integer array: `LTrim`, `ConvertToUintPtrA` of what is left (its low bits),
/// then `SplitTokenDelimited`(',').
fn next_uint(s: &mut Vec<u8>) -> u64 {
    ltrim(s);
    let v = convert_to_uint_ptr(s);
    split_token_delimited(s, b',');
    v
}

/// Reads the next `0xID:{"name"}=Type:count:{values}` entry; returns false if there is none. The ID is the key parsed as a number and is stored immediately. The value splits at ':' into the type name and the rest; the count is parsed from the rest, which splits at ':' again. Returns false for an unknown type name, or when the rest does not begin with '{'.
/// After the '{':
/// - "String": the text up to '}', trimmed, with one leading and one trailing '"' removed; stored as a string.
/// - Count 0 (scalar): Float32 is parsed as an English float; Bool is left-trimmed, lowercased, and true if it begins with "true"; Uint64 and Sint64 are parsed as hex; `UintPtr` is parsed as long hex and stored as Uint64; the other integer types are parsed as numbers and stored at their width.
/// - Count n: a new array of n elements, each left-trimmed, converted by the type's rule, and split at ','. Bool lowercases the whole rest first. Uint64, Sint64 and `UintPtr` are parsed as hex (`UintPtr` as long hex) and stored as a reference. Float32 splits each of the first n-1 elements at ',' and the last at '}', then parses each token as an English float.
///   Every typed value returns true.
pub fn interpret_entry_variant(reader: &mut ExemplarReader, id: &mut u32, value: &dyn VariantInterface) -> bool {
    let Some((k, v)) = reader.data_entry() else {
        return false;
    };
    *id = convert_to_uint_ptr(k.as_str().as_bytes()).trunc::<u32>();
    // l232.f78: the value; l232.f28: the type name.
    let mut rest = v.as_str().as_bytes().to_vec();
    let mut type_name = Vec::new();
    split_token_delimited_into(&mut rest, b':', &mut type_name);
    let count = convert_to_uint_ptr(&rest).trunc::<u32>();
    split_token_delimited(&mut rest, b':');
    let Some(&(_, ty)) = TYPE_NAMES.iter().find(|(n, _)| type_name.as_slice() == *n) else {
        return false;
    };
    let n = if ty == T_STRING { 0 } else { count };
    if !rest.starts_with(b"{") {
        return false;
    }
    split_token_delimited(&mut rest, b'{');
    if ty == T_STRING {
        let mut text = Vec::new();
        split_token_delimited_into(&mut rest, b'}', &mut text);
        ltrim(&mut text);
        rtrim(&mut text);
        if text.starts_with(b"\"") {
            // Right(size - 1).
            text.remove(0);
        }
        if text.ends_with(b"\"") {
            // Left(size - 1).
            text.pop();
        }
        value.set_val_string(&EngineString::from_str(&String::from_utf8_lossy(&text)));
        return true;
    }
    if n == 0 {
        match ty {
            T_FLOAT32 => value.set_val_float32(atof(&rest)),
            T_BOOL => {
                ltrim(&mut rest);
                make_lower(&mut rest);
                value.set_val_bool(rest.starts_with(b"true"));
            }
            T_UINT64 => {
                value.set_val_uint64(ato_uint64_hex(&rest));
            }
            T_SINT64 => {
                value.set_val_sint64(ato_uint64_hex(&rest).cast_signed());
            }
            T_UINTPTR => {
                value.set_val_uint64(ato_long_hex(&rest));
            }
            _ => {
                let x = convert_to_uint_ptr(&rest);
                match ty {
                    T_UINT8 => value.set_val_uint8(x.trunc::<u8>()),
                    T_SINT8 => value.set_val_sint8(x.trunc::<i8>()),
                    T_UINT16 => value.set_val_uint16(x.trunc::<u16>()),
                    T_SINT16 => value.set_val_sint16(x.trunc::<i16>()),
                    T_UINT32 => value.set_val_uint32(x.trunc::<u32>()),
                    _ => value.set_val_sint32(x.trunc::<i32>()),
                };
            }
        }
        return true;
    }
    let len = n as usize;
    match ty {
        T_BOOL => {
            make_lower(&mut rest);
            let mut b = vec![false; len];
            for e in &mut b {
                ltrim(&mut rest);
                *e = rest.starts_with(b"true");
                split_token_delimited(&mut rest, b',');
            }
            value.set_bool_values(&b);
        }
        T_UINT8 => {
            let a: Vec<u8> = (0..len).map(|_| next_uint(&mut rest).trunc::<u8>()).collect();
            value.set_uint8_values(&a);
        }
        T_SINT8 => {
            let a: Vec<i8> = (0..len).map(|_| next_uint(&mut rest).trunc::<i8>()).collect();
            value.set_sint8_values(&a);
        }
        T_UINT16 => {
            let a: Vec<u16> = (0..len).map(|_| next_uint(&mut rest).trunc::<u16>()).collect();
            value.set_uint16_values(&a);
        }
        T_SINT16 => {
            let a: Vec<i16> = (0..len).map(|_| next_uint(&mut rest).trunc::<i16>()).collect();
            value.set_sint16_values(&a);
        }
        T_UINT32 => {
            let a: Vec<u32> = (0..len).map(|_| next_uint(&mut rest).trunc::<u32>()).collect();
            value.set_uint32_values(&a);
        }
        T_SINT32 => {
            let a: Vec<i32> = (0..len).map(|_| next_uint(&mut rest).trunc::<i32>()).collect();
            value.set_sint32_values(&a);
        }
        T_UINT64 | T_SINT64 | T_UINTPTR => {
            let a: Vec<u64> = (0..len)
                .map(|_| {
                    ltrim(&mut rest);
                    let x = if ty == T_UINTPTR { ato_long_hex(&rest) } else { ato_uint64_hex(&rest) };
                    split_token_delimited(&mut rest, b',');
                    x
                })
                .collect();
            match ty {
                T_UINT64 => value.set_uint64_values(&a),
                T_UINTPTR => value.set_uint_ptr_values(&a.iter().map(|&x| x.trunc::<usize>()).collect::<Vec<usize>>()),
                _ => value.set_sint64_values(&a.iter().map(|&x| x.cast_signed()).collect::<Vec<i64>>()),
            }
        }
        _ => {
            // Float32: the first n-1 tokens end at ',', the last at '}'.
            let mut a = vec![0f32; len];
            let mut tok = Vec::new();
            for e in a.iter_mut().take(len - 1) {
                ltrim(&mut rest);
                split_token_delimited_into(&mut rest, b',', &mut tok);
                *e = atof(&tok);
            }
            ltrim(&mut rest);
            split_token_delimited_into(&mut rest, b'}', &mut tok);
            a[len - 1] = atof(&tok);
            value.set_float32_values(&a);
        }
    }
    true
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_convert_to_uint {
    /// Behaviour: an exemplar number above 32 bits keeps its low 32 bits.
    /// Why: the original's `strtoul` returns 64 bits and the caller stores the low 32. A host
    /// `strtoul` with a 32-bit `long` (Windows) stops at 0xFFFFFFFF.
    #[test]
    fn a_number_above_32_bits_keeps_its_low_bits() {
        assert_eq!(super::convert_to_uint_ptr(b"0x100000001"), 0x1_0000_0001);
        assert_eq!(super::convert_to_uint_ptr(b"4294967298"), 0x1_0000_0002);
    }
}
