//! Reads and writes the comma-separated "TKDT" text that every shipped track definition (type `0x0B8D821A` in Sound.dat) is stored in.
//!
//! # Record layout
//!
//! ```text
//! ["2DKT" u32:len]  "TKDT" "," version "," "," f0 "," f1 "," … "," "ETKD"
//! ```
//!
//! The reader takes the record's size `n` and makes an `n`-byte zeroed buffer, then reads a u32. When that u32 equals `n - 4` (a bare length prefix) it reads a second u32 and uses it as `n`. It then reads `n - 4` bytes into the buffer. If the last u32 read was "2DKT", the text starts 8 bytes in (after the length and "TKDT"); otherwise it starts at 0, since the "TKDT" u32 is already consumed whatever its 4 bytes are. The text runs to the first NUL. When `n - 4` would wrap below zero (records shorter than 4 bytes, and records of 4 to 7 bytes whose first u32 equals size - 4, such as "00 00 00 00" or "01 00 00 00 61"), the signed bound test in the field reader passes and would copy ~4 GB, crashing. Here nothing is read and the text is empty. Tokens are cut at commas; once no comma is left, an empty token is returned, so the trailing "ETKD" is never read.
//!
//! Tokens: t0 = "" (rest of "TKDT,"), t1 = version (parsed as an unsigned integer), t2 = ignored, then the fields below. A field is stored (as a u32 parsed from its token) only when its token is not empty, except:
//! - field 0 (`0xFFAEC905`): when it equals the resource's own instance id, the read fails (returns false and stores nothing else);
//! - field 5 (`0xFF706616`) exists only when version != 0. For version 0 it is not consumed at all, so every later field shifts left by one;
//! - field 8 (`0xFF891EAA`) is always stored: the token when it is not empty and converts to a non-zero value, otherwise a default chosen by field 6 (`0xFFCC156F`). The default is `0x7DCDED3D` when field 6 was stored with a non-zero value, and `0x7DCDED2D` otherwise (the converted value is what gets tested). These are the ids the 2D and 3D default semaphores are built with. Field 8 is the track's semaphore, and a non-zero field 6 selects the 3D default;
//! - fields 21..26 exist only when version >= 2 (unsigned compare).
//!
//! The writer emits `"TKDT,2,,"`, then for each of the 27 fields either the value formatted as a decimal number or a bare `,` when the value is absent, then `"ETKD"`. It is written as one block with no "2DKT" header and no NUL, and it always succeeds. Values are held as 32-bit unsigned and zero-extended, so a field is never printed as a negative number.
//!
//! Shipped data (Sound.dat): 869 records, 436 with the "2DKT"+length header and 433 without, all version 2, none referring to itself. The writer reproduces 263 of the 433 bare ones byte for byte. The others have field 8 in decimal, or a negative field 19 such as "-3", which reads as 0xFFFFFFFD and is written back as "4294967293". The 2DKT records lose their header. Both directions are verified on every record by `tests/hitres_roundtrip.rs`.

use crate::property_set::PropertySet;

use super::any::{self, AnyValue};
use super::stream::{RecordReader, RecordWriter};
use super::text::{c_str, convert_to_u32, split_token};

/// The "2DKT" magic read as a little-endian u32 (the reader compares against 0x544B4432).
pub const MAGIC_2DKT: u32 = 0x544B_4432;

/// How `Write_OldFormat` prints a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    /// "0x%08lx,"
    Hex,
    /// "%ld,"
    Dec,
}

/// The 27 fields in record order: property id and `Write_OldFormat` format
/// (ids from the `SetValue` calls of `ReadLegacyFormat` and the Value calls of
/// `Write_OldFormat`, which use the same order).
pub const FIELDS: [(u32, Fmt); 27] = [
    (0xFFAE_C905, Fmt::Hex), // 0  -5322491 (patch, see cHitTrackPlayer "SetPatch"); == own instance -> fail
    (0xFF5F_15E1, Fmt::Hex), // 1  -10545695 (track data entry point)
    (0xFF4D_CD0D, Fmt::Dec), // 2  -11678451
    (0xFF05_0A94, Fmt::Dec), // 3  -16446828
    (0xFFB0_333D, Fmt::Dec), // 4  -5229763
    (0xFF70_6616, Fmt::Dec), // 5  -9411050 (version != 0 only)
    (0xFFCC_156F, Fmt::Dec), // 6  -3402385 (selects the default of field 8)
    (0xFFCC_3B29, Fmt::Dec), // 7  -3392727
    (0xFF89_1EAA, Fmt::Hex), // 8  -7790934 (always stored, default 0x7DCDED2D/0x7DCDED3D)
    (0xFFAE_9DDB, Fmt::Dec), // 9  -5333541
    (0xFFF7_B8DF, Fmt::Dec), // 10 -542497
    (0xFF90_AAC8, Fmt::Dec), // 11 -7296312
    (0xFF3C_2160, Fmt::Hex), // 12 -12836512
    (0xFFD7_EE4D, Fmt::Hex), // 13 -2625971
    (0xFF59_FDD8, Fmt::Hex), // 14 -10879528
    (0xFF2D_7CD1, Fmt::Hex), // 15 -13796143
    (0xFF02_46FE, Fmt::Dec), // 16 -16627970
    (0xFFFF_4E79, Fmt::Dec), // 17 -45447
    (0xFF59_5FFD, Fmt::Dec), // 18 -10919939
    (0xFF8D_CFD8, Fmt::Dec), // 19 -7483432
    (0xFF69_510B, Fmt::Dec), // 20 -9875189
    (0xFF09_9DB2, Fmt::Dec), // 21 -16147022 (version >= 2 only, 21..26)
    (0xFF53_DBF3, Fmt::Dec), // 22 -11281421
    (0xFF3E_C880, Fmt::Dec), // 23 -12662656
    (0xFF47_F685, Fmt::Dec), // 24 -12061051
    (0xFFCA_A344, Fmt::Dec), // 25 -3497148
    (0xFF30_3B1B, Fmt::Dec), // 26 -13616357
];

/// Field 0: compared with the resource's instance id.
pub const PROP_PATCH: u32 = FIELDS[0].0;
/// Field 5: only read for version != 0.
pub const PROP_V1_FIELD: u32 = FIELDS[5].0;
/// Field 6: whether it was stored selects the default of field 8.
pub const PROP_DEFAULT_SELECTOR: u32 = FIELDS[6].0;
/// Field 8: always stored.
pub const PROP_ALWAYS: u32 = FIELDS[8].0;
/// Default of field 8 when field 6 was not stored.
pub const DEFAULT_WITHOUT_SELECTOR: u32 = 0x7DCD_ED2D;
/// Default of field 8 when field 6 was stored.
pub const DEFAULT_WITH_SELECTOR: u32 = 0x7DCD_ED3D;

/// The text `ReadLegacyFormat` tokenizes (header handling described in the
/// module doc), up to its first NUL.
pub fn legacy_text(record: &[u8]) -> Vec<u8> {
    let mut rec = RecordReader::new(record);
    let mut size = rec.size();
    // Buffer of `size` NUL bytes.
    let mut buf = vec![0u8; size as usize];
    let mut tmp: u32 = 0;
    if let Some(v) = rec.get_u32() {
        tmp = v;
    }
    let first = tmp;
    if first == size.wrapping_sub(4) {
        if let Some(v) = rec.get_u32() {
            tmp = v;
        }
        size = first;
    }
    let n = size.wrapping_sub(4);
    // GetFieldVoid(buf, n). n wraps when size < 4, or when 4 <= size < 8
    // and the first u32 was size - 4: the original then copies ~4 GB
    // (undefined behaviour, it crashes); here the read just fails.
    if (n as usize) <= buf.len() {
        let _ = rec.get_void(&mut buf[..n as usize]);
    }
    let start = if tmp == MAGIC_2DKT { 8 } else { 0 };
    c_str(buf.get(start..).unwrap_or(&[])).to_vec()
}

/// ReadLegacyFormat(stream) for the resource whose instance id is
/// `instance`. Returns false only when field 0 equals `instance`.
pub fn read_legacy_format(set: &PropertySet, instance: u32, text: &[u8]) -> bool {
    let mut line = legacy_text(text);
    let mut next = || split_token(&mut line, b",");
    let set_u32 = |key: u32, v: u32| {
        any::set_value(set, key, &AnyValue::Uint32(v));
    };
    // Stores the field when its token is not empty; returns whether it did.
    let field = |key: u32, next: &mut dyn FnMut() -> Vec<u8>| -> Option<u32> {
        let tok = next();
        if tok.is_empty() {
            return None;
        }
        let v = convert_to_u32(&tok);
        set_u32(key, v);
        Some(v)
    };

    let _ = next(); // t0: what is left of "TKDT,"
    let version = convert_to_u32(&next()); // t1
    let _ = next(); // t2 (looked up and dropped)

    // Field 0: the patch; equal to the own instance id -> failure.
    let tok = next();
    if !tok.is_empty() {
        let v = convert_to_u32(&tok);
        if v == instance {
            return false;
        }
        set_u32(FIELDS[0].0, v);
    }
    field(FIELDS[1].0, &mut next);
    field(FIELDS[2].0, &mut next);
    field(FIELDS[3].0, &mut next);
    field(FIELDS[4].0, &mut next);
    if version != 0 {
        field(FIELDS[5].0, &mut next);
    }
    // Field 6 selects the default of field 8 (the converted value is tested, which is 0 when the token was empty).
    let selector = field(FIELDS[6].0, &mut next).unwrap_or(0);
    let mut default_value = if selector == 0 { DEFAULT_WITHOUT_SELECTOR } else { DEFAULT_WITH_SELECTOR };
    field(FIELDS[7].0, &mut next);
    // Field 8: a non-empty, non-zero token replaces the default; always stored.
    let tok = next();
    if !tok.is_empty() {
        let v = convert_to_u32(&tok);
        if v != 0 {
            default_value = v;
        }
    }
    set_u32(FIELDS[8].0, default_value);
    for (key, _) in &FIELDS[9..21] {
        field(*key, &mut next);
    }
    if version >= 2 {
        for (key, _) in &FIELDS[21..27] {
            field(*key, &mut next);
        }
    }
    true
}

/// `Write_OldFormat(stream)`: the bytes written (the original always
/// returns true).
pub fn write_old_format(set: &PropertySet) -> Vec<u8> {
    let mut s: Vec<u8> = b"TKDT,2,".to_vec();
    s.extend_from_slice(b","); // sComma
    for (key, fmt) in FIELDS {
        match any::value_u32(set, key) {
            None => s.extend_from_slice(b","),
            Some(v) => {
                let t = match fmt {
                    Fmt::Hex => format!("0x{v:08x},"),
                    Fmt::Dec => format!("{v},"),
                };
                s.extend_from_slice(t.as_bytes());
            }
        }
    }
    s.extend_from_slice(b"ETKD"); // sEndString
    let mut w = RecordWriter::new();
    w.set_void(&s);
    w.data
}

#[cfg(test)]
mod tests;
