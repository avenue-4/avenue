use framework::cast::*;
use std::io;

/// Record handle for typed field access over raw bytes, as returned when a record is opened or created.
/// Supports reading and writing individual typed fields sequentially.
/// String payload as stored in a record: 8-bit bytes (kept as-is) or UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldString {
    Bytes(Vec<u8>),
    Utf16(Vec<u16>),
}

impl FieldString {
    /// UTF-8 bytes pass through; anything else is read as Latin-1 so no byte is lost.
    pub fn to_string_lossless(&self) -> String {
        match self {
            FieldString::Bytes(b) => match std::str::from_utf8(b) {
                Ok(s) => s.to_owned(),
                Err(_) => b.iter().map(|&c| c as char).collect(),
            },
            FieldString::Utf16(u) => String::from_utf16_lossy(u),
        }
    }
}

pub struct SerialRecord {
    data: Vec<u8>,
    pos: usize,
}

impl SerialRecord {
    pub fn from_data(bytes: Vec<u8>) -> Self {
        Self { data: bytes, pos: 0 }
    }

    pub fn new_writer() -> Self {
        Self { data: Vec::new(), pos: 0 }
    }

    /// Fails when fewer than `n` bytes are left. Compares against the remaining length, so a huge `n`
    /// taken from corrupt data cannot overflow the position arithmetic.
    fn check_read(&self, n: usize) -> io::Result<()> {
        if n > self.remaining() {
            Err(io::Error::new(io::ErrorKind::UnexpectedEof, "read past end of record"))
        } else {
            Ok(())
        }
    }

    pub fn get_u8(&mut self) -> io::Result<u8> {
        self.check_read(1)?;
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    pub fn get_i8(&mut self) -> io::Result<i8> {
        self.get_u8().map(u8::cast_signed)
    }

    pub fn get_u16(&mut self) -> io::Result<u16> {
        self.check_read(2)?;
        let v = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }

    pub fn get_i16(&mut self) -> io::Result<i16> {
        self.get_u16().map(u16::cast_signed)
    }

    pub fn get_u32(&mut self) -> io::Result<u32> {
        self.check_read(4)?;
        let v = u32::from_le_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }

    pub fn get_i32(&mut self) -> io::Result<i32> {
        self.get_u32().map(u32::cast_signed)
    }

    pub fn get_u64(&mut self) -> io::Result<u64> {
        self.check_read(8)?;
        let v = u64::from_le_bytes(self.data[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(v)
    }

    pub fn get_i64(&mut self) -> io::Result<i64> {
        self.get_u64().map(u64::cast_signed)
    }

    pub fn get_f32(&mut self) -> io::Result<f32> {
        self.get_u32().map(f32::from_bits)
    }

    pub fn get_f64(&mut self) -> io::Result<f64> {
        self.get_u64().map(f64::from_bits)
    }

    pub fn get_bool(&mut self) -> io::Result<bool> {
        self.get_u8().map(|v| v != 0)
    }

    /// Reads a string field. The u32 prefix holds the character count in its low 24 bits; a high byte of 0x10 marks UTF-16.
    pub fn get_string_raw(&mut self) -> io::Result<FieldString> {
        let Ok(prefix) = self.get_u32() else {
            let rest = self.data[self.pos..].to_vec();
            self.pos = self.data.len();
            return Ok(FieldString::Bytes(rest));
        };
        let hi = prefix >> 24;
        if hi | 0x10 != 0x10 {
            // Not a length prefix: the original rewinds and takes the record as text.
            self.pos -= 4;
            let rest = self.data[self.pos..].to_vec();
            self.pos = self.data.len();
            return Ok(FieldString::Bytes(rest));
        }
        let count = (prefix & 0xFF_FFFF) as usize;
        if count > 200_000 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "string field longer than 200000"));
        }
        let wide = hi == 0x10;
        let bytes = self.get_bytes(if wide { count * 2 } else { count })?;
        // An 8-bit field whose second byte is 0 is also taken as UTF-16.
        if wide || (bytes.len() >= 2 && bytes[1] == 0) {
            let units = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return Ok(FieldString::Utf16(units));
        }
        Ok(FieldString::Bytes(bytes))
    }

    pub fn get_string(&mut self) -> io::Result<String> {
        Ok(self.get_string_raw()?.to_string_lossless())
    }

    pub fn get_bytes(&mut self, n: usize) -> io::Result<Vec<u8>> {
        self.check_read(n)?;
        let bytes = self.data[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(bytes)
    }

    pub fn set_u8(&mut self, v: u8) {
        self.data.push(v);
        self.pos = self.data.len();
    }

    pub fn set_i8(&mut self, v: i8) {
        self.set_u8(v.cast_unsigned());
    }

    pub fn set_u16(&mut self, v: u16) {
        self.data.extend_from_slice(&v.to_le_bytes());
        self.pos = self.data.len();
    }

    pub fn set_i16(&mut self, v: i16) {
        self.set_u16(v.cast_unsigned());
    }

    pub fn set_u32(&mut self, v: u32) {
        self.data.extend_from_slice(&v.to_le_bytes());
        self.pos = self.data.len();
    }

    pub fn set_i32(&mut self, v: i32) {
        self.set_u32(v.cast_unsigned());
    }

    pub fn set_u64(&mut self, v: u64) {
        self.data.extend_from_slice(&v.to_le_bytes());
        self.pos = self.data.len();
    }

    pub fn set_i64(&mut self, v: i64) {
        self.set_u64(v.cast_unsigned());
    }

    pub fn set_f32(&mut self, v: f32) {
        self.set_u32(v.to_bits());
    }

    pub fn set_f64(&mut self, v: f64) {
        self.set_u64(v.to_bits());
    }

    pub fn set_bool(&mut self, v: bool) {
        self.set_u8(u8::from(v));
    }

    /// Write a length-prefixed string (u32 length, then u8 chars).
    pub fn set_string(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.set_u32(bytes.len().trunc::<u32>());
        self.data.extend_from_slice(bytes);
        self.pos = self.data.len();
    }

    pub fn set_bytes(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
        self.pos = self.data.len();
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn seek(&mut self, pos: usize) -> io::Result<()> {
        if pos > self.data.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek past end of record"));
        }
        self.pos = pos;
        Ok(())
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

#[cfg(test)]
mod tests;
