//! Font files may be stored encrypted. Every file opened through this stream is checked for a header that starts with the magic bytes "MXFN" (0x4D58464E, compared big-endian). Files with that header are decrypted on the fly as they are read.
//! The header is 9 bytes:
//! - bytes 0..4: the magic 0x4D58464E ("MXFN"), read big-endian
//! - bytes 4..8: the encrypted length, read big-endian and sign-extended to 64 bits
//! - byte 8: the XOR key
//!   The data starts at offset 9, but the stream keeps reporting the whole file size, which is taken before the header is read.
//!   A read at stream position `pos` seeks to `pos + 9` and XORs the first `min(count, length - pos)` bytes of the destination when `pos + 9` is below `length`. All of these comparisons are unsigned 64-bit.
//!   Files without the magic (or shorter than 10 bytes) are read as is.

use framework::cast::*;
use std::io;
use std::path::Path;

/// "MXFN" read as a big-endian u32.
pub const MXF_MAGIC: u32 = 0x4D58_464E;
/// Size of the MXFN header: where the font data starts.
pub const MXF_HEADER_SIZE: u64 = 9;

/// An open font file as `FT_New_Stream` sets it up.
#[derive(Clone)]
pub struct FontStream {
    data: Vec<u8>,
    /// T305.f8: 9 for MXFN files, 0 otherwise.
    offset: u64,
    /// T305.f10: encrypted length (sign-extended).
    length: u64,
    /// T305.f18: XOR key.
    key: u8,
}

impl FontStream {
    /// `FT_New_Stream` on a file.
    pub fn open(path: impl AsRef<Path>) -> io::Result<FontStream> {
        Ok(Self::from_bytes(std::fs::read(path)?))
    }

    /// `FT_New_Stream` on bytes already read from a file.
    pub fn from_bytes(bytes: Vec<u8>) -> FontStream {
        let mut s = FontStream { data: bytes, offset: 0, length: 0, key: 0 };
        if s.data.len() >= 10 {
            let d = &s.data;
            let magic = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
            if magic == MXF_MAGIC {
                s.offset = MXF_HEADER_SIZE;
                s.length = i64::from(i32::from_be_bytes([d[4], d[5], d[6], d[7]])).cast_unsigned();
                s.key = d[8];
            }
        }
        s
    }

    /// stream->size: the size of the whole file, header included.
    pub fn size(&self) -> u64 {
        self.data.len() as u64
    }

    pub fn is_mxf(&self) -> bool {
        self.offset != 0
    }

    pub fn key(&self) -> u8 {
        self.key
    }

    /// `ft_io_stream`: reads up to `buf.len()` bytes at stream position
    /// `pos`; returns how many bytes the file had (fread's result).
    pub fn read(&self, pos: u64, buf: &mut [u8]) -> usize {
        let at = pos.wrapping_add(self.offset);
        let n = if at < self.size() { (buf.len() as u64).min(self.size() - at).wrap::<usize>() } else { 0 };
        buf[..n].copy_from_slice(&self.data[at.wrap::<usize>()..at.wrap::<usize>() + n]);
        if at >= self.length {
            return n;
        }
        let xored = self.offset.wrapping_sub(at).wrapping_add(self.length).min(buf.len() as u64).wrap::<usize>();
        for b in &mut buf[..xored] {
            *b ^= self.key;
        }
        n
    }

    /// `FT_Seek_Stream` + `FT_Access_Frame`: `count` bytes at `pos`, or
    /// `FT_Err_Invalid_Stream_Operation` when the read comes back short (a
    /// stream with a read callback accepts any seek).
    pub fn frame(&self, pos: u64, count: usize) -> Result<Vec<u8>, i32> {
        let mut v = vec![0u8; count];
        if self.read(pos, &mut v) < count {
            return Err(super::ft::outline::err::INVALID_STREAM_OPERATION);
        }
        Ok(v)
    }

    /// The whole decrypted stream as `FreeType` sees it when reading it
    /// from start to end in one call.
    pub fn decrypted(&self) -> Vec<u8> {
        let mut v = vec![0u8; self.size().wrap::<usize>()];
        let n = self.read(0, &mut v);
        v.truncate(n);
        v
    }
}

/// Glue that lets `FreeType` 2.13 (used for the Type 1 parser) read a font
/// through [`FontStream::read`] instead of its own file stream.
pub(crate) mod ft213 {
    use super::FontStream;
    use framework::cast::*;
    use freetype::ffi as sys;
    use std::os::raw::{c_uchar, c_ulong};

    extern "C" fn io(stream: sys::FT_Stream, offset: c_ulong, buffer: *mut c_uchar, count: c_ulong) -> c_ulong {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // FreeType callback: descriptor deref and the read buffer under one contract
        // SAFETY: descriptor.pointer is the FontStream boxed by `new_rec`,
        // alive until `close` runs; FreeType passes a `buffer` of `count` writable bytes.
        unsafe {
            let fs = &*((*stream).descriptor as *const FontStream);
            if count == 0 {
                // A seek: FreeType wants 0 for success.
                return 0;
            }
            let buf = std::slice::from_raw_parts_mut(buffer, count.wrap::<usize>());
            // `c_ulong` is 32 bits on Windows and 64 on macOS and Linux; the result never exceeds `count`.
            fs.read(offset.wrap::<u64>(), buf).trunc::<c_ulong>()
        }
    }

    extern "C" fn close(stream: sys::FT_Stream) {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "the descriptor is read, freed and cleared as one teardown"
        )]
        // SAFETY: undoes the Box::into_raw of `new_rec`; `stream` is the live record FreeType is closing, and the
        // descriptor is cleared after the free so it cannot be freed twice.
        unsafe {
            let p = (*stream).descriptor.cast::<FontStream>();
            if !p.is_null() {
                drop(Box::from_raw(p));
                (*stream).descriptor = std::ptr::null_mut();
            }
        }
    }

    /// A heap `FT_StreamRec` reading `fs`. `FreeType` calls `close` when the
    /// face is done; the record itself must outlive the face.
    // Callers outside this file take the record boxed so its address stays stable for FreeType.
    #[allow(clippy::unnecessary_box_returns)]
    pub fn new_rec(fs: FontStream) -> Box<sys::FT_StreamRec> {
        let size = fs.size().trunc::<c_ulong>();
        let ptr = Box::into_raw(Box::new(fs)).cast::<std::os::raw::c_void>();
        Box::new(sys::FT_StreamRec {
            base: std::ptr::null_mut(),
            size,
            pos: 0,
            descriptor: ptr,
            pathname: std::ptr::null_mut(),
            read: io,
            close,
            memory: std::ptr::null_mut(),
            cursor: std::ptr::null_mut(),
            limit: std::ptr::null_mut(),
        })
    }
}
