//! The record streams that the serializers read and write: a DBPF record opened for reading, or a record being written.
//! Serializers reach the record through two interfaces that share one position: the stream read/write interface, and a persist-record interface offering field-based reads, size and seek.
//! Reads are all-or-nothing: a void field read fails without reading anything when `pos + n > size` (signed 32-bit sum).
//! The field-based u32 read ignores that failure and leaves the output untouched, while the stream `get_u32` returns false.
//! Seeking succeeds only when `pos < size`, so seeking fails on an empty record.
//! Records are little-endian, with no byte swapping.
//! Strings are written as a u32 length followed by the bytes; see [`RecordReader::get_gz_str`] for reading.

/// The longest accepted string is 200000; longer ones fail.
use framework::cast::*;
pub const MAX_STRING_LENGTH: u32 = 200_000;
/// The high byte of the length prefix is a flag: 0x00 means 8-bit characters, and 0x10 marks UTF-16.
pub const WIDE_STRING_FLAG: u32 = 0x10;

/// A record opened for reading.
pub struct RecordReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> RecordReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { data: bytes, pos: 0 }
    }

    /// `GetSize()`.
    pub fn size(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }

    /// `GetPosition()`.
    pub fn position(&self) -> u32 {
        self.pos.trunc::<u32>()
    }

    /// SeekAbsolute(pos): only when `pos < size`.
    pub fn seek_absolute(&mut self, pos: u32) -> bool {
        if (pos as usize) < self.data.len() {
            self.pos = pos as usize;
            true
        } else {
            false
        }
    }

    /// Fills `dst` all or nothing: if the read cannot complete, nothing is consumed.
    pub fn get_void(&mut self, dst: &mut [u8]) -> bool {
        let n = dst.len();
        if self.pos + n > self.data.len() {
            return false;
        }
        dst.copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        true
    }

    /// Reads an unsigned 8-bit value.
    pub fn get_u8(&mut self) -> Option<u8> {
        let mut b = [0u8; 1];
        self.get_void(&mut b).then_some(b[0])
    }

    /// Reads an unsigned 16-bit value.
    pub fn get_u16(&mut self) -> Option<u16> {
        let mut b = [0u8; 2];
        self.get_void(&mut b).then(|| u16::from_le_bytes(b))
    }

    /// Reads an unsigned 32-bit value.
    pub fn get_u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.get_void(&mut b).then(|| u32::from_le_bytes(b))
    }

    /// Reads a 32-bit float.
    pub fn get_f32(&mut self) -> Option<f32> {
        self.get_u32().map(f32::from_bits)
    }

    /// Reads a string whose u32 prefix holds the length in its low 24 bits and a flag in its high byte: 0x00 means 8-bit characters, 0x10 means UTF-16 units, converted to bytes by [`utf16_units_to_bytes`]. Lengths above 200000 fail.
    /// If the prefix cannot be read, every remaining byte is appended.
    /// If the high byte is any other value, the string is re-read from the prefix position, one byte at a time for as many bytes as the record size reports; past the end, the failed reads append the last byte again.
    /// Deviation: an 8-bit string whose second byte is 0 is treated as UTF-16 with `len` units even though only `len` bytes were read. Here only the `len / 2` units actually read are converted, rather than reading past the available data.
    pub fn get_gz_str(&mut self) -> Option<Vec<u8>> {
        let Some(prefix) = self.get_u32() else {
            let rest = self.data[self.pos..].to_vec();
            self.pos = self.data.len();
            return Some(rest);
        };
        let hi = prefix >> 24;
        if hi | WIDE_STRING_FLAG != WIDE_STRING_FLAG {
            let n = self.size();
            self.pos -= 4; // SeekRelative(-4)
            let mut out = Vec::with_capacity(n as usize);
            let mut c = 0u8;
            for _ in 0..n {
                if let Some(b) = self.get_u8() {
                    c = b;
                }
                out.push(c);
            }
            return Some(out);
        }
        let len = prefix & 0x00FF_FFFF;
        if len > MAX_STRING_LENGTH {
            return None;
        }
        let wide = hi == WIDE_STRING_FLAG;
        let nbytes = (len << u32::from(wide)) as usize;
        let mut buf = vec![0u8; nbytes];
        if nbytes != 0 && !self.get_void(&mut buf) {
            return None;
        }
        if (nbytes >= 2 && buf[1] == 0) || wide {
            let units: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return Some(utf16_units_to_bytes(&units));
        }
        Some(buf)
    }
}

/// Converts UTF-16 units to UTF-8. Each 16-bit unit is encoded on its own as 1, 2 or 3 bytes, NUL included; surrogates are neither paired nor replaced, so D800 DC00 becomes ED A0 80 ED B0 80. The result is stored as raw bytes.
pub fn utf16_units_to_bytes(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len() * 3);
    for &u in units {
        let u = u32::from(u);
        if u < 0x80 {
            out.push(u.trunc::<u8>());
        } else if u < 0x800 {
            out.push(0xC0 | (u >> 6).trunc::<u8>());
            out.push(0x80 | (u & 0x3F) as u8);
        } else {
            out.push(0xE0 | (u >> 12).trunc::<u8>());
            out.push(0x80 | ((u >> 6) & 0x3F) as u8);
            out.push(0x80 | (u & 0x3F) as u8);
        }
    }
    out
}

/// A record being written (OStream).
#[derive(Default)]
pub struct RecordWriter {
    pub data: Vec<u8>,
}

impl RecordWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SetVoid` / `SetFieldVoid`.
    pub fn set_void(&mut self, b: &[u8]) -> bool {
        self.data.extend_from_slice(b);
        true
    }

    pub fn set_u8(&mut self, v: u8) -> bool {
        self.set_void(&[v])
    }

    pub fn set_u16(&mut self, v: u16) -> bool {
        self.set_void(&v.to_le_bytes())
    }

    pub fn set_u32(&mut self, v: u32) -> bool {
        self.set_void(&v.to_le_bytes())
    }

    pub fn set_f32(&mut self, v: f32) -> bool {
        self.set_void(&v.to_bits().to_le_bytes())
    }

    /// `SetStr` = `SetFieldString`: u32 length, then the bytes.
    pub fn set_gz_str(&mut self, s: &[u8]) -> bool {
        self.set_u32(s.len().trunc::<u32>()) && self.set_void(s)
    }
}

#[cfg(test)]
mod tests;
