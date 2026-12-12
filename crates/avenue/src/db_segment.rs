//! The DB segment over a packed file, implementing `av_iface::PersistDBSegment`, and its read records (RAM-backed and file-backed, both implementing `av_iface::PersistDBSerialRecord`).
//! The header, index and compressed set are read by [`crate::res::PackedFileSegment`] (`ReadHeaderRecord`, `ReadIndexRecord`, `ReadCompressedSetRecord`); this file provides the record side the save game needs: opening, closing, testing and sizing records, and the serial record getters.
//! It is the base subobject of the save-game DB segment type, built by the temporary `pending_new_sc4_db_segment` adapter until the constructor is ported.
//! Deviations:
//! Write side: the file part is [`crate::db_segment_write::PackedFileWriter`]; the write record is a [`ReadRecord`] of kind [`RecordKind::Write`] whose bytes stay in RAM, even for records of 2000000 bytes or more that are otherwise spooled to a temporary file. Same bytes.
//! File-backed read records read their span once at `do_open_record`, not at each field read. Same bytes and bounds checks; a read error halfway through a record cannot happen.
//! Narrow string fields are bytes in the save game, but [`EngineString`] holds UTF-8 here, so a narrow string field is decoded lossily (save game strings are ASCII/UTF-8).
//! The byte-order flag is always set here (every record is built with it), so the getters never swap.

use persist::iface::note_segment_mutation;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};
use std::rc::{Rc, Weak};

use av_iface::{
    EngineString, IStream, OStream, Object, PersistDBRecord, PersistDBSegment, PersistDBSerialRecord,
    PersistResourceKey, PersistResourceKeyFilter, PersistResourceKeyListInterface, Serializable, VariantInterface,
};

use crate::db_segment_write::PackedFileWriter;
use crate::iface::PersistDBSegment as ResSegment;
use crate::res::PackedFileSegment;

/// The `PersistDBRecord` interface, exposed by the serial record's embedded sub-object at offset 8.
pub use persist::iface::IID_IGZ_PERSIST_DB_RECORD;

/// This IID exists only in Avenue, not in the original binary. It belongs to the concrete read
/// record and packed file face (see its interface lookup).
/// Where the original holds the record as its concrete class, a caller asks for it this way.
pub const IID_PORT_DB_READ_RECORD: u32 = 0xffff_0d70;
/// This IID exists only in Avenue, not in the original binary.
/// It belongs to the concrete segment packed file face (see its interface lookup).
pub const IID_PORT_DB_SEGMENT_PACKED_FILE: u32 = 0xffff_0d71;

impl framework::object::InterfaceId for ReadRecord {
    const IID: u32 = IID_PORT_DB_READ_RECORD;
}
framework::role_slot!(ReadRecord);
impl framework::object::InterfaceId for DBSegmentPackedFile {
    const IID: u32 = IID_PORT_DB_SEGMENT_PACKED_FILE;
}
framework::role_slot!(DBSegmentPackedFile);

/// Records whose index size is above this limit are read through a file-backed record; the rest through a RAM-backed one. The limit is 512.
pub const RAM_RECORD_MAX_SIZE: u32 = 512;

/// Maps each variant type (20 entries) to the DB field type written by `set_field_variant`, and read back by `get_field_variant`.
pub(crate) const RZ_TO_DB_TABLE: [u32; 20] = [0, 11, 1, 5, 2, 6, 3, 7, 4, 8, 9, 10, 17, 16, 12, 18, 13, 14, 15, 19];

/// Access flag of a record opened for reading (`OpenRecord` mode 1).
const ACCESS_READ: u32 = 1;
/// Access flag of a record opened for writing (`DoCloseRecord` tests `GetAccessFlags() & 2`).
const ACCESS_WRITE: u32 = 2;

/// Which read record the open call built: 1 for a file, 2 for RAM.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordKind {
    /// DBReadRecordPackedFile: index size above [`RAM_RECORD_MAX_SIZE`], not compressed.
    PackedFile,
    /// DBReadRecordRAM: compressed (the decompressed bytes) or small.
    Ram,
    /// A write record for a packed file: it holds the bytes and the position.
    Write,
}

/// The mutable plain-data state of a read record.
#[derive(Clone, Copy)]
struct ReadRecordState {
    /// Whether the record is open. Closing the record clears it.
    open: bool,
    /// RAM mPosition / file position.
    position: u32,
}

impl Default for ReadRecordState {
    fn default() -> Self {
        Self { open: true, position: 0 }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ReadRecordState>();
};

/// Why a record read failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordError {
    /// The record is closed.
    Closed,
    /// More bytes were requested than the record holds.
    TooLong,
    /// The read would run past the end of the record.
    OutOfBounds,
    /// The segment's file is closed.
    SegmentClosed,
}

/// A read record: DBReadRecordRAM or DBReadRecordPackedFile.
pub struct ReadRecord {
    /// Self handle: `AsPersistDBRecord` and `Close` give out the record from `&self`.
    me: Weak<ReadRecord>,
    /// The record's key, returned by `get_key`.
    key: PersistResourceKey,
    kind: RecordKind,
    /// The record's bytes (RAM: the buffer, shared by the records of one key; file: the
    /// span read once).
    data: Rc<RefCell<Vec<u8>>>,
    /// Open flag and read/write position (plain data, `Copy`, so a `Cell` cannot double-borrow).
    st: Cell<ReadRecordState>,
    /// The size of the record's data, for both RAM and file records.
    size: u32,
    access_flags: u32,
    /// The segment whose file a packed file read record reads (the segment's persist interface):
    /// with the file closed, `ReadFileSpan` fails.
    segment: Weak<DBSegmentPackedFile>,
    /// The user data of the output stream and input stream bases.
    ostream_user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
    istream_user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
}

framework::concrete_slot!(ReadRecord);

impl ReadRecord {
    fn new(
        key: PersistResourceKey,
        kind: RecordKind,
        buffer: Rc<RefCell<Vec<u8>>>,
        segment: Weak<DBSegmentPackedFile>,
    ) -> Rc<Self> {
        let size = buffer.borrow().len().trunc::<u32>();
        {
            let rc = Rc::new_cyclic(|me| ReadRecord {
                me: me.clone(),
                key,
                kind,
                data: buffer,
                st: Cell::new(ReadRecordState::default()),
                size,
                access_flags: ACCESS_READ,
                segment,
                ostream_user_data: RefCell::new(None),
                istream_user_data: RefCell::new(None),
            });
            ReadRecord::publish_concrete(&rc);
            // The record is its own input and output stream.
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn IStream>));
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn OStream>));
            rc
        }
    }

    /// A write record over its current bytes (empty for a new record), positioned at 0.
    fn new_write(key: PersistResourceKey, bytes: Vec<u8>, segment: Weak<DBSegmentPackedFile>) -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| ReadRecord {
                me: me.clone(),
                key,
                kind: RecordKind::Write,
                data: Rc::new(RefCell::new(bytes)),
                st: Cell::new(ReadRecordState::default()),
                size: 0,
                access_flags: ACCESS_WRITE,
                segment,
                ostream_user_data: RefCell::new(None),
                istream_user_data: RefCell::new(None),
            });
            ReadRecord::publish_concrete(&rc);
            // The record is its own input and output stream.
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn IStream>));
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn OStream>));
            rc
        }
    }

    fn set_position(&self, position: u32) {
        let mut st = self.st.get();
        st.position = position;
        self.st.set(st);
    }

    pub fn kind(&self) -> RecordKind {
        self.kind
    }

    /// A record of a segment that is not a DBSegmentPackedFile (res.rs `AppSegmentFace`):
    /// RAM with the bytes (read) or write with them; no segment behind it, so its own Close
    /// gives 0 and the segment's `CloseRecord` stores a write record.
    pub(crate) fn detached(key: PersistResourceKey, bytes: Vec<u8>, write: bool) -> Rc<Self> {
        if write {
            Self::new_write(key, bytes, Weak::new())
        } else {
            Self::new(key, RecordKind::Ram, Rc::new(RefCell::new(bytes)), Weak::new())
        }
    }

    /// The bytes of a write record (`None` for a read record).
    pub(crate) fn written_bytes(&self) -> Option<Vec<u8>> {
        (self.kind == RecordKind::Write).then(|| self.data.borrow().clone())
    }

    /// Size of a write record is the length of its byte vector.
    fn cur_size(&self) -> u32 {
        match self.kind {
            RecordKind::Write => self.data.borrow().len().trunc::<u32>(),
            _ => self.size,
        }
    }

    pub fn key(&self) -> PersistResourceKey {
        self.key
    }

    /// RAM-backed record: if open and `pos + n` is not above the size (checked as signed), copy n bytes out and advance.
    /// File-backed record: if open and `pos + n` is not above the size (unsigned, wrapping), read n bytes from the file span at pos and advance.
    fn read_void(&self, dst: &mut [u8], n: u32) -> bool {
        self.read_checked(dst, n).is_ok()
    }

    /// The checked core of `read_void`: the failure says which early return was taken.
    fn read_checked(&self, dst: &mut [u8], n: u32) -> Result<(), RecordError> {
        if !self.st.get().open {
            return Err(RecordError::Closed);
        }
        let pos = self.st.get().position;
        // A span longer than the record can never be read; without this a huge `n` wraps the signed or 32-bit sums below.
        if n > self.cur_size() {
            return Err(RecordError::TooLong);
        }
        let end = match self.kind {
            RecordKind::Ram => {
                let sum = (pos.cast_signed()).wrapping_add(n.cast_signed());
                if sum > self.size.cast_signed() {
                    return Err(RecordError::OutOfBounds);
                }
                sum.cast_unsigned()
            }
            RecordKind::PackedFile => {
                let v = pos.wrapping_add(n);
                if v > self.size {
                    return Err(RecordError::OutOfBounds);
                }
                // ReadFileSpan on the segment's DiskFile: closed (segment Close), it fails.
                if !self.segment.upgrade().is_some_and(|s| s.is_open()) {
                    return Err(RecordError::SegmentClosed);
                }
                v
            }
            // Write record: fails if `pos + n` is above the vector's length.
            RecordKind::Write => {
                let v = u64::from(pos) + u64::from(n);
                if v > u64::from(self.cur_size()) {
                    return Err(RecordError::OutOfBounds);
                }
                v.trunc::<u32>()
            }
        };
        let data = self.data.borrow();
        dst[..n as usize].copy_from_slice(&data[pos as usize..pos as usize + n as usize]);
        self.set_position(end);
        Ok(())
    }

    /// Reads `n` bytes into a fresh buffer (the getters' destination), `None` on failure.
    fn read_bytes(&self, n: u32) -> Option<Vec<u8>> {
        if n > self.cur_size() {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        self.read_void(&mut b, n).then_some(b)
    }

    /// RAM-backed record: if open and `pos + n` is below the size (signed), copy the bytes into the buffer and advance.
    /// File-backed record: always fails.
    /// Write record: if open, grows the vector to `pos + n` when that is past its end, writes the bytes at pos, and advances pos by n.
    fn write_void(&self, src: &[u8]) -> bool {
        if self.kind == RecordKind::PackedFile || !self.st.get().open {
            return false;
        }
        if self.kind == RecordKind::Write {
            let pos = self.st.get().position as usize;
            let end = pos + src.len();
            let mut d = self.data.borrow_mut();
            if end > d.len() {
                d.resize(end, 0);
            }
            d[pos..end].copy_from_slice(src);
            self.set_position(end.trunc::<u32>());
            return true;
        }
        let pos = self.st.get().position;
        let new_pos = (pos.cast_signed()).wrapping_add(src.len().trunc::<i32>());
        if new_pos >= self.size.cast_signed() {
            return false;
        }
        self.data.borrow_mut()[pos as usize..pos as usize + src.len()].copy_from_slice(src);
        self.set_position(new_pos.cast_unsigned());
        true
    }

    /// Post-close resets the record's state flag and position to 0. Write records also empty their vector.
    fn post_close(&self) {
        self.st.set(ReadRecordState { open: false, position: 0 });
        if self.kind == RecordKind::Write {
            self.data.borrow_mut().clear();
        }
    }

    /// Reads `count` elements of a multi-byte type as `count * width` bytes via `read_void` (the multiplication wraps on overflow); no byte swap, since byte order is always native here.
    fn read_array<const W: usize>(&self, count: u32, mut put: impl FnMut(usize, [u8; W])) -> bool {
        let n = count.wrapping_mul(W.trunc::<u32>());
        let Some(b) = self.read_bytes(n) else { return false };
        for (i, c) in b.as_chunks::<W>().0.iter().enumerate() {
            put(i, *c);
        }
        true
    }

    fn read_scalar<const W: usize>(&self) -> Option<[u8; W]> {
        let mut b = [0u8; W];
        self.read_void(&mut b, W.trunc::<u32>()).then_some(b)
    }
}

impl Object for ReadRecord {
    // The interface lookup succeeds for the serial record and record interfaces, adding a reference on success.
    // The record also exposes the input and output stream interfaces here, and the concrete record ([`IID_PORT_DB_READ_RECORD`]).
    framework::interfaces! { ReadRecord {
        dyn PersistDBSerialRecord,
        dyn PersistDBRecord,
        dyn Object,
        dyn OStream,
        dyn IStream,
        struct ReadRecord,
    } }
}

impl PersistDBRecord for ReadRecord {
    /// Returns the record's key.
    fn get_key(&self) -> PersistResourceKey {
        self.key
    }
    /// Closes the record through its segment and returns the segment's result; returns false without a segment.
    fn close(&self) -> bool {
        let (Some(seg), Some(me)) = (self.segment.upgrade(), self.me.upgrade()) else { return false };
        let r: Rc<dyn PersistDBRecord> = me;
        seg.close_record(Some(&r)).trunc::<u8>() != 0
    }
    /// The record is its own serial record.
    fn as_serial_record(self: Rc<Self>) -> Option<Rc<dyn PersistDBSerialRecord>> {
        Some(self)
    }
}

/// Base for every serial record: the typed getters and setters are built over the type's own `read_void` / `write_void` and the `read_scalar` / `read_array` helpers. Each record type passes its own overrides (`AsPersistDBRecord`, `GetFieldVoid`, `SetFieldVoid`, `GetSize`, `SetSize`, `GetPosition`, `SeekAbsolute`, `SeekRelative`) in braces.
macro_rules! serial_record_base {
    ($t:ty, { $($own:tt)* }) => {
        impl ::av_iface::PersistDBSerialRecord for $t {
        fn get_field_uint8_ref(&self, v: &mut u8) -> bool {
            self.read_void(std::slice::from_mut(v), 1)
        }
        /// Reads `count` raw bytes into `dst`.
        fn get_field_uint8(&self, dst: &mut [u8], count: u32) -> bool {
            self.read_void(dst, count)
        }
        fn get_field_sint8(&self, v: &mut i8) -> bool {
            let mut b = [(*v).cast_unsigned()];
            let r = self.read_void(&mut b, 1);
            *v = b[0].cast_signed();
            r
        }
        fn get_field_sint8_array(&self, dst: &mut [i8], count: u32) -> bool {
            self.read_array::<1>(count, |i, b| dst[i] = b[0].cast_signed())
        }
        fn get_field_uint16(&self, v: &mut u16) -> bool {
            match self.read_scalar::<2>() {
                Some(b) => {
                    *v = <u16>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_uint16_array(&self, dst: &mut [u16], count: u32) -> bool {
            self.read_array::<2>(count, |i, b| dst[i] = <u16>::from_le_bytes(b))
        }
        fn get_field_sint16(&self, v: &mut i16) -> bool {
            match self.read_scalar::<2>() {
                Some(b) => {
                    *v = <i16>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_sint16_array(&self, dst: &mut [i16], count: u32) -> bool {
            self.read_array::<2>(count, |i, b| dst[i] = <i16>::from_le_bytes(b))
        }
        fn get_field_uint32(&self, v: &mut u32) -> bool {
            match self.read_scalar::<4>() {
                Some(b) => {
                    *v = <u32>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_uint32_array(&self, dst: &mut [u32], count: u32) -> bool {
            self.read_array::<4>(count, |i, b| dst[i] = <u32>::from_le_bytes(b))
        }
        fn get_field_sint32(&self, v: &mut i32) -> bool {
            match self.read_scalar::<4>() {
                Some(b) => {
                    *v = <i32>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_sint32_array(&self, dst: &mut [i32], count: u32) -> bool {
            self.read_array::<4>(count, |i, b| dst[i] = <i32>::from_le_bytes(b))
        }
        fn get_field_uint64(&self, v: &mut u64) -> bool {
            match self.read_scalar::<8>() {
                Some(b) => {
                    *v = <u64>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_uint64_array(&self, dst: &mut [u64], count: u32) -> bool {
            self.read_array::<8>(count, |i, b| dst[i] = <u64>::from_le_bytes(b))
        }
        fn get_field_sint64(&self, v: &mut i64) -> bool {
            match self.read_scalar::<8>() {
                Some(b) => {
                    *v = <i64>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_sint64_array(&self, dst: &mut [i64], count: u32) -> bool {
            self.read_array::<8>(count, |i, b| dst[i] = <i64>::from_le_bytes(b))
        }
        fn get_field_float32(&self, v: &mut f32) -> bool {
            match self.read_scalar::<4>() {
                Some(b) => {
                    *v = <f32>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_float32_array(&self, dst: &mut [f32], count: u32) -> bool {
            self.read_array::<4>(count, |i, b| dst[i] = <f32>::from_le_bytes(b))
        }
        fn get_field_float64(&self, v: &mut f64) -> bool {
            match self.read_scalar::<8>() {
                Some(b) => {
                    *v = <f64>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        }
        fn get_field_float64_array(&self, dst: &mut [f64], count: u32) -> bool {
            self.read_array::<8>(count, |i, b| dst[i] = <f64>::from_le_bytes(b))
        }

        /// Reads a string: a u32 length whose high byte selects the encoding, 0 for narrow and 0x10 for UTF-16. The low 24 bits are the count, at most 200000.
        /// A narrow field of 2 or more bytes whose second byte is 0 is also read as UTF-16, `count` units over a buffer holding `count` bytes; bytes past what was read are taken as 0 rather than reading stray memory.
        /// Any other high byte: step back 4 bytes and read `get_size()` bytes one at a time (a failed read repeats the previous byte).
        /// With no length at all: the bytes up to the first failed read.
        fn get_field_string(&self, v: &mut ::av_iface::EngineString) -> bool {
            let mut len = 0u32;
            if !self.get_field_uint32(&mut len) {
                let mut out = Vec::new();
                let mut c = 0u8;
                while self.get_field_uint8_ref(&mut c) {
                    out.push(c);
                }
                *v = ::av_iface::EngineString::from_str(&String::from_utf8_lossy(&out));
                return true;
            }
            let hi = len >> 24;
            if (hi as u8 | 0x10) != 0x10 {
                let mut n = self.get_size();
                self.seek_relative(-4);
                let mut out = Vec::new();
                let mut c = 0u8;
                while n != 0 {
                    self.get_field_uint8_ref(&mut c);
                    out.push(c);
                    n -= 1;
                }
                *v = ::av_iface::EngineString::from_str(&String::from_utf8_lossy(&out));
                return true;
            }
            let count = len & 0x00ff_ffff;
            if count > 200_000 {
                return false;
            }
            let wide = hi == 0x10;
            let bytes = count << u32::from(wide);
            let mut buf = vec![0u8; bytes as usize];
            if bytes != 0 && !self.read_void(&mut buf, bytes) {
                return false;
            }
            let as_utf16 = wide || (bytes >= 2 && buf[1] == 0);
            if as_utf16 {
                buf.resize(count as usize * 2, 0);
                let units: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                *v = ::av_iface::EngineString::from_str(&String::from_utf16_lossy(&units));
            } else {
                *v = ::av_iface::EngineString::from_str(&String::from_utf8_lossy(&buf));
            }
            true
        }

        /// Reads a resource key as type, group and instance u32 values, stopping at the first failure.
        fn get_field_res_key(&self, v: &mut ::av_iface::PersistResourceKey) -> bool {
            self.get_field_uint32(&mut v.type_id) && self.get_field_uint32(&mut v.group_id) && self.get_field_uint32(&mut v.instance_id)
        }

        /// Reads the type as a u32, then builds a variant by type: a scalar is read through its field getter and set (type 0 sets nothing; 12 is a char); an array (0x8000 | type) is read as a count and then its elements into a buffer, then handed to the matching variant constructor, even when the elements failed to read; 0x800c reads a string and makes a char variant from it.
        /// Success returns the variant; any failure or unknown type drops it and returns false.
        /// Bool arrays (0x800b) are built as `bool`s from the bytes (nonzero is true), since a Rust `bool` cannot hold other values; the raw bytes are not passed through.
        fn get_field_variant(&self, v: &mut Option<::std::rc::Rc<dyn ::av_iface::VariantInterface>>) -> bool {
            $crate::db_segment::get_field_variant_base(self, v)
        }

        fn set_field_uint8(&self, v: u8) -> bool {
            self.write_void(&[v])
        }
        fn set_field_uint8_array(&self, src: &[u8]) -> bool {
            self.write_void(src)
        }
        fn set_field_sint8(&self, v: i8) -> bool {
            self.write_void(&[v.cast_unsigned()])
        }
        fn set_field_sint8_array(&self, src: &[i8]) -> bool {
            self.write_void(&src.iter().map(|&b| b.cast_unsigned()).collect::<Vec<_>>())
        }
        fn set_field_uint16(&self, v: u16) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_uint16_array(&self, src: &[u16]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_sint16(&self, v: i16) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_sint16_array(&self, src: &[i16]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_uint32(&self, v: u32) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_uint32_array(&self, src: &[u32]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_sint32(&self, v: i32) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_sint32_array(&self, src: &[i32]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_uint64(&self, v: u64) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_uint64_array(&self, src: &[u64]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_sint64(&self, v: i64) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_sint64_array(&self, src: &[i64]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_float32(&self, v: f32) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_float32_array(&self, src: &[f32]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        fn set_field_float64(&self, v: f64) -> bool {
            self.write_void(&v.to_le_bytes())
        }
        fn set_field_float64_array(&self, src: &[f64]) -> bool {
            self.write_void(&src.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>())
        }
        /// Writes the string's byte length as a u32, then the string's bytes.
        fn set_field_string(&self, v: &::av_iface::EngineString) -> bool {
            let b = v.as_str().as_bytes();
            if !self.set_field_uint32(b.len().trunc::<u32>()) {
                return false;
            }
            self.write_void(b)
        }
        fn set_field_res_key(&self, v: &::av_iface::PersistResourceKey) -> bool {
            self.set_field_uint32(v.type_id) && self.set_field_uint32(v.group_id) && self.set_field_uint32(v.instance_id)
        }
        /// Writes the variant's DB type first: its type mapped through the table with the array bit kept, as a u32 (failure returns false).
        /// Then by DB type: 0 writes nothing and succeeds; a scalar is read through its typed accessor and written with the matching setter; an array writes its count (as a u32) and then its elements through the array setter (0x8000, and bool arrays 0x800b through the byte setter); 0x800c writes the char bytes as a string, with no count of its own.
        /// An unknown DB type returns false, after the type has been written.
        /// Deviation: a variant type of 20 or above is past the table; nothing is written and false is returned.
        fn set_field_variant(&self, v: &dyn ::av_iface::VariantInterface) -> bool {
            $crate::db_segment::set_field_variant_base(self, v)
        }
            $($own)*
        }
    };
}
use framework::cast::*;
pub(crate) use serial_record_base;

/// Shared body of `get_field_variant` for the serial records (see [`serial_record_base`]).
pub(crate) fn get_field_variant_base<R: PersistDBSerialRecord + ?Sized>(
    rec: &R,
    v: &mut Option<Rc<dyn VariantInterface>>,
) -> bool {
    let mut ty = 0u32;
    if !rec.get_field_uint32(&mut ty) {
        return false;
    }
    let var: Rc<dyn VariantInterface> = ::av_lib::property::VariantCom::new().into_rc();
    // Whether `n` elements of `width` bytes are still in the record: checked before a count taken from the file sizes a buffer.
    let fits = |n: u32, width: usize| {
        u64::from(n) * width as u64 <= u64::from(rec.get_size().saturating_sub(rec.get_position()))
    };
    macro_rules! array {
        ($t:ty, $get:ident, $set:ident) => {{
            let mut n = 0u32;
            if !rec.get_field_uint32(&mut n) || !fits(n, size_of::<$t>()) {
                false
            } else {
                let mut buf: Vec<$t> = vec![Default::default(); n as usize];
                let ok = rec.$get(&mut buf, n);
                var.$set(buf.as_ptr(), n);
                ok
            }
        }};
    }
    macro_rules! array_values {
        ($t:ty, $get:ident, $set:ident) => {{
            let mut n = 0u32;
            if !rec.get_field_uint32(&mut n) || !fits(n, size_of::<$t>()) {
                false
            } else {
                let mut buf: Vec<$t> = vec![Default::default(); n as usize];
                let ok = rec.$get(&mut buf, n);
                var.$set(&buf);
                ok
            }
        }};
    }
    macro_rules! scalar {
        ($t:ty, $get:ident, $set:ident) => {{
            let mut x: $t = Default::default();
            let ok = rec.$get(&mut x);
            if ok {
                var.$set(x);
            }
            ok
        }};
    }
    let ok = match ty {
        0x8000 => {
            let mut n = 0u32;
            if rec.get_field_uint32(&mut n) && fits(n, 1) {
                let mut buf = vec![0u8; n as usize];
                let ok = rec.get_field_void(&mut buf, n);
                var.ref_void_2(buf.as_mut_ptr().cast::<::std::ffi::c_void>(), n);
                ok
            } else {
                false
            }
        }
        1 => {
            let mut b = [0u8; 1];
            let ok = rec.get_field_uint8(&mut b, 1);
            if ok {
                var.set_val_uint8(b[0]);
            }
            ok
        }
        0x8010 => array!(u16, get_field_uint16_array, ref_rz_unicode_char_2),
        0x8011 => {
            let mut n = 0u32;
            if rec.get_field_uint32(&mut n) && fits(n, 1) {
                let mut buf = vec![0u8; n as usize];
                let ok = rec.get_field_uint8(&mut buf, n);
                var.ref_char_2(buf.as_ptr().cast::<c_char>(), n);
                ok
            } else {
                false
            }
        }
        0x8001 => array_values!(u8, get_field_uint8, set_uint8_values),
        0x8002 => array_values!(u16, get_field_uint16_array, set_uint16_values),
        0x8003 => array_values!(u32, get_field_uint32_array, set_uint32_values),
        0x8004 => array_values!(u64, get_field_uint64_array, set_uint64_values),
        0x8005 => array_values!(i8, get_field_sint8_array, set_sint8_values),
        0x8006 => array_values!(i16, get_field_sint16_array, set_sint16_values),
        0x8007 => array_values!(i32, get_field_sint32_array, set_sint32_values),
        0x8008 => array_values!(i64, get_field_sint64_array, set_sint64_values),
        0x8009 => array_values!(f32, get_field_float32_array, set_float32_values),
        0x800a => array_values!(f64, get_field_float64_array, set_float64_values),
        0x800b => {
            let mut n = 0u32;
            if rec.get_field_uint32(&mut n) && fits(n, 1) {
                let mut buf = vec![0u8; n as usize];
                let ok = rec.get_field_uint8(&mut buf, n);
                let b: Vec<bool> = buf.iter().map(|&x| x != 0).collect();
                var.set_bool_values(&b);
                ok
            } else {
                false
            }
        }
        0x800c => {
            let mut st = EngineString::default();
            let ok = rec.get_field_string(&mut st);
            let bytes = st.to_char().as_bytes().to_vec();
            var.ref_rz_char_2(bytes.as_ptr().cast::<c_char>(), bytes.len().trunc::<u32>());
            ok
        }
        2 => scalar!(u16, get_field_uint16, set_val_uint16),
        3 => scalar!(u32, get_field_uint32, set_val_uint32),
        4 => scalar!(u64, get_field_uint64, set_val_uint64),
        5 => scalar!(i8, get_field_sint8, set_val_sint8),
        6 => scalar!(i16, get_field_sint16, set_val_sint16),
        7 => scalar!(i32, get_field_sint32, set_val_sint32),
        8 => scalar!(i64, get_field_sint64, set_val_sint64),
        9 => scalar!(f32, get_field_float32, set_val_float32),
        10 => scalar!(f64, get_field_float64, set_val_float64),
        11 => {
            let mut b = [0u8; 1];
            let ok = rec.get_field_uint8(&mut b, 1);
            if ok {
                var.set_val_bool(b[0] != 0);
            }
            ok
        }
        12 => {
            let mut b = [0u8; 1];
            let ok = rec.get_field_uint8(&mut b, 1);
            if ok {
                var.set_val_rz_char(b[0].cast_signed());
            }
            ok
        }
        0 => true,
        _ => false,
    };
    if ok {
        *v = Some(var);
    }
    ok
}

/// Shared body of `set_field_variant` for the serial records.
pub(crate) fn set_field_variant_base<R: PersistDBSerialRecord + ?Sized>(rec: &R, v: &dyn VariantInterface) -> bool {
    let rz = v.get_type();
    let Some(&db) = RZ_TO_DB_TABLE.get((rz & 0x7fff) as usize) else { return false };
    let ty = (rz & 0x8000) | db;
    if !rec.set_field_uint32(ty) {
        return false;
    }
    /// The `count` elements a Ref* pointer gives (the original reads them through it).
    fn elems<'a, T>(p: *const T, n: u32) -> &'a [T] {
        if n == 0 {
            return &[];
        }
        assert!(!p.is_null(), "SetFieldVariant: Ref* null with a count (the original reads through it)");
        // SAFETY: the variant's array holds `count` elements of its type.
        unsafe { std::slice::from_raw_parts(p, n as usize) }
    }
    let n = v.get_count();
    match ty {
        0 => true,
        0x8000 => rec.set_field_uint32(n) && rec.set_field_void(elems(v.ref_void() as *const u8, n)),
        12 | 17 => rec.set_field_uint8(v.as_rz_char_2().cast_unsigned()),
        1 => rec.set_field_uint8(v.as_uint8_2()),
        2 => rec.set_field_uint16(v.as_uint16_2()),
        3 => rec.set_field_uint32(v.as_uint32_2()),
        4 => rec.set_field_uint64(v.as_uint64_2()),
        5 => rec.set_field_sint8(v.as_sint8_2()),
        6 => rec.set_field_sint16(v.as_sint16_2()),
        7 => rec.set_field_sint32(v.as_sint32_2()),
        8 => rec.set_field_sint64(v.as_sint64_2()),
        9 => rec.set_field_float32(v.as_float32_2()),
        10 => rec.set_field_float64(v.as_float64_2()),
        11 => rec.set_field_uint8(u8::from(v.as_bool_2())),
        16 => rec.set_field_uint16(v.as_rz_unicode_char_2()),
        0x8001 => rec.set_field_uint32(n) && rec.set_field_uint8_array(&v.uint8_values()),
        0x8002 => rec.set_field_uint32(n) && rec.set_field_uint16_array(&v.uint16_values()),
        0x8003 => rec.set_field_uint32(n) && rec.set_field_uint32_array(&v.uint32_values()),
        0x8004 => rec.set_field_uint32(n) && rec.set_field_uint64_array(&v.uint64_values()),
        0x8005 => rec.set_field_uint32(n) && rec.set_field_sint8_array(&v.sint8_values()),
        0x8006 => rec.set_field_uint32(n) && rec.set_field_sint16_array(&v.sint16_values()),
        0x8007 => rec.set_field_uint32(n) && rec.set_field_sint32_array(&v.sint32_values()),
        0x8008 => rec.set_field_uint32(n) && rec.set_field_sint64_array(&v.sint64_values()),
        0x8009 => rec.set_field_uint32(n) && rec.set_field_float32_array(&v.float32_values()),
        0x800a => rec.set_field_uint32(n) && rec.set_field_float64_array(&v.float64_values()),
        0x800b => {
            rec.set_field_uint32(n)
                && rec.set_field_void(&v.bool_values().iter().map(|&b| u8::from(b)).collect::<Vec<u8>>())
        }
        0x8010 => rec.set_field_uint32(n) && rec.set_field_uint16_array(elems(v.ref_rz_unicode_char(), n)),
        0x8011 => rec.set_field_uint32(n) && rec.set_field_uint8_array(elems(v.ref_char() as *const u8, n)),
        0x800c => {
            let b = elems(v.ref_rz_char() as *const u8, n);
            rec.set_field_string(&EngineString::from_str(&String::from_utf8_lossy(b)))
        }
        _ => false,
    }
}

// Getters read the value's bytes through `get_field_void` and swap them when the byte-order flag is clear (never the case here); the return is the read's result. A failed read leaves the value unchanged.
// Setters write the little-endian bytes through `set_field_void`.
serial_record_base!(ReadRecord, {
    /// Returns this record as the `PersistDBRecord` interface, the embedded sub-object at offset 8.
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        Some(self.me.upgrade()? as Rc<dyn PersistDBRecord>)
    }
    /// Raw read of `count` bytes; the RAM-backed and file-backed behaviour is as described for `read_void`.
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool {
        self.read_void(dst, count)
    }

    fn set_field_void(&self, src: &[u8]) -> bool {
        self.write_void(src)
    }
    /// Returns the record's size.
    fn get_size(&self) -> u32 {
        self.cur_size()
    }
    /// RAM-backed and file-backed records: fail and return false.
    /// Write record: if open, resizes the vector (zero-filled when growing) and returns true.
    fn set_size(&self, size: u32) -> bool {
        if self.kind == RecordKind::Write && self.st.get().open {
            self.data.borrow_mut().resize(size as usize, 0);
            return true;
        }
        false
    }
    /// Returns the current position.
    fn get_position(&self) -> u32 {
        self.st.get().position
    }
    /// RAM-backed and file-backed records: succeed only when open and the position is below the size.
    /// Write record: succeeds when open, at any position.
    fn seek_absolute(&self, pos: u32) -> bool {
        if self.kind == RecordKind::Write && self.st.get().open {
            self.set_position(pos);
            return true;
        }
        if !self.st.get().open || self.size <= pos {
            return false;
        }
        self.set_position(pos);
        true
    }
    /// RAM-backed record: the signed sum fails if it is negative or at/after the size.
    /// File-backed record: the unsigned sum fails if it is at/after the size.
    /// Write record: fails if the signed position plus delta is below 0; otherwise seeks absolutely.
    fn seek_relative(&self, delta: i32) -> bool {
        if self.kind == RecordKind::Write {
            let v = (self.st.get().position.cast_signed()).wrapping_add(delta);
            return v >= 0 && self.seek_absolute(v.cast_unsigned());
        }
        if !self.st.get().open {
            return false;
        }
        let v = match self.kind {
            RecordKind::Ram => {
                let v3 = delta.wrapping_add(self.st.get().position.cast_signed());
                if v3 < 0 || v3 >= self.size.cast_signed() {
                    return false;
                }
                v3.cast_unsigned()
            }
            RecordKind::PackedFile | RecordKind::Write => {
                let v3 = (delta.cast_unsigned()).wrapping_add(self.st.get().position);
                if v3 >= self.size {
                    return false;
                }
                v3
            }
        };
        self.set_position(v);
        true
    }
});

/// The DB segment over a packed file, exposing the `av_iface::PersistDBSegment` interface. The file side is [`PackedFileSegment`].
pub struct DBSegmentPackedFile {
    /// Self handle: the records it opens hold their segment (`ReadRecord::new(.., self.me)`).
    me: Weak<DBSegmentPackedFile>,
    pub inner: Rc<PackedFileSegment>,
    /// The open records, a multimap from `PersistResourceKey` to `ReadRecord` (a new record goes
    /// after the ones of the same key).
    open_records: RefCell<Vec<Rc<ReadRecord>>>,
    /// The write mode's file state (Open with the write bit); `None` otherwise.
    writer: RefCell<Option<PackedFileWriter>>,
    /// Set when the segment has been initialized.
    initialized: Cell<bool>,
}

impl DBSegmentPackedFile {
    /// Creates a new, empty segment.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| DBSegmentPackedFile {
            me: me.clone(),
            inner: PackedFileSegment::new(),
            open_records: RefCell::new(Vec::new()),
            writer: RefCell::new(None),
            initialized: Cell::new(false),
        })
    }

    /// Opens a record for reading (mode bit 0); write mode (bit 1) is not supported here. A closed segment or a mode without the read bit returns None.
    /// A key already open read-only returns a new record of the same kind over the same bytes (RAM: the shared buffer, with state value 2; file: the same span, with state value 1).
    /// Otherwise the index is consulted: a key not in the index returns None; a compressed record gives a RAM-backed record over its decompressed bytes; an index size above 512 gives a file-backed record; anything else gives a RAM-backed record over its span.
    /// The record is kept in the segment's current-record slot.
    pub fn do_open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<ReadRecord>> {
        if !self.is_open() {
            return None;
        }
        if mode & 2 != 0 {
            return self.do_open_record_for_write(key);
        }
        if mode & 1 == 0 {
            return None;
        }
        let existing = self.open_records.borrow().iter().find(|r| r.key == *key).cloned();
        let rec = if let Some(r) = existing {
            if r.access_flags & 2 != 0 {
                return None;
            }
            ReadRecord::new(*key, r.kind, r.data.clone(), self.me.clone())
        } else {
            let index_size = self.idx_size(key)?;
            let kind = if !self.is_compressed(key) && index_size > RAM_RECORD_MAX_SIZE {
                RecordKind::PackedFile
            } else {
                RecordKind::Ram
            };
            let bytes = self.read_bytes(key)?;
            ReadRecord::new(*key, kind, Rc::new(RefCell::new(bytes)), self.me.clone())
        };
        self.insert_open(&rec);
        Some(rec)
    }

    /// Keeps a shared reference to the record and inserts it into the open records, after the
    /// records of the same key.
    fn insert_open(&self, rec: &Rc<ReadRecord>) {
        let key = rec.key;
        let mut open = self.open_records.borrow_mut();
        let at = open.iter().rposition(|r| key_order(&r.key) <= key_order(&key)).map_or(0, |i| i + 1);
        open.insert(at, rec.clone());
    }

    /// This exists only in Avenue: a write to this file drops the decompressed bytes any reader of
    /// the path cached (`crate::res::invalidate_decoded_path`).
    fn invalidate_decoded(&self) {
        crate::res::invalidate_decoded_path(&self.inner.get_path());
    }

    /// The index size of a key: the writer's index when open for writing, else the reader's.
    fn idx_size(&self, key: &PersistResourceKey) -> Option<u32> {
        match &*self.writer.borrow() {
            Some(w) => w.index_entry(key).map(|e| e.1),
            None => self.inner.index_size(key),
        }
    }
    /// Whether the key is in the compressed set.
    fn is_compressed(&self, key: &PersistResourceKey) -> bool {
        match &*self.writer.borrow() {
            Some(w) => w.compressed_size(key).is_some(),
            None => self.inner.is_compressed(key),
        }
    }
    /// The record's bytes (decompressed when compressed).
    fn read_bytes(&self, key: &PersistResourceKey) -> Option<Vec<u8>> {
        match &mut *self.writer.borrow_mut() {
            Some(w) => w.read_record(key),
            None => self.inner.read_record(key),
        }
    }
    /// Whether a record of the key is open (searches the open records).
    fn key_is_open(&self, key: &PersistResourceKey) -> bool {
        self.open_records.borrow().iter().any(|r| r.key == *key)
    }

    /// Opens a record for writing. A key already open returns None.
    /// A key not in the index gets the result of `do_create_new_record`.
    /// A compressed record gives a write record over its decompressed bytes (None if decompression fails); otherwise a write record over the record's span in the file.
    /// The record is kept in the segment's current-record slot.
    fn do_open_record_for_write(&self, key: &PersistResourceKey) -> Option<Rc<ReadRecord>> {
        if self.writer.borrow().as_ref().is_none_or(|w| w.mode & 2 == 0) || self.key_is_open(key) {
            return None;
        }
        if self.idx_size(key).is_none() {
            return self.do_create_new_record(key);
        }
        let bytes = self.read_bytes(key)?;
        let rec = ReadRecord::new_write(*key, bytes, self.me.clone());
        self.insert_open(&rec);
        Some(rec)
    }

    /// Write mode: creates a new empty write record for a key that is neither in the index nor open. The caller and the segment's current-record slot each hold a reference.
    pub fn do_create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<ReadRecord>> {
        if self.writer.borrow().as_ref().is_none_or(|w| w.mode & 2 == 0) {
            return None;
        }
        if self.idx_size(key).is_some() || self.key_is_open(key) {
            return None;
        }
        let rec = ReadRecord::new_write(*key, Vec::new(), self.me.clone());
        self.insert_open(&rec);
        Some(rec)
    }

    /// Aborts an open record: if the record is among the open ones of its key, it is post-closed, released and removed, and the result is true (nothing is written). Otherwise the result is false.
    pub fn do_abort_record(&self, rec: &dyn Object) -> bool {
        if !self.is_open() {
            return false;
        }
        let addr = std::ptr::from_ref::<dyn Object>(rec).cast::<()>();
        let mut open = self.open_records.borrow_mut();
        let Some(i) = open.iter().position(|r| Rc::as_ptr(r).cast::<()>() == addr) else { return false };
        let r = open.remove(i);
        r.post_close();
        true
    }

    /// Closes every open record. They are collected, each with a reference held, in the order they were opened, and each is closed through its record interface.
    fn close_open_records(&self) -> bool {
        let list: Vec<Rc<ReadRecord>> = self.open_records.borrow().clone();
        for r in &list {
            let mut p: Option<Rc<dyn PersistDBRecord>> = Some(r.clone());
            self.close_record_2(&mut p);
        }
        true
    }

    /// If the segment is closed, returns 0. Otherwise the record is looked up among the open ones of its key. If found, it is post-closed, released and removed, and the result is 1; in write mode its data is written out first. If not found, returns 0.
    pub fn do_close_record(&self, rec: &dyn Object) -> bool {
        if !self.is_open() {
            return false;
        }
        let addr = std::ptr::from_ref::<dyn Object>(rec).cast::<()>();
        let mut open = self.open_records.borrow_mut();
        let Some(i) = open.iter().position(|r| Rc::as_ptr(r).cast::<()>() == addr) else { return false };
        let r = open.remove(i);
        drop(open);
        if r.access_flags & 2 != 0 {
            // Write mode only; its result is not checked.
            let bytes = r.data.borrow().clone();
            if let Some(w) = self.writer.borrow_mut().as_mut().filter(|w| w.mode & 2 != 0) {
                w.write_record_internal(&r.key, &bytes);
            }
            self.invalidate_decoded();
        }
        r.post_close();
        true
    }
}

/// Orders resource keys by type, group, then instance.
fn key_order(k: &PersistResourceKey) -> (u32, u32, u32) {
    (k.type_id, k.group_id, k.instance_id)
}

impl Object for DBSegmentPackedFile {
    // Answers queries for PersistDBSegment and Object, adding a reference, and also for the concrete segment ID ([`IID_PORT_DB_SEGMENT_PACKED_FILE`]).
    framework::interfaces! { DBSegmentPackedFile {
        dyn PersistDBSegment,
        dyn Object,
        struct DBSegmentPackedFile,
    } }
}

impl PersistDBSegment for DBSegmentPackedFile {
    fn init(&self) -> bool {
        self.initialized.set(true);
        ResSegment::init(&*self.inner)
    }
    fn shutdown(&self) -> bool {
        if self.is_open() {
            self.close();
        }
        self.initialized.set(false);
        ResSegment::shutdown(&*self.inner)
    }
    /// Fails if already open, if no path is set, if no mode is given, or if not initialised: returns 0. With the write bit the file opens through [`PackedFileWriter::open`] (mode 2, or 3 with read). Read only, it opens the reader (`res::PackedFileSegment`).
    fn open(&self, read: bool, write: bool) -> bool {
        if write {
            let path = self.inner.get_path();
            if self.is_open() || path.is_empty() || !self.initialized.get() {
                return false;
            }
            // This exists only in Avenue: unmap the path's read-only memory maps before the writer
            // can truncate it.
            crate::res::note_path_written(&path);
            let Some(w) = PackedFileWriter::open(&path, read) else { return false };
            *self.writer.borrow_mut() = Some(w);
            note_segment_mutation();
            self.invalidate_decoded();
            return true;
        }
        ResSegment::open(&*self.inner, read, write)
    }
    /// True when the mode bits show open (mode & 3). A writer left closed by `CompactDatabase` is not open.
    fn is_open(&self) -> bool {
        self.inner.is_open()
            || self.writer.borrow().as_ref().is_some_and(super::db_segment_write::PackedFileWriter::is_open)
    }
    /// Closes the segment. Only in write mode are the open records closed and the writer flushed. In read mode the open records stay in place: a RAM record keeps reading, while a file record's read fails because the file is closed.
    /// In write mode: closes the open records, then flushes (its result is the return value), then drops the maps and the file. Then the index, sets and file are released.
    fn close(&self) -> u32 {
        if self.writer.borrow().as_ref().is_some_and(|w| !w.is_open()) {
            // Left closed by CompactDatabase: mode & 3 == 0, 1 at once.
            self.writer.borrow_mut().take();
            note_segment_mutation();
            return 1;
        }
        if self.writer.borrow().is_some() {
            let ok = self.close_open_records();
            let w = self.writer.borrow_mut().take().expect("write mode");
            note_segment_mutation();
            let flushed = w.close();
            self.invalidate_decoded();
            return u32::from(ok && flushed);
        }
        if !self.inner.is_open() {
            return 1;
        }
        u32::from(ResSegment::close(&*self.inner))
    }
    /// Not open for writing: returns 1. Otherwise returns the writer's flush result.
    fn flush(&self) -> bool {
        match &mut *self.writer.borrow_mut() {
            Some(w) => w.flush(self.open_records.borrow().len()),
            None => true,
        }
    }
    fn get_path(&self, out_path: &mut EngineString) {
        *out_path = EngineString::from_str(&self.inner.get_path());
    }
    /// Refused while the segment is open.
    fn set_path(&self, path: &EngineString) -> u32 {
        u32::from(self.inner.set_path(path.as_str()))
    }
    /// Enters the critical section; returns 1.
    fn lock(&self) -> bool {
        true
    }
    fn unlock(&self) -> bool {
        true
    }
    framework::delegate! { to self.inner;
        fn get_segment_id(&self) -> u32;
        fn set_segment_id(&self, segment_id: u32) -> bool;
    }
    /// Without a filter, returns the index size.
    fn get_record_count(&self, key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        if key_filter.is_some() {
            // Returns the number of keys the filtered key listing gives.
            return crate::res::packed_file_key_list(&self.inner, None, key_filter);
        }
        self.inner.get_record_count()
    }
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        crate::res::packed_file_key_list(&self.inner, out_list.map(|l| &**l), key_filter)
    }
    /// Lists all keys with no filter; returns whether the count is nonzero.
    fn get_resource_key_list_2(&self, out_list: &dyn PersistResourceKeyListInterface) -> bool {
        crate::res::packed_file_key_list(&self.inner, Some(out_list), None) != 0
    }
    /// Looks for a record of the key in the index, then among open records.
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        if !self.is_open() {
            return 0;
        }
        u32::from(self.idx_size(key).is_some() || self.key_is_open(key))
    }
    /// A file open read-only offers its index. It does not while a writer is attached, nor while a
    /// record from an earlier open holds a key the index lacks.
    fn for_each_static_key(&self, f: &mut dyn FnMut(PersistResourceKey)) -> bool {
        if self.writer.borrow().is_some()
            || !self.inner.is_open()
            || self.open_records.borrow().iter().any(|r| self.inner.index_size(&r.key).is_none())
        {
            return false;
        }
        self.inner.for_each_index_key(f);
        true
    }
    /// Returns -1 if the segment is closed or the record is missing. For a compressed record, returns its decompressed size; otherwise the index size.
    fn get_record_size(&self, key: &PersistResourceKey) -> u32 {
        if !self.is_open() {
            return u32::MAX;
        }
        if let Some(w) = &*self.writer.borrow() {
            return w.compressed_size(key).or_else(|| w.index_entry(key).map(|e| e.1)).unwrap_or(u32::MAX);
        }
        self.inner.get_record_size(key).unwrap_or(u32::MAX)
    }
    fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        self.do_open_record(key, mode).map(|r| r as Rc<dyn PersistDBRecord>)
    }
    /// Creates a new record, under the lock.
    fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        self.do_create_new_record(key).map(|r| r as Rc<dyn PersistDBRecord>)
    }
    fn close_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        let r = record.expect("CloseRecord(0): the original dereferences it");
        u32::from(self.do_close_record(&**r as &dyn Object))
    }
    /// Closes the record. If it closes, the pointer is released (dropped) and the result is true.
    fn close_record_2(&self, record_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        if self.close_record(record_handle.as_ref()).trunc::<u8>() == 0 {
            return false;
        }
        *record_handle = None;
        true
    }
    /// Runs the abort under the segment lock.
    fn abort_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        let r = record.expect("AbortRecord(0): the original dereferences it");
        u32::from(self.do_abort_record(&**r as &dyn Object))
    }
    /// Aborts the record through the pointer. If it is aborted, the pointer is released (dropped) and the result is true.
    fn abort_record_2(&self, record_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        if self.abort_record(record_handle.as_ref()).trunc::<u8>() == 0 {
            return false;
        }
        *record_handle = None;
        true
    }
    /// In write mode, deletes a record only if its key is not open and it is in the index: the record is dropped and its span freed.
    fn delete_record(&self, key: &PersistResourceKey) -> u32 {
        if self.key_is_open(key) {
            return 0;
        }
        let r = match &mut *self.writer.borrow_mut() {
            Some(w) if w.mode & 2 != 0 => u32::from(w.do_delete_record(key)),
            _ => 0,
        };
        if r != 0 {
            self.invalidate_decoded();
        }
        r
    }
    /// If not open for reading, or there is no index entry, sets *size to 0 and returns -1. For a null buffer, sets *size to 0 and reports the record's size (decompressed size for a compressed one). Otherwise a compressed record is decompressed into the buffer; an uncompressed one gives min(index size, *size) bytes from the file. *size is set to the bytes given, and that is also returned.
    fn read_record(&self, key: &PersistResourceKey, buffer: *mut c_void, size: &mut u32) -> u32 {
        if !self.is_open() {
            *size = 0;
            return u32::MAX;
        }
        let Some(index_size) = self.idx_size(key) else {
            *size = 0;
            return u32::MAX;
        };
        let compressed = self.is_compressed(key);
        if buffer.is_null() {
            *size = 0;
            return if compressed { PersistDBSegment::get_record_size(self, key) } else { index_size };
        }
        let got = match self.read_bytes(key) {
            Some(bytes) if compressed => {
                // Decompresses into the caller's buffer only when `*size >= decompressed length` and `*size != 0`, and then *size becomes the length. Otherwise nothing is touched and it still returns 1, so the read hands back the caller's *size with the buffer as it was.
                if bytes.len().trunc::<u32>() > *size || *size == 0 {
                    return *size;
                }
                // SAFETY: the caller's buffer holds *a2 bytes (the original's contract).
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len()) };
                bytes.len().trunc::<u32>()
            }
            Some(bytes) => {
                let n = index_size.min(*size) as usize;
                // SAFETY: as above; n <= *a2.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), n) };
                n.trunc::<u32>()
            }
            None => 0,
        };
        *size = got;
        got
    }
    /// In write mode, and only if the key is not open, writes the record; otherwise returns 0.
    fn write_record(&self, key: &PersistResourceKey, buffer: *mut c_void, size: u32) -> u32 {
        if self.key_is_open(key) {
            return 0;
        }
        let data: &[u8] = if size == 0 || buffer.is_null() {
            &[]
        } else {
            // SAFETY: the caller's buffer holds a2 bytes (the original's contract).
            unsafe { std::slice::from_raw_parts(buffer as *const u8, size as usize) }
        };
        let r = match &mut *self.writer.borrow_mut() {
            Some(w) if w.mode & 2 != 0 => u32::from(w.do_write_record(key, data)),
            _ => 0,
        };
        if r != 0 {
            self.invalidate_decoded();
        }
        r
    }
    /// Once only: sets the path (when given) and the segment ID, and returns 1.
    fn init_2(&self, segment_id: u32, path: Option<&EngineString>, _a2: bool) -> bool {
        if !self.initialized.get() {
            self.init();
            if let Some(p) = path {
                self.inner.set_path(p.as_str());
            }
            self.inner.set_segment_id(segment_id);
        }
        true
    }
}

#[cfg(test)]
mod get_key_tests {
    use super::*;

    /// The record's key (type, group, instance) is returned through the interface, for read and write records alike.
    #[test]
    fn record_get_key_returns_its_key() {
        let key = PersistResourceKey { type_id: 0x1234, group_id: 0x56, instance_id: 0x78 };
        let w = ReadRecord::new_write(key, vec![1, 2, 3], Weak::new());
        let r: Rc<dyn PersistDBRecord> = w;
        let k = r.get_key();
        assert_eq!((k.type_id, k.group_id, k.instance_id), (0x1234, 0x56, 0x78));
        let rd = ReadRecord::new(key, RecordKind::Write, Rc::new(RefCell::new(vec![])), Weak::new());
        assert_eq!(PersistDBRecord::get_key(&*rd).instance_id, 0x78);
    }
}

// ---------------------------------------------------------------------------------------------
// The output stream and input stream bases of the serial record.
// ---------------------------------------------------------------------------------------------

/// The record's input-stream face, which the effects resource reader uses to read the shipped effects. The record is opened with `true`, so numbers are read as stored (little endian, no byte swap). Reads go through the record's field-read path, and the get-X calls are `GetVoid(&v, size)`.
impl IStream for ReadRecord {
    /// Skips the given number of bytes by seeking relative to the current position.
    fn skip(&self, count: u32) -> bool {
        PersistDBSerialRecord::seek_relative(self, count.cast_signed())
    }
    fn get_sint8(&self, out: &mut i8) -> bool {
        self.read_bytes(1).map(|b| *out = b[0].cast_signed()).is_some()
    }
    fn get_uint8(&self, out: &mut u8) -> bool {
        self.read_bytes(1).map(|b| *out = b[0]).is_some()
    }
    fn get_sint16(&self, out: &mut i16) -> bool {
        self.read_bytes(2).map(|b| *out = i16::from_le_bytes([b[0], b[1]])).is_some()
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        self.read_bytes(2).map(|b| *out = u16::from_le_bytes([b[0], b[1]])).is_some()
    }
    fn get_sint32(&self, out: &mut i32) -> bool {
        self.read_bytes(4).map(|b| *out = i32::from_le_bytes([b[0], b[1], b[2], b[3]])).is_some()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        self.read_bytes(4).map(|b| *out = u32::from_le_bytes([b[0], b[1], b[2], b[3]])).is_some()
    }
    fn get_sint64(&self, out: &mut i64) -> bool {
        self.read_bytes(8).map(|b| *out = i64::from_le_bytes(b[..8].try_into().expect("8 bytes"))).is_some()
    }
    fn get_uint64(&self, out: &mut u64) -> bool {
        self.read_bytes(8).map(|b| *out = u64::from_le_bytes(b[..8].try_into().expect("8 bytes"))).is_some()
    }
    fn get_float32(&self, out: &mut f32) -> bool {
        self.read_bytes(4).map(|b| *out = f32::from_le_bytes([b[0], b[1], b[2], b[3]])).is_some()
    }
    fn get_float64(&self, out: &mut f64) -> bool {
        self.read_bytes(8).map(|b| *out = f64::from_le_bytes(b[..8].try_into().expect("8 bytes"))).is_some()
    }
    /// Always returns 0.
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        0
    }
    /// Reads a string field.
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool {
        PersistDBSerialRecord::get_field_string(self, out_string)
    }
    /// Reads the object from this stream by calling its Read.
    fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        serializable.read(self)
    }
    /// Reads the given number of bytes from the field into the buffer.
    fn get_void(&self, out: &mut [u8]) -> bool {
        match self.read_bytes(out.len().trunc::<u32>()) {
            Some(b) => {
                out.copy_from_slice(&b[..out.len()]);
                true
            }
            None => false,
        }
    }
    /// Always reports no error, i.e. `false`.
    fn get_error(&self) -> bool {
        false
    }
    /// Stores the given variant as this stream's user data. The new variant is retained and the previous one is released (the `Rc`s handle the reference counts).
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>) {
        *self.istream_user_data.borrow_mut() = variant.cloned();
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.istream_user_data.borrow().clone()
    }
}

/// This implements the output-stream interface. Each typed setter forwards to `set_void` with the value's bytes and size, and the record stores them as raw field data.
/// The constructor's `true` value is stored as-is.
impl OStream for ReadRecord {
    /// Flush is a no-op; there is nothing to write out.
    fn flush(&self) {}
    fn set_sint8(&self, sint8_value: i8) -> bool {
        self.write_void(&[sint8_value.cast_unsigned()])
    }
    fn set_uint8(&self, uint8_value: u8) -> bool {
        self.write_void(&[uint8_value])
    }
    fn set_sint16(&self, sint16_value: i16) -> bool {
        self.write_void(&sint16_value.to_le_bytes())
    }
    fn set_uint16(&self, uint16_value: u16) -> bool {
        self.write_void(&uint16_value.to_le_bytes())
    }
    fn set_sint32(&self, sint32_value: i32) -> bool {
        self.write_void(&sint32_value.to_le_bytes())
    }
    fn set_uint32(&self, uint32_value: u32) -> bool {
        self.write_void(&uint32_value.to_le_bytes())
    }
    fn set_sint64(&self, sint64_value: i64) -> bool {
        self.write_void(&sint64_value.to_le_bytes())
    }
    fn set_uint64(&self, uint64_value: u64) -> bool {
        self.write_void(&uint64_value.to_le_bytes())
    }
    fn set_float32(&self, float32_value: f32) -> bool {
        self.write_void(&float32_value.to_le_bytes())
    }
    fn set_float64(&self, float64_value: f64) -> bool {
        self.write_void(&float64_value.to_le_bytes())
    }
    /// Converts the C string into a string value and stores it as a string field via `set_gz_str`.
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let text = value.to_string_lossy().into_owned();
        u32::from(PersistDBSerialRecord::set_field_string(self, &EngineString::from_str(&text)))
    }
    /// Stores the given string value as a string field on this record.
    fn set_gz_str(&self, string: &EngineString) -> bool {
        PersistDBSerialRecord::set_field_string(self, string)
    }
    /// Serializes the given object by having it write itself into this stream.
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        serializable.write(self)
    }
    /// Stores `a1` bytes starting at `a0` as raw field data on this record.
    fn set_void(&self, value: &[u8]) -> bool {
        self.write_void(value)
    }
    /// Always reports no error, i.e. `false`.
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>) {
        *self.ostream_user_data.borrow_mut() = variant.cloned();
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.ostream_user_data.borrow().clone()
    }
}

#[cfg(test)]
mod tests_record_streams;

#[cfg(test)]
mod tests_count_bounds {
    use super::*;

    fn reads_variant(ty: u32, count: u32) -> bool {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&ty.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&[1; 16]);
        let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        let r = ReadRecord::detached(key, bytes, false);
        let mut v = None;
        r.get_field_variant(&mut v)
    }

    #[test]
    fn variant_array_count_ffffffff_is_rejected() {
        for ty in [0x8000, 0x8001, 0x8003, 0x800a, 0x800b, 0x8010, 0x8011] {
            assert!(!reads_variant(ty, u32::MAX), "type {ty:#x}");
            assert!(reads_variant(ty, 2), "type {ty:#x}");
        }
    }

    #[test]
    fn array_read_count_ffffffff_is_rejected() {
        let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        let r = ReadRecord::detached(key, vec![0; 8], false);
        assert!(!r.get_field_uint8(&mut [0; 8], u32::MAX));
        assert!(!r.get_field_uint32_array(&mut [0; 2], 0x3fff_ffff));
    }
}
