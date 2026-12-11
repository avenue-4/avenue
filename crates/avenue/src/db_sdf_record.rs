//! A record backed by one loose file on disk, read and written directly through a file handle.
//! Its fields are the serial record base (key, access flags, segment), an open flag, the file, a backup file, and a mode: 1 read, 2 read-write over a backup, 3 write.
//! The file is a `std::fs::File` opened with matching POSIX flags: access 1/2/3 maps to read-only/write-only/read-write, and the disposition values map to exclusive create, create-and-truncate, none, create, or truncate. Buffering is not replicated; the bytes reaching the file are the same.

use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::rc::{Rc, Weak};

use av_iface::{
    EngineString, IStream, OStream, Object, PersistDBRecord, PersistDBSegment, PersistDBSerialRecord,
    PersistResourceKey, Serializable, VariantInterface,
};

/// Interface ID of `PersistDBSDFRecord`.
pub const IID_IGZ_PERSIST_DB_SDF_RECORD: u32 = 0x856c_8d04;
framework::interface_id!(dyn PersistDBSDFRecord = IID_IGZ_PERSIST_DB_SDF_RECORD);

/// Flag: the record is read-only.
pub const SDF_READ: u32 = 1;
/// Read-write over a temp backup of the file (put back on Abort, removed on Close).
pub const SDF_READ_WRITE: u32 = 2;
/// Write only.
pub const SDF_WRITE: u32 = 3;

/// Seek method values 0, 1 and 2 map to the file's begin, current and end seek origins.
pub const SDF_SEEK_TRANSLATION: [u32; 3] = [0, 1, 2];

/// The methods specific to this record, beyond those of the serial record base.
pub trait PersistDBSDFRecord: Object {
    /// Reads up to `n` bytes into `dst` and returns the number read.
    fn read(&self, dst: &mut [u8], n: u32) -> u32;
    /// Writes `src` and returns the number of bytes written.
    fn write(&self, src: &[u8]) -> u32;
    /// Writes the current position into `pos`.
    fn tell(&self, pos: &mut u32) -> bool;
    /// Seeks to `pos` using the given seek method.
    fn seek(&self, pos: u32, method: u32) -> bool;
    /// Flushes the record.
    fn flush(&self);
    /// The open file's full path, or `None` when the record is closed.
    fn path(&self) -> Option<EngineString>;
    /// The open file's name (path stripped of its directories), or `None` when closed.
    fn name(&self) -> Option<EngineString>;
    /// The open file's extension (with its leading dot), or `None` when closed.
    fn extension(&self) -> Option<EngineString>;
    /// Initialises the record for the given key, file path and flags.
    fn init(&self, key: &PersistResourceKey, path: &EngineString, flags: u32) -> bool;
    /// Closes the record's files and returns success.
    fn close_internal(&self) -> bool;
    /// Aborts the record and returns success.
    fn abort_internal(&self) -> bool;
}

/// A file, used for the record's main data and for its backup (`backup`): its path and the open
/// descriptor.
/// The open flag, which the record's destructor tests.
#[derive(Default)]
struct SdfFile {
    path: String,
    file: Option<File>,
}

impl SdfFile {
    /// Opens the file with the given access and disposition modes.
    fn open(&mut self, access: u32, disposition: u32) -> bool {
        let mut o = OpenOptions::new();
        match access {
            2 => o.write(true),
            3 => o.read(true).write(true),
            _ => o.read(true),
        };
        match disposition {
            // O_CREAT | O_TRUNC
            1 => {
                o.create(true).truncate(true);
            }
            // O_CREAT
            3 => {
                o.create(true);
            }
            // O_TRUNC (on an existing file)
            4 => {
                o.truncate(true);
            }
            // 0: O_EXCL without O_CREAT (POSIX leaves it to the system; Darwin ignores it): an
            // existing file. 2: none.
            _ => {}
        }
        match o.open(&self.path) {
            Ok(f) => {
                self.file = Some(f);
                true
            }
            Err(_) => false,
        }
    }
    fn is_open(&self) -> bool {
        self.file.is_some()
    }
    /// Closes the file.
    fn close(&mut self) {
        self.file = None;
    }
    /// Length of the file in bytes, or `u32::MAX` when the file is closed.
    fn length(&self) -> u32 {
        self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(u32::MAX, |m| m.len().trunc::<u32>())
    }
    /// Current position in the file.
    fn position(&mut self) -> u32 {
        self.file
            .as_mut()
            .and_then(|f| f.stream_position().ok())
            .map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>)
    }
    /// Reads up to `n` bytes, returning however many the file provides.
    fn read_with_count(&mut self, dst: &mut [u8], n: u32) -> u32 {
        let Some(f) = self.file.as_mut() else { return 0 };
        let n = (n as usize).min(dst.len());
        let mut got = 0;
        while got < n {
            match f.read(&mut dst[got..n]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        got.trunc::<u32>()
    }
    /// Reads `n` bytes using the count-based read; succeeds only if all `n` bytes were read.
    fn read_all(&mut self, dst: &mut [u8], n: u32) -> bool {
        n as usize <= dst.len() && self.read_with_count(dst, n) == n
    }
    /// Writes `src` and returns the number of bytes written.
    fn write_with_count(&mut self, src: &[u8]) -> u32 {
        let Some(f) = self.file.as_mut() else { return 0 };
        match f.write_all(src) {
            Ok(()) => src.len().trunc::<u32>(),
            Err(_) => 0,
        }
    }
    /// Seeks to `pos` relative to `origin` and returns the new position, or -1 on failure.
    fn seek(&mut self, pos: i64, origin: u32) -> i64 {
        let Some(f) = self.file.as_mut() else { return -1 };
        let from = match origin {
            1 => SeekFrom::Current(pos),
            2 => SeekFrom::End(pos),
            _ => SeekFrom::Start(pos.max(0).cast_unsigned()),
        };
        f.seek(from).map_or(-1, u64::cast_signed)
    }
}

/// DBSDFRecord.
pub struct DBSDFRecord {
    /// Self handle: `AsPersistDBRecord` (an interface method the game calls through `&dyn`) and
    /// `Close` (hands `this` to the segment) give out the object from `&self`.
    me: Weak<DBSDFRecord>,
    segment: RefCell<Option<Rc<dyn PersistDBSegment>>>,
    key: Cell<PersistResourceKey>,
    /// Granted permissions: 1 for read (mode 1), 2 for write (modes 2 and 3).
    access_flags: Cell<u8>,
    open: Cell<bool>,
    file: RefCell<SdfFile>,
    /// The backup used in mode 2.
    backup: RefCell<SdfFile>,
    mode: Cell<u32>,
    /// User data attached to the input stream.
    istream_user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
    /// User data attached to the output stream.
    ostream_user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
}

impl DBSDFRecord {
    /// Creates a closed record over `segment`, which is retained. Both files start empty and the mode is 0.
    pub fn new(segment: Option<Rc<dyn PersistDBSegment>>) -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| DBSDFRecord {
            me: me.clone(),
            segment: RefCell::new(segment),
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            access_flags: Cell::new(0),
            open: Cell::new(false),
            file: RefCell::new(SdfFile::default()),
            backup: RefCell::new(SdfFile::default()),
            mode: Cell::new(0),
            istream_user_data: RefCell::new(None),
            ostream_user_data: RefCell::new(None),
        });
        // The record is its own input and output stream.
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn IStream>));
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn OStream>));
        rc
    }

    /// The mode.
    pub fn mode(&self) -> u32 {
        self.mode.get()
    }
    /// The access flags, stored in `access_flags`.
    pub fn access_flags(&self) -> u8 {
        self.access_flags.get()
    }
    /// Whether the record is open.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }
    /// The segment's pointer.
    pub fn segment(&self) -> Option<Rc<dyn PersistDBSegment>> {
        self.segment.borrow().clone()
    }

    /// Size in bytes, or -1 when closed; otherwise the file length.
    fn sdf_get_size(&self) -> u32 {
        if !self.open.get() {
            return u32::MAX;
        }
        self.file.borrow().length()
    }

    /// Opens the file for reading if needed, then reads `n` bytes into `dst`.
    fn read_void(&self, dst: &mut [u8], n: u32) -> bool {
        if !self.open.get() || self.mode.get() != SDF_READ {
            return false;
        }
        self.file.borrow_mut().read_all(dst, n)
    }

    /// Opens the file for writing if needed, then writes all of `src`.
    fn write_void(&self, src: &[u8]) -> bool {
        if !self.open.get() || (self.mode.get() & !1) != 2 {
            return false;
        }
        self.file.borrow_mut().write_with_count(src) == src.len().trunc::<u32>()
    }

    fn read_scalar<const W: usize>(&self) -> Option<[u8; W]> {
        let mut b = [0u8; W];
        self.read_void(&mut b, W.trunc::<u32>()).then_some(b)
    }

    /// Reads `count` elements of `W` bytes each and passes each to `put` without byte swapping, since the record is little-endian.
    fn read_array<const W: usize>(&self, count: u32, mut put: impl FnMut(usize, [u8; W])) -> bool {
        let Some(n) = count.checked_mul(W.trunc::<u32>()) else { return false };
        // A count that claims more bytes than the file still holds is corrupt: fail before allocating it.
        let len = self.file.borrow().length();
        let pos = self.file.borrow_mut().position();
        if len != u32::MAX && pos != u32::MAX && n > len.saturating_sub(pos) {
            return false;
        }
        let mut b = vec![0u8; n as usize];
        if !self.read_void(&mut b, n) {
            return false;
        }
        for (i, c) in b.as_chunks::<W>().0.iter().enumerate() {
            put(i, *c);
        }
        true
    }

    /// The open-and-read-mode test of `SeekAbsolute` / `SeekRelative`.
    fn readable(&self) -> bool {
        self.open.get() && self.mode.get() == SDF_READ
    }
}

impl Drop for DBSDFRecord {
    /// On drop, aborts the record if either file is still open, then releases its files and segment.
    fn drop(&mut self) {
        if self.file.borrow().is_open() || self.backup.borrow().is_open() {
            self.abort_internal();
        }
    }
}

impl Object for DBSDFRecord {
    // Interface query: answers for the record's own interface (`0x856c8d04`), otherwise defers to the serial record base's interfaces, including the output and input stream interfaces.
    framework::interfaces! { DBSDFRecord {
        dyn PersistDBSDFRecord,
        dyn PersistDBSerialRecord,
        dyn PersistDBRecord,
        dyn Object,
        dyn OStream,
        dyn IStream,
    } }
}

impl PersistDBRecord for DBSDFRecord {
    /// Returns the record's key.
    fn get_key(&self) -> PersistResourceKey {
        self.key.get()
    }
    /// Closes the record. Returns false when there is no segment; otherwise notifies the segment that this record is closed and drops the segment reference.
    fn close(&self) -> bool {
        let Some(seg) = self.segment.borrow_mut().take() else { return false };
        let Some(me) = self.me.upgrade() else { return false };
        let r: Rc<dyn PersistDBRecord> = me;
        seg.close_record(Some(&r)).trunc::<u8>() != 0
    }
    /// The record is its own serial record.
    fn as_serial_record(self: Rc<Self>) -> Option<Rc<dyn PersistDBSerialRecord>> {
        Some(self)
    }
}

crate::db_segment::serial_record_base!(DBSDFRecord, {
    /// Returns this record viewed as a persist DB record.
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        Some(self.me.upgrade()? as Rc<dyn PersistDBRecord>)
    }
    /// Vtable thunk that forwards to the field read.
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool {
        self.read_void(dst, count)
    }
    /// Vtable thunk that forwards to the field write.
    fn set_field_void(&self, src: &[u8]) -> bool {
        self.write_void(src)
    }
    /// Vtable thunk that forwards to the size query.
    fn get_size(&self) -> u32 {
        self.sdf_get_size()
    }
    /// Setting the size is not supported; this is a no-op that reports 0.
    fn set_size(&self, _size: u32) -> bool {
        false
    }
    /// Current position, or -1 when closed.
    fn get_position(&self) -> u32 {
        if !self.open.get() {
            return u32::MAX;
        }
        self.file.borrow_mut().position()
    }
    /// Opens the file for reading if needed, then seeks to an absolute position. Succeeds if the seek does not return -1.
    fn seek_absolute(&self, pos: u32) -> bool {
        if !self.readable() {
            return false;
        }
        self.file.borrow_mut().seek(i64::from(pos.cast_signed()), 0) != -1
    }
    /// Seeks relative to the current position. Otherwise the same as `seek_absolute`.
    fn seek_relative(&self, delta: i32) -> bool {
        if !self.readable() {
            return false;
        }
        self.file.borrow_mut().seek(i64::from(delta), 1) != -1
    }
});

impl PersistDBSDFRecord for DBSDFRecord {
    /// Reads through `ReadWithCount` when the record is open in mode 1, returning the count read, or 0 otherwise.
    fn read(&self, dst: &mut [u8], n: u32) -> u32 {
        if !self.readable() {
            return 0;
        }
        self.file.borrow_mut().read_with_count(dst, n)
    }
    /// Writes through `WriteWithCount` when the record is open and not in mode 1, returning the count written.
    fn write(&self, src: &[u8]) -> u32 {
        if !self.open.get() || self.mode.get() == SDF_READ {
            return 0;
        }
        self.file.borrow_mut().write_with_count(src)
    }
    /// Reports the current position through `pos` (0 when closed) and whether the record is open.
    fn tell(&self, pos: &mut u32) -> bool {
        if !self.open.get() {
            *pos = 0;
            return false;
        }
        *pos = self.file.borrow_mut().position();
        true
    }
    /// Seeks when the record is open and `pos` is not past the length, translating `method` through a 3-entry table; succeeds unless the underlying seek fails. Any method past the table is treated as seeking from the beginning.
    fn seek(&self, pos: u32, method: u32) -> bool {
        if !self.open.get() {
            return false;
        }
        let mut f = self.file.borrow_mut();
        if f.length() < pos {
            return false;
        }
        let origin = SDF_SEEK_TRANSLATION.get(method as usize).copied().unwrap_or(0);
        f.seek(i64::from(pos.cast_signed()), origin) != -1
    }
    /// Flushes the underlying file when the record is open and not in mode 1.
    fn flush(&self) {
        if !self.open.get() || self.mode.get() == SDF_READ {
            return;
        }
        if let Some(f) = self.file.borrow_mut().file.as_mut() {
            let _ = f.flush();
        }
    }
    /// The open file's full path; `None` when the record is closed.
    fn path(&self) -> Option<EngineString> {
        self.open.get().then(|| EngineString::from_str(&self.file.borrow().path))
    }
    /// The open file's name (directories stripped); `None` when the record is closed.
    fn name(&self) -> Option<EngineString> {
        if !self.open.get() {
            return None;
        }
        let mut s = EngineString::new();
        framework::file::get_path_name(&EngineString::from_str(&self.file.borrow().path), &mut s, true);
        Some(s)
    }
    /// The open file's extension (with its leading dot); `None` when the record is closed.
    fn extension(&self) -> Option<EngineString> {
        if !self.open.get() {
            return None;
        }
        let mut s = EngineString::new();
        framework::file::get_path_extension(&EngineString::from_str(&self.file.borrow().path), &mut s);
        Some(s)
    }
    /// Stores the mode and sets access flags: mode 1 gives read access, modes 2 and 3 give write access, and other modes leave the flags unchanged. Returns false if already open. The file is given the path. Mode 2 first copies the file to a new temp path used as a backup; if creating the path or copying fails, returns false. Mode 1 opens an existing file for reading, mode 2 opens an existing file for writing and truncates it, and mode 3 opens for writing with the default disposition. On success the key is stored, the record is marked open, and it returns true. Any other mode, or a failed open, aborts internally and returns false.
    fn init(&self, key: &PersistResourceKey, path: &EngineString, flags: u32) -> bool {
        self.mode.set(flags);
        if flags == SDF_READ {
            self.access_flags.set(1);
        } else if (flags | 1) == 3 {
            self.access_flags.set(2);
        }
        if self.open.get() {
            return false;
        }
        self.file.borrow_mut().path = path.as_str().to_string();
        if self.mode.get() == SDF_READ_WRITE {
            let mut tmp = EngineString::new();
            if !framework::file::make_temp_path_name(&mut tmp, None) {
                return false;
            }
            self.backup.borrow_mut().path = tmp.as_str().to_string();
            // backup.Copy(file, true): the file's path to the backup's.
            if !framework::file::copy(path, &tmp, true) {
                return false;
            }
        }
        let (access, disp) = match self.mode.get() {
            SDF_READ_WRITE => (2, 4),
            SDF_READ => (1, 2),
            SDF_WRITE => (2, 0),
            _ => {
                self.abort_internal();
                return false;
            }
        };
        if !self.file.borrow_mut().open(access, disp) {
            self.abort_internal();
            return false;
        }
        self.key.set(*key);
        self.open.set(true);
        true
    }
    /// Returns false if not open. Otherwise closes the file and, in mode 2, removes the backup and resets the mode to 0; returns true.
    fn close_internal(&self) -> bool {
        if !self.open.get() {
            return false;
        }
        self.open.set(false);
        if self.file.borrow().is_open() {
            self.file.borrow_mut().close();
        }
        if self.mode.get() != SDF_READ_WRITE {
            return true;
        }
        let mut b = self.backup.borrow_mut();
        b.close();
        let _ = std::fs::remove_file(&b.path);
        self.mode.set(0);
        true
    }
    /// Returns false if not open. Otherwise closes the file. In mode 2 the backup is copied back over the file and the mode is reset to 0, returning that copy's result; otherwise returns false.
    fn abort_internal(&self) -> bool {
        if !self.open.get() {
            return false;
        }
        self.open.set(false);
        if self.file.borrow().is_open() {
            self.file.borrow_mut().close();
        }
        if self.mode.get() != SDF_READ_WRITE {
            return false;
        }
        let (src, dst) = (self.backup.borrow().path.clone(), self.file.borrow().path.clone());
        let ok = framework::file::copy(&EngineString::from_str(&src), &EngineString::from_str(&dst), true);
        self.mode.set(0);
        ok
    }
}

impl DBSDFRecord {
    /// Reads a fixed-width value by calling `GetVoid` with its size, which goes through the record's `GetFieldVoid`.
    fn stream_bytes<const W: usize>(&self) -> Option<[u8; W]> {
        self.read_scalar::<W>()
    }
}

/// Numbers are read as stored, since the record is built in little-endian mode, so each getter reads the field bytes directly via `GetFieldVoid`. The impl's shape follows `ReadRecord` in `db_segment`.
impl IStream for DBSDFRecord {
    /// Skips by seeking relative to the current position.
    fn skip(&self, count: u32) -> bool {
        PersistDBSerialRecord::seek_relative(self, count.cast_signed())
    }
    fn get_sint8(&self, out: &mut i8) -> bool {
        self.stream_bytes::<1>().map(|b| *out = i8::from_le_bytes(b)).is_some()
    }
    fn get_uint8(&self, out: &mut u8) -> bool {
        self.stream_bytes::<1>().map(|b| *out = b[0]).is_some()
    }
    fn get_sint16(&self, out: &mut i16) -> bool {
        self.stream_bytes::<2>().map(|b| *out = i16::from_le_bytes(b)).is_some()
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        self.stream_bytes::<2>().map(|b| *out = u16::from_le_bytes(b)).is_some()
    }
    fn get_sint32(&self, out: &mut i32) -> bool {
        self.stream_bytes::<4>().map(|b| *out = i32::from_le_bytes(b)).is_some()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        self.stream_bytes::<4>().map(|b| *out = u32::from_le_bytes(b)).is_some()
    }
    fn get_sint64(&self, out: &mut i64) -> bool {
        self.stream_bytes::<8>().map(|b| *out = i64::from_le_bytes(b)).is_some()
    }
    fn get_uint64(&self, out: &mut u64) -> bool {
        self.stream_bytes::<8>().map(|b| *out = u64::from_le_bytes(b)).is_some()
    }
    fn get_float32(&self, out: &mut f32) -> bool {
        self.stream_bytes::<4>().map(|b| *out = f32::from_le_bytes(b)).is_some()
    }
    fn get_float64(&self, out: &mut f64) -> bool {
        self.stream_bytes::<8>().map(|b| *out = f64::from_le_bytes(b)).is_some()
    }
    /// Always returns 0.
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        0
    }
    /// Reads the string field via `GetFieldString`.
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool {
        PersistDBSerialRecord::get_field_string(self, out_string)
    }
    /// Reads the object from this stream by calling its `Read`.
    fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        serializable.read(self)
    }
    /// Reads the bytes via `GetFieldVoid`.
    fn get_void(&self, out: &mut [u8]) -> bool {
        // Read into a scratch buffer so a failed read leaves `out` untouched.
        let mut b = vec![0u8; out.len()];
        if !self.read_void(&mut b, out.len().trunc::<u32>()) {
            return false;
        }
        out.copy_from_slice(&b);
        true
    }
    /// Always reports no error.
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>) {
        *self.istream_user_data.borrow_mut() = user_data.cloned();
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.istream_user_data.borrow().clone()
    }
}

/// Each value is written as stored: each setter calls `SetVoid` with the value's size, which goes through the record's `SetFieldVoid`.
impl OStream for DBSDFRecord {
    /// Does nothing.
    fn flush(&self) {}
    fn set_sint8(&self, value: i8) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_uint8(&self, value: u8) -> bool {
        self.write_void(&[value])
    }
    fn set_sint16(&self, value: i16) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_uint16(&self, value: u16) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_sint32(&self, value: i32) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_uint32(&self, value: u32) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_sint64(&self, value: i64) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_uint64(&self, value: u64) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_float32(&self, value: f32) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    fn set_float64(&self, value: f64) -> bool {
        self.write_void(&value.to_le_bytes())
    }
    /// Stores the string via `SetFieldString`.
    // The trait fixes the safe signature; the pointer contract is documented on the trait method.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let text = value.to_string_lossy().into_owned();
        u32::from(PersistDBSerialRecord::set_field_string(self, &EngineString::from_str(&text)))
    }
    /// Stores the string via `SetFieldString`.
    fn set_gz_str(&self, rz_string: &EngineString) -> bool {
        PersistDBSerialRecord::set_field_string(self, rz_string)
    }
    /// Serializes the object by calling its `Write` on this stream.
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        serializable.write(self)
    }
    /// Stores the bytes via `SetFieldVoid`.
    fn set_void(&self, value: &[u8]) -> bool {
        self.write_void(value)
    }
    /// Always reports no error.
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
mod tests;

#[cfg(test)]
mod tests_bounded_arrays {
    use super::*;

    /// An array count larger than the rest of the file fails without allocating the claimed size.
    #[test]
    fn array_larger_than_file_fails() {
        let p = std::env::temp_dir().join(format!("sc4port-sdf-array-{}.bin", std::process::id()));
        std::fs::write(&p, [1u8, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        let r = DBSDFRecord::new(None);
        let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        assert!(r.init(&key, &EngineString::from_str(&p.to_string_lossy()), SDF_READ));
        assert!(!r.read_array::<4>(u32::MAX, |_, _| {}));
        assert!(!r.read_array::<4>(3, |_, _| {}));
        let mut got = Vec::new();
        assert!(r.read_array::<4>(2, |i, c| got.push((i, c))));
        assert_eq!(got, [(0, [1, 2, 3, 4]), (1, [5, 6, 7, 8])]);
        drop(r);
        let _ = std::fs::remove_file(p);
    }
}
