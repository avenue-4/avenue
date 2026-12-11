use crate::cast::*;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAccess {
    Read = 1,
    Write = 2,
    ReadWrite = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateDisposition {
    CreateNew = 0,
    CreateAlways = 1,
    OpenExisting = 2,
    OpenAlways = 3,
    TruncateExisting = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteOrder {
    BigEndian,
    LittleEndian,
}

pub struct DiskFile {
    file: Option<File>,
    path: String,
    access: FileAccess,
}

impl DiskFile {
    pub fn new() -> Self {
        Self { file: None, path: String::new(), access: FileAccess::Read }
    }

    pub fn with_path(path: &str) -> Self {
        Self { file: None, path: path.to_string(), access: FileAccess::Read }
    }

    pub fn open(&mut self, access: FileAccess, create: CreateDisposition) -> io::Result<()> {
        if self.is_open() {
            self.close()?;
        }
        let mut opts = OpenOptions::new();
        match access {
            FileAccess::Read => {
                opts.read(true);
            }
            FileAccess::Write => {
                opts.write(true);
            }
            FileAccess::ReadWrite => {
                opts.read(true).write(true);
            }
        }
        match create {
            CreateDisposition::CreateNew => {
                opts.create_new(true).write(true);
            }
            CreateDisposition::CreateAlways => {
                opts.create(true).truncate(true).write(true);
            }
            CreateDisposition::OpenExisting => {}
            CreateDisposition::OpenAlways => {
                opts.create(true).write(true);
            }
            CreateDisposition::TruncateExisting => {
                opts.truncate(true).write(true);
            }
        }
        self.file = Some(opts.open(&self.path)?);
        self.access = access;
        Ok(())
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.file = None;
        Ok(())
    }

    pub fn is_open(&self) -> bool {
        self.file.is_some()
    }

    pub fn read_bytes(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.file {
            Some(f) => f.read(buf),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
    }

    pub fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        match &mut self.file {
            Some(f) => f.read_exact(buf),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
    }

    pub fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.file {
            Some(f) => f.write(buf),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
    }

    pub fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        match &mut self.file {
            Some(f) => f.write_all(buf),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
    }

    pub fn flush(&mut self) -> io::Result<()> {
        match &mut self.file {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }

    pub fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match &mut self.file {
            Some(f) => f.seek(pos),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
    }

    pub fn position(&mut self) -> io::Result<u64> {
        self.seek(SeekFrom::Current(0))
    }

    pub fn length(&mut self) -> io::Result<u64> {
        let cur = self.seek(SeekFrom::Current(0))?;
        let end = self.seek(SeekFrom::End(0))?;
        self.seek(SeekFrom::Start(cur))?;
        Ok(end)
    }

    /// Sets the file length, truncating or extending it. Fails when the file is closed. On success the position moves to the new length, so it ends at the new end of the file.
    pub fn set_length(&mut self, len: u64) -> io::Result<()> {
        match &self.file {
            Some(f) => f.set_len(len)?,
            None => return Err(io::Error::new(io::ErrorKind::NotConnected, "file not open")),
        }
        self.seek_to_position(len)?;
        Ok(())
    }

    /// Reads exactly `buf.len()` bytes. Returns true only when the whole buffer was filled.
    pub fn read_full(&mut self, buf: &mut [u8]) -> bool {
        let mut got = 0;
        while got < buf.len() {
            match self.read_bytes(&mut buf[got..]) {
                Ok(0) => break,
                Ok(k) => got += k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        got == buf.len()
    }

    pub fn seek_to_begin(&mut self) -> io::Result<u64> {
        self.seek(SeekFrom::Start(0))
    }

    pub fn seek_to_end(&mut self) -> io::Result<u64> {
        self.seek(SeekFrom::End(0))
    }

    pub fn seek_to_position(&mut self, pos: u64) -> io::Result<u64> {
        self.seek(SeekFrom::Start(pos))
    }

    pub fn seek_relative(&mut self, offset: i64) -> io::Result<u64> {
        self.seek(SeekFrom::Current(offset))
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn set_path(&mut self, path: &str) {
        self.path = path.to_string();
    }
}

impl Default for DiskFile {
    fn default() -> Self {
        Self::new()
    }
}

pub struct TextFile {
    inner: DiskFile,
    /// Character width mode: 2 means UTF-16, set by `open` when a byte-order mark is found. Any other value means bytes, the default from `new`. Neither `open` nor `close` resets it.
    char_width: u32,
    /// Set to 1 by `Open` together with `char_width = 2` when the file starts with a BOM.
    has_bom: u32,
}

impl Default for TextFile {
    fn default() -> Self {
        Self::new()
    }
}

impl TextFile {
    /// Creates an empty text file handle in byte mode with no byte-order mark.
    pub fn new() -> Self {
        Self { inner: DiskFile::new(), char_width: 0, has_bom: 0 }
    }

    /// Creates a text file handle for the given path without opening it.
    pub fn with_path(path: &str) -> Self {
        Self { inner: DiskFile::with_path(path), char_width: 0, has_bom: 0 }
    }

    /// Opens the file as the base file does. If it holds at least 2 bytes, probes for a byte-order mark. If the probe read fails, the open result is returned unchanged. A little-endian u16 of 0xFEFF or 0xFFFE switches to UTF-16 mode and records the mark, leaving the position after it. Otherwise the position is reset to the start.
    pub fn open(&mut self, access: FileAccess, create: CreateDisposition) -> io::Result<()> {
        self.inner.open(access, create)?;
        let len = self.inner.length()?;
        if len >= 2 {
            let mut bom = [0u8; 2];
            if !self.inner.read_full(&mut bom) {
                return Ok(());
            }
            let v = u16::from_le_bytes(bom);
            if v != 0xFEFF && v != 0xFFFE {
                self.inner.seek_to_position(0)?;
                return Ok(());
            }
            self.char_width = 2;
            self.has_bom = 1;
        }
        Ok(())
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.inner.close()
    }

    pub fn is_open(&self) -> bool {
        self.inner.is_open()
    }

    /// `char_width == 2`: the file is read as UTF-16 (a BOM was found by `open`).
    pub fn is_wide(&self) -> bool {
        self.char_width == 2
    }

    /// The `has_bom` flag `open` sets with the UTF-16 mode.
    pub fn fd4(&self) -> u32 {
        self.has_bom
    }

    /// Reads one line and returns `None` at end of file or when the file cannot be opened.
    /// A closed file is opened for reading first. If that fails, returns `None`.
    /// A position at or past the end returns `None`.
    /// Reads in chunks of up to 128 bytes and scans in steps of the character size (2 in UTF-16 mode,
    /// otherwise 1) for '\r' or '\n'. At a terminator the position moves just past it, then the next
    /// character is read. If it is the other terminator ("\r\n" or "\n\r") it is consumed. Anything
    /// else, including the same terminator repeated, is pushed back by one step. Reaching end of file
    /// leaves the position at the end. A short read ends the scan.
    /// Text before the terminator (the whole chunk when there is none) is appended. In UTF-16 mode,
    /// characters above 127 become '?'.
    /// Unlike the original game, in UTF-16 mode the appended unit count equals the byte count rather
    /// than the character count, so the line takes in bytes past the terminator's chunk. Here only
    /// units inside the 128-byte chunk buffer are kept, using bytes from earlier chunks of the same
    /// call and zeros before the first read. Units past the buffer are dropped, since uninitialized
    /// memory cannot be reproduced.
    pub fn read_line(&mut self) -> io::Result<Option<String>> {
        if !self.inner.is_open() && self.inner.open(FileAccess::Read, CreateDisposition::OpenExisting).is_err() {
            return Ok(None);
        }
        let mut pos = self.inner.position()?;
        let len = self.inner.length()?;
        if len <= pos {
            return Ok(None);
        }
        let mut left = len - pos;
        let wide = self.char_width == 2;
        let step: usize = if wide { 2 } else { 1 };
        let mut narrow_line: Vec<u8> = Vec::new();
        let mut wide_line: Vec<u16> = Vec::new();
        let mut buf = [0u8; 128];
        let mut done = false;
        let mut any = false;
        while left != 0 {
            let n = left.min(128) as usize;
            if !self.inner.read_full(&mut buf[..n]) {
                break;
            }
            any = true;
            let mut i = 0usize;
            let ch = |b: &[u8; 128], i: usize| -> u16 {
                if wide {
                    let k = (i / 2) * 2;
                    u16::from_le_bytes([b[k], b[k + 1]])
                } else {
                    u16::from(b[i])
                }
            };
            let mut term: Option<u16> = None;
            while i < n {
                let c = ch(&buf, i);
                if c == 13 || c == 10 {
                    term = Some(c);
                    break;
                }
                i += step;
            }
            if let Some(c) = term {
                self.inner.seek_to_position(pos + step as u64 + i as u64)?;
                let mut next = [0u8; 2];
                if self.inner.read_full(&mut next[..step]) {
                    let d = if wide { u16::from_le_bytes(next) } else { u16::from(next[0]) };
                    let consumed = (d == 13 || d == 10) && d != c;
                    if !consumed {
                        self.inner.seek_relative(-(step.wrap::<i64>()))?;
                    }
                }
                done = true;
            }
            if wide {
                // `append(&l200, i)` in u16 units: see the divergence above.
                let units = i.min(64);
                wide_line.extend((0..units).map(|u| u16::from_le_bytes([buf[2 * u], buf[2 * u + 1]])));
            } else {
                narrow_line.extend_from_slice(&buf[..i]);
            }
            if done {
                break;
            }
            left -= n as u64;
            pos = self.inner.position()?;
        }
        if !any {
            // The first Read failed: the result stays false (the empty line is still copied out).
            return Ok(None);
        }
        Ok(Some(if wide {
            wide_line.iter().map(|&u| if u <= 127 { u.trunc::<u8>() as char } else { '?' }).collect()
        } else {
            String::from_utf8_lossy(&narrow_line).into_owned()
        }))
    }

    pub fn write_line(&mut self, text: &str) -> io::Result<()> {
        self.inner.write_all(text.as_bytes())?;
        self.inner.write_all(b"\n")
    }

    pub fn inner(&self) -> &DiskFile {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut DiskFile {
        &mut self.inner
    }
}

/// Serialization output stream matching OStream.
/// The `little_endian` flag (fc in original) controls byte order.
/// The game files are little-endian (fc=true).
pub struct OStream {
    buf: Vec<u8>,
    little_endian: bool,
}

impl OStream {
    pub fn new(little_endian: bool) -> Self {
        Self { buf: Vec::new(), little_endian }
    }

    pub fn with_capacity(cap: usize, little_endian: bool) -> Self {
        Self { buf: Vec::with_capacity(cap), little_endian }
    }

    pub fn set_sint8(&mut self, v: i8) {
        self.buf.push(v.cast_unsigned());
    }
    pub fn set_uint8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn set_sint16(&mut self, v: i16) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_uint16(&mut self, v: u16) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_sint32(&mut self, v: i32) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_uint32(&mut self, v: u32) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_sint64(&mut self, v: i64) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_uint64(&mut self, v: u64) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_float32(&mut self, v: f32) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    pub fn set_float64(&mut self, v: f64) {
        let bytes = if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        self.buf.extend_from_slice(&bytes);
    }

    /// Variable-length string length encoding matching `EncodeStringLength`.
    /// Emits 7 bits per byte, MSB set means "more bytes follow".
    pub fn encode_string_length(&mut self, len: u32) {
        if len == 0 {
            self.buf.push(0);
            return;
        }
        let mut parts = Vec::new();
        let mut n = len;
        while n > 0 {
            parts.push((n & 0x7F) as u8);
            n >>= 7;
        }
        for i in (1..parts.len()).rev() {
            self.buf.push(parts[i] | 0x80);
        }
        self.buf.push(parts[0]);
    }

    pub fn set_string(&mut self, s: &str) {
        self.encode_string_length(s.len().trunc::<u32>());
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn set_void(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Serialization input stream matching IStream.
pub struct IStream<'a> {
    data: &'a [u8],
    pos: usize,
    little_endian: bool,
    error: bool,
}

impl<'a> IStream<'a> {
    pub fn new(bytes: &'a [u8], little_endian: bool) -> Self {
        Self { data: bytes, pos: 0, little_endian, error: false }
    }

    pub fn get_error(&self) -> bool {
        self.error
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn skip(&mut self, n: usize) {
        if self.pos + n > self.data.len() {
            self.error = true;
        } else {
            self.pos += n;
        }
    }

    fn read_bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.pos + n > self.data.len() {
            self.error = true;
            None
        } else {
            let slice = &self.data[self.pos..self.pos + n];
            self.pos += n;
            Some(slice)
        }
    }

    pub fn get_sint8(&mut self) -> Option<i8> {
        self.read_bytes(1).map(|b| b[0].cast_signed())
    }

    pub fn get_uint8(&mut self) -> Option<u8> {
        self.read_bytes(1).map(|b| b[0])
    }

    pub fn get_sint16(&mut self) -> Option<i16> {
        self.read_bytes(2).map(|b| {
            let arr = [b[0], b[1]];
            if self.little_endian { i16::from_le_bytes(arr) } else { i16::from_be_bytes(arr) }
        })
    }

    pub fn get_uint16(&mut self) -> Option<u16> {
        self.read_bytes(2).map(|b| {
            let arr = [b[0], b[1]];
            if self.little_endian { u16::from_le_bytes(arr) } else { u16::from_be_bytes(arr) }
        })
    }

    pub fn get_sint32(&mut self) -> Option<i32> {
        self.read_bytes(4).map(|b| {
            let arr = [b[0], b[1], b[2], b[3]];
            if self.little_endian { i32::from_le_bytes(arr) } else { i32::from_be_bytes(arr) }
        })
    }

    pub fn get_uint32(&mut self) -> Option<u32> {
        self.read_bytes(4).map(|b| {
            let arr = [b[0], b[1], b[2], b[3]];
            if self.little_endian { u32::from_le_bytes(arr) } else { u32::from_be_bytes(arr) }
        })
    }

    pub fn get_sint64(&mut self) -> Option<i64> {
        self.read_bytes(8).map(|b| {
            let arr: [u8; 8] = b.try_into().unwrap();
            if self.little_endian { i64::from_le_bytes(arr) } else { i64::from_be_bytes(arr) }
        })
    }

    pub fn get_uint64(&mut self) -> Option<u64> {
        self.read_bytes(8).map(|b| {
            let arr: [u8; 8] = b.try_into().unwrap();
            if self.little_endian { u64::from_le_bytes(arr) } else { u64::from_be_bytes(arr) }
        })
    }

    pub fn get_float32(&mut self) -> Option<f32> {
        self.read_bytes(4).map(|b| {
            let arr = [b[0], b[1], b[2], b[3]];
            if self.little_endian { f32::from_le_bytes(arr) } else { f32::from_be_bytes(arr) }
        })
    }

    pub fn get_float64(&mut self) -> Option<f64> {
        self.read_bytes(8).map(|b| {
            let arr: [u8; 8] = b.try_into().unwrap();
            if self.little_endian { f64::from_le_bytes(arr) } else { f64::from_be_bytes(arr) }
        })
    }

    /// Variable-length string length decoding matching `DecodeStringLength`.
    pub fn decode_string_length(&mut self) -> Option<u32> {
        let first = self.get_uint8()?;
        if first == 0 {
            return Some(0);
        }
        let mut bytes = vec![first];
        if first & 0x80 != 0 {
            bytes[0] &= 0x7F;
            loop {
                let b = self.get_uint8()?;
                if b & 0x80 == 0 {
                    bytes.push(b);
                    break;
                }
                bytes.push(b & 0x7F);
            }
        }
        let mut result: u32 = 0;
        for b in &bytes {
            result = (result << 7) | u32::from(*b);
        }
        Some(result)
    }

    pub fn get_string(&mut self) -> Option<String> {
        let len = self.decode_string_length()? as usize;
        if len == 0 {
            return Some(String::new());
        }
        let bytes = self.read_bytes(len)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn get_void(&mut self, n: usize) -> Option<&'a [u8]> {
        self.read_bytes(n)
    }
}

/// Resolves a file name. A name containing a separator ('/', and '\' on Windows, see
/// [`crate::file::is_path_separator`]) is used unchanged. Any other name is placed in the
/// directory that contains the application bundle, so the file sits beside the bundle. The app
/// path is supplied by the caller and is only requested when the name has no separator.
pub fn get_true_name(name: &str, app_path: &dyn Fn() -> String) -> String {
    if crate::file::file_name_start(name.as_bytes()) != 0 {
        return name.to_string();
    }
    let mut dir = crate::string::EngineString::new();
    crate::file::get_path_directory(&crate::string::EngineString::from_str(&app_path()), &mut dir);
    let mut out = dir.as_str().to_owned();
    out.push_str(name);
    out
}

/// libc++ `ios_base::badbit`.
pub const IOS_BADBIT: u32 = 1;
/// libc++ `ios_base::failbit`.
pub const IOS_FAILBIT: u32 = 4;

/// The output file stream this writer holds: the filebuf over the file and the stream state
/// (`state`: badbit 1 / eofbit 2 / failbit 4). `BufWriter` stands for the filebuf's buffer: the
/// bytes reach the file on flush or close, as in libc++.
struct OfStream {
    file: Option<io::BufWriter<File>>,
    state: u32,
}

impl OfStream {
    /// `basic_filebuf::open(name, mode)`: out|trunc is fopen "w", out|app is "a" (binary only adds
    /// "b", which changes nothing on the Mac); a failed open leaves the stream with failbit.
    fn open(name: &str, append: bool) -> Self {
        let r = if append { OpenOptions::new().append(true).create(true).open(name) } else { File::create(name) };
        match r {
            Ok(f) => OfStream { file: Some(io::BufWriter::new(f)), state: 0 },
            Err(_) => OfStream { file: None, state: IOS_FAILBIT },
        }
    }

    /// `__put_character_sequence` / `basic_ostream::write`: the sentry only lets a good stream
    /// write; a short write sets the error bits.
    fn write(&mut self, b: &[u8], fail_bits: u32) {
        if self.state != 0 {
            return;
        }
        let ok = match self.file.as_mut() {
            Some(f) => f.write_all(b).is_ok(),
            None => false,
        };
        if !ok {
            self.state |= fail_bits;
        }
    }

    /// `basic_ostream::flush`: a failed `pubsync` sets badbit (a closed filebuf syncs fine).
    fn flush(&mut self) {
        if self.state != 0 {
            return;
        }
        if let Some(f) = self.file.as_mut()
            && f.flush().is_err()
        {
            self.state |= IOS_BADBIT;
        }
    }
}

/// Text output stream over a file stream. Holds a reference count, a swap flag, the user data (kept by the adapter that carries the variant type), the file stream, a binary flag (writes go through raw bytes) and a flush-after-each-write flag.
pub struct OutputFileStream {
    pub ref_count: std::cell::Cell<u32>,
    /// The byte-swap flag, taken as the fourth constructor argument.
    pub swap: bool,
    stream: std::cell::RefCell<OfStream>,
    pub binary: bool,
    pub flush_each: bool,
}

impl OutputFileStream {
    /// Opens the file at the resolved path in binary or text mode, appending when `append` is set and truncating otherwise. If the open fails, the failbit is set. The path is UTF-8 text. Starts with a zero reference count, swap enabled and no user data. `flush_each` makes text writes flush after every call.
    pub fn new(
        name: &str,
        binary: bool,
        swap: bool,
        flush_each: bool,
        append: bool,
        app_path: &dyn Fn() -> String,
    ) -> Self {
        let true_name = get_true_name(name, app_path);
        let stream = OfStream::open(&true_name, append);
        OutputFileStream {
            ref_count: std::cell::Cell::new(0),
            swap,
            stream: std::cell::RefCell::new(stream),
            binary,
            flush_each,
        }
    }

    /// Writes the bytes and reports whether the stream is still free of errors.
    pub fn set_void(&self, b: &[u8]) -> bool {
        let mut s = self.stream.borrow_mut();
        s.write(b, IOS_BADBIT);
        s.state == 0
    }

    /// Writes a C-style string. Text streams write the bytes up to the first NUL. Binary streams write the full string length as raw bytes. When flush-each is set, the stream is flushed afterwards. Returns true when the stream has no error.
    pub fn set_rz_char_str(&self, s: &[u8]) -> bool {
        let len = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        let ok = if self.binary {
            self.set_void(&s[..len])
        } else {
            let mut st = self.stream.borrow_mut();
            st.write(&s[..len], IOS_BADBIT | IOS_FAILBIT);
            st.state == 0
        };
        if self.flush_each {
            self.flush();
        }
        ok
    }

    /// Returns true when the stream has an error flag set.
    pub fn get_error(&self) -> bool {
        self.stream.borrow().state != 0
    }

    /// Flushes buffered output to the file.
    pub fn flush(&self) {
        self.stream.borrow_mut().flush();
    }

    /// The `std::ofstream` state bits (`rdstate`).
    pub fn rdstate(&self) -> u32 {
        self.stream.borrow().state
    }
}

/// Closes the file stream, which writes out anything still buffered, then releases the user data.
impl Drop for OutputFileStream {
    fn drop(&mut self) {
        let s = self.stream.get_mut();
        if let Some(mut f) = s.file.take() {
            let _ = f.flush();
        }
    }
}

#[cfg(test)]
mod tests;
