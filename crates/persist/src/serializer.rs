use framework::cast::*;
use std::io;

/// Binary serialization of game objects to and from byte streams.
/// Uses fixed-size little-endian reads. Field names are debug labels and are not used at runtime by the binary reader.
pub struct PersistSerializer<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PersistSerializer<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { data: bytes, pos: 0 }
    }

    pub fn read_bool(&mut self) -> io::Result<bool> {
        self.read_u8().map(|v| v != 0)
    }

    pub fn read_u8(&mut self) -> io::Result<u8> {
        if self.pos >= self.data.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of data"));
        }
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    pub fn read_i8(&mut self) -> io::Result<i8> {
        self.read_u8().map(u8::cast_signed)
    }

    pub fn read_u16(&mut self) -> io::Result<u16> {
        self.ensure(2)?;
        let v = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }

    pub fn read_i16(&mut self) -> io::Result<i16> {
        self.read_u16().map(u16::cast_signed)
    }

    pub fn read_u32(&mut self) -> io::Result<u32> {
        self.ensure(4)?;
        let v = u32::from_le_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }

    pub fn read_i32(&mut self) -> io::Result<i32> {
        self.read_u32().map(u32::cast_signed)
    }

    pub fn read_u64(&mut self) -> io::Result<u64> {
        self.ensure(8)?;
        let v = u64::from_le_bytes(self.data[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(v)
    }

    pub fn read_i64(&mut self) -> io::Result<i64> {
        self.read_u64().map(u64::cast_signed)
    }

    pub fn read_f32(&mut self) -> io::Result<f32> {
        self.read_u32().map(f32::from_bits)
    }

    pub fn read_f64(&mut self) -> io::Result<f64> {
        self.read_u64().map(f64::from_bits)
    }

    /// Read a length-prefixed string: a u32 length followed by that many characters.
    pub fn read_string(&mut self) -> io::Result<String> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn read_bytes(&mut self, len: usize) -> io::Result<&'a [u8]> {
        self.ensure(len)?;
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    /// Read an array of typed values. The count usually comes from the data itself, so it is checked
    /// against the bytes left before anything is reserved.
    pub fn read_u32_array(&mut self, count: usize) -> io::Result<Vec<u32>> {
        self.ensure(count.saturating_mul(4))?;
        let mut v = Vec::with_capacity(count);
        for _ in 0..count {
            v.push(self.read_u32()?);
        }
        Ok(v)
    }

    pub fn read_f32_array(&mut self, count: usize) -> io::Result<Vec<f32>> {
        self.ensure(count.saturating_mul(4))?;
        let mut v = Vec::with_capacity(count);
        for _ in 0..count {
            v.push(self.read_f32()?);
        }
        Ok(v)
    }

    pub fn skip(&mut self, n: usize) -> io::Result<()> {
        self.ensure(n)?;
        self.pos += n;
        Ok(())
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Fails when fewer than `n` bytes are left. Compares against the remaining length, so a huge `n`
    /// taken from corrupt data cannot overflow the position arithmetic.
    fn ensure(&self, n: usize) -> io::Result<()> {
        if n > self.remaining() { Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of data")) } else { Ok(()) }
    }
}

/// Writer counterpart — builds a LE binary buffer.
pub struct PersistWriter {
    buf: Vec<u8>,
}

impl PersistWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self { buf: Vec::with_capacity(cap) }
    }

    pub fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_i8(&mut self, v: i8) {
        self.buf.push(v.cast_unsigned());
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    pub fn write_f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    /// Write a length-prefixed string (u32 length + chars).
    pub fn write_string(&mut self, s: &str) {
        self.write_u32(s.len().trunc::<u32>());
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

impl Default for PersistWriter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
