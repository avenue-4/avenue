//! Framework string helpers the sound code calls, ported from the binary
//! (the framework crate does not have them yet).

/// Parses the string as an unsigned integer. The base is 16 if it starts with "0x"/"0X", or if a hex letter appears before the first character that is neither a digit nor a hex letter (scanning from the first character and stopping at NUL). Otherwise the base is 10.
/// The value is parsed with `strtoul`, and its 64-bit result is truncated to 32 bits by the callers.
use framework::cast::*;
pub fn convert_to_uint_ptr(s: &str) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s.as_bytes())
}

/// The 32-bit value the callers keep (`int v = ConvertToUintPtrA(...)`).
pub fn convert_to_uint32(s: &str) -> u32 {
    convert_to_uint_ptr(s).trunc::<u32>()
}

/// strtoul(s, NULL, base) of libc (base 10 or 16): leading white space, an
/// optional sign, an optional "0x" when base is 16; stops at the first
/// invalid digit; `ULONG_MAX` on overflow; a '-' negates in unsigned.
pub fn strtoul(b: &[u8], base: u32) -> u64 {
    av_core::cstr::strtoul(b, base).0
}

/// Skips leading white space and an optional "0x"/"0X" prefix, then reads at most 8 hex digits, stopping at the first non-hex character, into a 32-bit value.
pub fn atouint32_hex(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut p = 0;
    while p < b.len() && matches!(b[p], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    let skip = if b.get(p) == Some(&b'0') && b.get(p + 1).map(|c| c | 0x20) == Some(b'x') { 2 } else { 0 };
    let mut v: u32 = 0;
    for k in 0..8 {
        let Some(&c) = b.get(p + skip + k) else { break };
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        v = v.wrapping_mul(16).wrapping_add(u32::from(d));
    }
    v
}

/// The application directory of the file system (`rz_adir`), with its trailing separator, as a
/// service of the sound registry: [`crate::ids::SERVICE_FILESYSTEM`] keyed by this type (the
/// plain `String` under the same id is the data directory, `rz_ddir`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDirectory(pub String);

/// `ADir()`: the application directory; empty without a file system.
pub fn adir() -> String {
    crate::com::get_service::<AppDirectory>(crate::ids::SERVICE_FILESYSTEM).map_or_default(|d| d.0)
}

/// The data directory (`rz_ddir`); empty without a file system.
pub fn ddir() -> String {
    crate::com::get_service::<String>(crate::ids::SERVICE_FILESYSTEM).unwrap_or_default()
}

/// Resolves the name on Mac, where the drive part is always empty. The name is always expanded with [`framework::file::fullpath_in`] relative to `base` (260-byte limit), then upper-cased.
/// If expansion fails (the result would be 260 bytes or more, or a ".." goes above the root), the name is kept as given.
pub fn hit_fullpath_upper(name: &str, base: &str) -> String {
    let b = name.as_bytes();
    let b = b.iter().position(|&c| c == 0).map_or(b, |n| &b[..n]);
    let mut s = match framework::file::fullpath_in(b, Some(260), base.as_bytes()) {
        // The cuts are at '/' bytes, so a UTF-8 name stays UTF-8.
        Some(full) => String::from_utf8_lossy(&full).into_owned(),
        None => name.to_string(),
    };
    s.make_ascii_uppercase();
    s
}

#[cfg(test)]
mod tests;
