//! Reads an exemplar record in text form, one `key = value` pair per line.
//! Inherited divergence: the framework's [`EngineString`] stores a `String`, so bytes that are not UTF-8 become U+FFFD when copied into the key and the value.

use framework::EngineString;

use crate::db_segment_packed_file::SerialRecord;
use framework::cast::*;

/// `ExemplarReader`: the whole record is a vector of bytes, and the cursor and end are indices
/// into that vector in place of pointers. The record is in `data`, the cursor in `cur`,
/// and the end in `end`.
pub struct ExemplarReader {
    /// The whole record, as a vector of bytes.
    pub data: Vec<u8>,
    /// Read position (the cursor), as an index into the record.
    pub cur: usize,
    /// End of the text, as an index into the record.
    pub end: usize,
}

/// `memchr` em `data[from..to]`: índice absoluto do byte.
fn memchr(bytes: &[u8], from: usize, to: usize, byte: u8) -> Option<usize> {
    bytes[from..to].iter().position(|&b| b == byte).map(|i| from + i)
}

/// Replaces the contents of the string with the given bytes.
fn assign(s: &mut EngineString, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    s.copy_from(&EngineString::from_str(&text));
}

impl ExemplarReader {
    /// Buffers the whole record as text: the size is the record's total size minus its current position, truncated to 32 bits, and the buffer is zero-filled.
    /// The cursor starts at the beginning of the buffer and the end is set to the end of the buffer.
    /// The record's data is read into the buffer in one call, and that call's return value is ignored.
    pub fn new(record: &dyn SerialRecord) -> Self {
        let size = record.get_size().wrapping_sub(record.get_position());
        let mut data = vec![0u8; size as usize];
        let len = data.len().trunc::<u32>();
        record.get_field_uint8(&mut data, len);
        let end = data.len();
        Self { data, cur: 0, end }
    }

    /// Returns the next `key=value` entry, with both sides trimmed of whitespace. Empty lines are skipped, and a trailing `\r` is removed from each line.
    /// The cursor advances past a line before looking for the `=`, so a line without `=` returns false and is consumed.
    /// Returns `None` at the end of the text.
    pub fn data_entry(&mut self) -> Option<(EngineString, EngineString)> {
        let end = self.end;
        let mut cur = self.cur;
        if cur == end {
            return None;
        }
        loop {
            let (mut line_end, next) = match memchr(&self.data, cur, end, b'\n') {
                Some(nl) => (nl, nl + 1),
                None => (end, end),
            };
            self.cur = next;
            if line_end > cur && self.data[line_end - 1] == b'\r' {
                line_end -= 1;
            }
            if line_end > cur {
                let eq = memchr(&self.data, cur, line_end, b'=')?;
                let mut key = EngineString::new();
                let mut value = EngineString::new();
                assign(&mut key, &self.data[cur..eq]);
                key.trim();
                assign(&mut value, &self.data[eq + 1..line_end]);
                value.trim();
                return Some((key, value));
            }
            if next == end {
                return None;
            }
            cur = next;
        }
    }
}
