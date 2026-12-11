//! Member slots that hold reference-counted COM pointers are modelled as `Option<Rc<..>>`: `AddRef` is a clone and `Release` is a drop.
//! Explicit AddRef/Release calls on counted classes become `framework::refcount::{add_ref, release}`. A balanced AddRef/Release pair within one scope is just the `Rc` clone and is dropped.
//! The interface lookup for another interface becomes `rc.role::<dyn I>()`. A stream held only as a `&dyn` is queried through the typed accessors of [`IStream`]/[`OStream`] (`as_db_segment_*_stream`), whose default uses the legacy `&self` the interface lookup until the stream classes are converted.
//! Pending: the auto-load and auto-save record types (constructors, Close, destructors).

use av_iface::prelude::RoleLookup;
use std::rc::Rc;

use framework::object::InterfaceId;

use av_iface::*;
use framework::cast::*;

/// IID of `DBSegmentInterface`, queried from the `PersistDBSegment` by the stream constructors.
pub const IID_DB_SEGMENT: u32 = 0x4998_99da;

/// Release of a `AutoRefCount` member: clears it and releases what it held.
fn release_member<T: ?Sized + Object>(m: &mut Option<Rc<T>>) {
    if let Some(p) = m.take() {
        framework::refcount::release(&*p); // Release of AutoRefCount<T>::operator= (the member it replaces)
    }
}

/// Assigns a reference-counted member: does nothing if it is already the same object; otherwise adds a reference to the new object, stores it, and releases the old one.
fn assign_member<T: ?Sized + Object>(m: &mut Option<Rc<T>>, p: &Rc<T>) {
    if let Some(old) = m.as_ref()
        && std::ptr::addr_eq(Rc::as_ptr(old), Rc::as_ptr(p))
    {
        return;
    }
    framework::refcount::add_ref(&**p); // AddRef of AutoRefCount<T>::operator= (the member it replaces)
    if let Some(old) = m.replace(p.clone()) {
        framework::refcount::release(&*old); // Release of AutoRefCount<T>::operator= (the member it replaces)
    }
}

/// AutoLoadRecord (sizeof 0x20).
#[derive(Default)]
pub struct AutoLoadRecord {
    /// A reference-counted handle to a persist DB segment.
    pub segment: Option<Rc<dyn PersistDBSegment>>,
    /// A reference-counted handle to a persist DB serial record.
    pub serial_record: Option<Rc<dyn PersistDBSerialRecord>>,
    /// The version read from the record (0xffff in the constructor).
    pub version: u16,
}

impl AutoLoadRecord {
    /// Opens a record identified by type, group and instance on the segment, in mode 1. Returns false if there is no segment.
    /// The segment is stored with an added reference, without an explicit release of any previously held segment.
    /// If opening the record fails, returns false and the segment stays set.
    /// The record is queried for the serial-record interface and stored; if that is refused, returns false.
    /// The version is read as a u16 field. On failure the serial record is released and cleared, the record is closed, and the segment is released and cleared, then false is returned.
    /// The record returned by opening is released on every path after it.
    /// Returns the low byte of the result: 1 on success, 0 otherwise. Callers ignore the value.
    pub fn open_record(
        &mut self,
        seg: Option<&Rc<dyn PersistDBSegment>>,
        type_id: u32,
        group: u32,
        instance: u32,
    ) -> bool {
        let Some(seg) = seg else { return false };
        self.segment = Some(seg.clone());
        framework::refcount::add_ref(&**seg); // Adds a reference to the segment.
        let seg = seg.clone();
        let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
        let Some(rec) = seg.open_record(&key, 1) else {
            return false;
        };
        let ok = match Rc::clone(&rec).as_serial_record() {
            None => false,
            Some(serial) => {
                self.serial_record = Some(serial.clone());
                if serial.get_field_uint16(&mut self.version) {
                    true
                } else {
                    if let Some(s) = self.serial_record.take() {
                        framework::refcount::release(&*s); // Releases the reference held on this failure path.
                    }
                    seg.close_record(Some(&rec));
                    if let Some(s) = self.segment.take() {
                        framework::refcount::release(&*s); // Releases the reference held on this failure path.
                    }
                    false
                }
            }
        };
        framework::refcount::release(&*rec); // Releases the record returned by opening it.
        ok
    }

    /// Returns true if a record is currently held.
    pub fn is_open(&self) -> bool {
        self.serial_record.is_some()
    }
}

/// AutoSaveRecord (sizeof 0x20).
#[derive(Default)]
pub struct AutoSaveRecord {
    /// A reference-counted handle to a persist DB segment.
    pub segment: Option<Rc<dyn PersistDBSegment>>,
    /// A reference-counted handle to a persist DB serial record.
    pub serial_record: Option<Rc<dyn PersistDBSerialRecord>>,
    /// The version written to the record.
    pub version: u16,
}

impl AutoSaveRecord {
    /// Opens a record for this segment in write mode (mode 3), recording the version first. Returns false if there is no segment.
    /// The segment is stored with an added reference, without an explicit release of any previously held segment. If opening the record fails, returns false and the segment stays set.
    /// The record is queried for the serial-record interface and stored; if refused, returns false.
    /// The version is written as a u16 field. On failure the serial record is released and cleared, the record is closed, and the segment is released and cleared, then false is returned.
    /// The record returned by opening is released on every path after it.
    /// Returns the low byte of the result: 1 on success, 0 otherwise, as for the load record. Callers ignore the value.
    pub fn open_record(
        &mut self,
        seg: Option<&Rc<dyn PersistDBSegment>>,
        type_id: u32,
        group: u32,
        instance: u32,
        version: u16,
    ) -> bool {
        self.version = version;
        let Some(seg) = seg else { return false };
        self.segment = Some(seg.clone());
        framework::refcount::add_ref(&**seg); // Adds a reference to the segment.
        let seg = seg.clone();
        let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
        let Some(rec) = seg.open_record(&key, 3) else {
            return false;
        };
        let ok = match Rc::clone(&rec).as_serial_record() {
            None => false,
            Some(serial) => {
                self.serial_record = Some(serial.clone());
                if serial.set_field_uint16(self.version) {
                    true
                } else {
                    if let Some(s) = self.serial_record.take() {
                        framework::refcount::release(&*s); // Releases the reference held on this failure path.
                    }
                    seg.close_record(Some(&rec));
                    if let Some(s) = self.segment.take() {
                        framework::refcount::release(&*s); // Releases the reference held on this failure path.
                    }
                    false
                }
            }
        };
        framework::refcount::release(&*rec); // Releases the record returned by opening it.
        ok
    }

    /// Closes the record. With no segment, releases the held record if there is one.
    /// With a segment, the record is handed to the segment's close; if that succeeds, the returned record is released. The segment is then released and cleared.
    /// Finally the record slot is cleared. In the segment path that reference is dropped without an explicit release.
    pub fn close(&mut self) {
        match self.segment.take() {
            None => {
                if let Some(r) = &self.serial_record {
                    framework::refcount::release(&**r); // Releases the held record.
                }
            }
            Some(seg) => {
                if let Some(r) = &self.serial_record {
                    let persist_record = r.as_igz_persist_db_record();
                    if seg.close_record(persist_record.as_ref()).trunc::<u8>() != 0
                        && let Some(persist_record) = &persist_record
                    {
                        framework::refcount::release(&**persist_record); // Releases the record returned by the segment's close.
                    }
                }
                framework::refcount::release(&*seg); // Releases the segment.
            }
        }
        self.serial_record = None;
    }

    /// Returns true if a record is currently held.
    pub fn is_open(&self) -> bool {
        self.serial_record.is_some()
    }
}

impl Drop for AutoSaveRecord {
    /// Closes the record on drop, then releases the segment and record if they are still set. Closing already clears both, so normally nothing is left to release.
    fn drop(&mut self) {
        self.close();
        if let Some(s) = self.segment.take() {
            framework::refcount::release(&*s); // Releases the segment.
        }
        if let Some(r) = self.serial_record.take() {
            framework::refcount::release(&*r); // Releases the record.
        }
    }
}

/// AutoLoadStream (sizeof 0x20).
#[derive(Default)]
pub struct AutoLoadStream {
    /// A reference-counted handle to an `DBSegmentInterface`.
    pub segment: Option<Rc<dyn DBSegmentInterface>>,
    /// A reference-counted handle to an input stream for the segment.
    pub stream: Option<Rc<dyn DBSegmentIStreamInterface>>,
    /// The version read.
    pub version: u16,
}

impl AutoLoadStream {
    /// Creates a load stream with version 0xffff. If a segment is given, it is queried for the `DBSegmentInterface` interface and, if that succeeds, the stream is opened on it. The queried pointer is released.
    pub fn new(seg: Option<&Rc<dyn PersistDBSegment>>, type_id: u32, group: u32, instance: u32) -> Self {
        let mut s = Self { segment: None, stream: None, version: 0xffff };
        let Some(seg) = seg else { return s };
        // The QI's AddRef and the Release below pair up in this scope: the `Rc` clone is both.
        let db = framework::concrete_slot::role_of::<dyn DBSegmentInterface, _>(seg);
        if let Some(db) = db.as_ref() {
            s.open_stream(Some(db), type_id, group, instance);
        }
        s
    }

    /// Opens a read stream for the given type, group and instance on the segment. Returns false if there is no segment.
    /// Releases any previously held stream, then opens an input stream into it. If that fails, returns false.
    /// Reads the version as a u16. If a read error is reported, the stream is closed and released, and false is returned.
    /// Otherwise the segment is stored (adding a reference, and releasing the old one unless it is the same object) and returns true.
    pub fn open_stream(
        &mut self,
        seg: Option<&Rc<dyn DBSegmentInterface>>,
        type_id: u32,
        group: u32,
        instance: u32,
    ) -> bool {
        let Some(seg) = seg else { return false };
        let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
        release_member(&mut self.stream);
        self.stream = seg.open_i_stream(&key);
        if self.stream.is_none() {
            return false;
        }
        let stream = self.stream.clone().expect("OpenIStream returned true without a stream");
        stream.get_uint16(&mut self.version);
        if stream.get_error() {
            seg.close_i_stream(self.stream.as_ref());
            release_member(&mut self.stream);
            return false;
        }
        assign_member(&mut self.segment, seg);
        true
    }

    /// Returns true if both a segment and a stream are held.
    pub fn is_open(&self) -> bool {
        if self.segment.is_none() {
            return false;
        }
        self.stream.is_some()
    }
}

impl Drop for AutoLoadStream {
    /// On drop, if a segment is held, closes the stream (when there is one) and releases the segment. Then releases the stream.
    fn drop(&mut self) {
        if let Some(seg) = self.segment.clone() {
            if self.stream.is_some() {
                seg.close_i_stream(self.stream.as_ref());
            }
            release_member(&mut self.segment);
        }
        release_member(&mut self.stream);
    }
}

/// AutoSaveStream (sizeof 0x20).
#[derive(Default)]
pub struct AutoSaveStream {
    /// A reference-counted handle to an `DBSegmentInterface`.
    pub segment: Option<Rc<dyn DBSegmentInterface>>,
    /// A reference-counted handle to an output stream for the segment.
    pub output_stream: Option<Rc<dyn DBSegmentOStreamInterface>>,
    /// The version written.
    pub version: u16,
}

impl AutoSaveStream {
    /// Creates a save stream in the same way as the load stream, opening it with the given version.
    pub fn new(seg: Option<&Rc<dyn PersistDBSegment>>, type_id: u32, group: u32, instance: u32, version: u16) -> Self {
        let mut s = Self { segment: None, output_stream: None, version: 0xffff };
        let Some(seg) = seg else { return s };
        // The QI's AddRef and the Release below pair up in this scope: the `Rc` clone is both.
        let db = framework::concrete_slot::role_of::<dyn DBSegmentInterface, _>(seg);
        if let Some(db) = db.as_ref() {
            s.open_stream(Some(db), type_id, group, instance, version);
        }
        s
    }

    /// Opens a write stream on the segment. With a segment, releases any previously held stream and opens an output stream into its slot.
    /// If opened, the version is stored and written as a u16. If no error is reported, the segment is stored. If an error is reported, the stream is closed and released.
    /// Returns whether both a segment and a stream are held, on every path.
    pub fn open_stream(
        &mut self,
        seg: Option<&Rc<dyn DBSegmentInterface>>,
        type_id: u32,
        group: u32,
        instance: u32,
        version: u16,
    ) -> bool {
        if let Some(seg) = seg {
            let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
            release_member(&mut self.output_stream);
            self.output_stream = seg.open_o_stream(&key, true);
            if self.output_stream.is_some() {
                self.version = version;
                let stream = self.output_stream.clone().expect("OpenOStream returned true without a stream");
                stream.set_uint16(version);
                if stream.get_error() {
                    seg.close_o_stream(self.output_stream.as_ref());
                    release_member(&mut self.output_stream);
                } else {
                    assign_member(&mut self.segment, seg);
                }
            }
        }
        if self.segment.is_none() {
            return false;
        }
        self.output_stream.is_some()
    }

    /// Returns true if both a segment and a stream are held.
    pub fn is_open(&self) -> bool {
        if self.segment.is_none() {
            return false;
        }
        self.output_stream.is_some()
    }
}

impl Drop for AutoSaveStream {
    /// Same as the load stream's drop, but closes the output stream.
    fn drop(&mut self) {
        if let Some(seg) = self.segment.clone() {
            if self.output_stream.is_some() {
                seg.close_o_stream(self.output_stream.as_ref());
            }
            release_member(&mut self.segment);
        }
        release_member(&mut self.output_stream);
    }
}

/// Why a typed read of a serialized object failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The stream is not a database-segment stream, so it cannot read serialized objects.
    NotSegmentStream,
    /// The segment stream failed to read the serialized object.
    ReadFailed,
    /// The object read does not answer the interface it was read as.
    WrongInterface,
}

/// Reads a serialized object from a segment stream and finds it as `T` with `lookup`.
/// A null object is `Ok(None)`. The object read is released on every path; on a hit it is
/// add-ref'ed first, as the reference handed to the caller.
fn read_serializable_db_iid<T: ?Sized + 'static>(
    s: &dyn DBSegmentIStreamInterface,
    lookup: impl FnOnce(&Rc<dyn Serializable>) -> Option<Rc<T>>,
    add_ref: bool,
) -> Result<Option<Rc<T>>, SaveError> {
    let mut obj: Option<Rc<dyn Serializable>> = None;
    if !s.read_gz_serializable(&mut obj, add_ref) {
        if let Some(o) = obj {
            framework::refcount::release(&*o);
        }
        return Err(SaveError::ReadFailed);
    }
    let Some(o) = obj else { return Ok(None) };
    let face = lookup(&o);
    if face.is_some() {
        framework::refcount::add_ref(&*o);
    }
    framework::refcount::release(&*o);
    face.map(Some).ok_or(SaveError::WrongInterface)
}

/// The segment-stream form of [`read_serializable_db_iid`] for any stream that can answer as one;
/// the segment stream it was asked for is released afterwards.
fn read_serializable_iid<T: ?Sized + 'static>(
    s: &(impl AsDbSegmentIStream + ?Sized),
    lookup: impl FnOnce(&Rc<dyn Serializable>) -> Option<Rc<T>>,
    add_ref: bool,
) -> Result<Option<Rc<T>>, SaveError> {
    let Some(is) = s.db_segment_i_stream() else {
        return Err(SaveError::NotSegmentStream);
    };
    let r = read_serializable_db_iid(&*is, lookup, add_ref);
    framework::refcount::release(&*is);
    r
}

/// Reads a serialized object as the interface `T`. The interface id asked of the object is
/// `T`'s own ([`InterfaceId::IID`]), so it cannot disagree with the target type.
///
/// `Ok(None)` is a null object in the save; `Err` is a stream that cannot read objects, a failed
/// read, or an object that does not answer `T`. `add_ref` is forwarded to the segment stream.
pub fn read_serializable<T: InterfaceId + ?Sized>(
    s: &(impl AsDbSegmentIStream + ?Sized),
    add_ref: bool,
) -> Result<Option<Rc<T>>, SaveError> {
    read_serializable_iid(s, |o| framework::object::role::<T, _>(o), add_ref)
}

/// Reads a serialized object as `T` under an id that is not `T`'s interface id: a class id the
/// object answers with the same object, or an id carried as data (the automata-state codec).
/// Prefer [`read_serializable`] whenever `T` has an interface id of its own.
pub fn read_serializable_as<T: framework::concrete_slot::Role + ?Sized>(
    s: &(impl AsDbSegmentIStream + ?Sized),
    class_id: u32,
    add_ref: bool,
) -> Result<Option<Rc<T>>, SaveError> {
    read_serializable_iid(s, |o| Rc::clone(o).by_id(class_id).and_then(|f| f.role::<T>()), add_ref)
}

/// The face a stream answers for its DBSegmentInterface{I,O}Stream: the reference the original's
/// The interface lookup hands out (`Owned`), or the interface the caller already holds (`Borrowed`).
pub enum DbStream<'a, T: ?Sized> {
    Borrowed(&'a T),
    Owned(Rc<T>),
}
impl<T: ?Sized> std::ops::Deref for DbStream<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            DbStream::Borrowed(t) => t,
            DbStream::Owned(rc) => rc,
        }
    }
}

/// A stream the `ReadSerializable` helpers can ask for its DBSegmentIStreamInterface (the original's
/// The interface lookup 0x4999a8f5 on the stream, which the callers hold only as a `&dyn`): a
/// `&dyn IStream` through [`IStream::as_db_segment_i_stream`], or the interface itself.
pub trait AsDbSegmentIStream {
    fn db_segment_i_stream(&self) -> Option<DbStream<'_, dyn DBSegmentIStreamInterface>>;
}
impl AsDbSegmentIStream for dyn IStream {
    fn db_segment_i_stream(&self) -> Option<DbStream<'_, dyn DBSegmentIStreamInterface>> {
        self.as_db_segment_i_stream().map(DbStream::Owned)
    }
}
impl AsDbSegmentIStream for dyn DBSegmentIStreamInterface {
    fn db_segment_i_stream(&self) -> Option<DbStream<'_, dyn DBSegmentIStreamInterface>> {
        Some(DbStream::Borrowed(self))
    }
}

/// The output counterpart: DBSegmentOStreamInterface (0x6999a8fb).
pub trait AsDbSegmentOStream {
    fn db_segment_o_stream(&self) -> Option<DbStream<'_, dyn DBSegmentOStreamInterface>>;
}
impl AsDbSegmentOStream for dyn OStream {
    fn db_segment_o_stream(&self) -> Option<DbStream<'_, dyn DBSegmentOStreamInterface>> {
        self.as_db_segment_o_stream().map(DbStream::Owned)
    }
}
impl AsDbSegmentOStream for dyn DBSegmentOStreamInterface {
    fn db_segment_o_stream(&self) -> Option<DbStream<'_, dyn DBSegmentOStreamInterface>> {
        Some(DbStream::Borrowed(self))
    }
}

/// Writes a gz-serializable object to a DB segment output stream. The object is queried for the `Serializable` interface through its `Rc`. A null object yields null, which is passed to `WriteSerializable`, and that result is returned.
pub fn write_serializable_db_rc<U: Object + ?Sized>(s: &dyn DBSegmentOStreamInterface, obj: Option<&Rc<U>>) -> bool {
    let ser = obj.and_then(framework::object::role::<dyn Serializable, _>);
    write_serializable(s, ser)
}

/// Performs the write once the serializable interface has been looked up.
fn write_serializable(s: &dyn DBSegmentOStreamInterface, ser: Option<Rc<dyn Serializable>>) -> bool {
    if let Some(ser) = &ser {
        // The original's interface lookup AddRefs the face it hands out (the typed query does not);
        // the Release below undoes it (B0002: without it every saved cell over-released its LotImpl).
        framework::refcount::add_ref(&**ser); // Takes an extra reference to the serializable object.
    }
    let r = s.write_gz_serializable(ser.as_ref());
    if let Some(ser) = ser {
        framework::refcount::release(&*ser); // Releases the reference taken above.
    }
    r
}

/// Queries the stream for the DB segment output interface. If it is unavailable, returns false. Otherwise delegates to the segment-based writer above.
pub fn write_serializable_rc<U: Object + ?Sized>(s: &(impl AsDbSegmentOStream + ?Sized), obj: Option<&Rc<U>>) -> bool {
    let Some(os) = s.db_segment_o_stream() else {
        return false;
    };
    let r = write_serializable_db_rc(&*os, obj);
    framework::refcount::release(&*os); // Releases the stream reference acquired above.
    r
}

/// Installs [`av_iface::GZ_SERIALIZABLE_IO`], through which `tAutomataState::Write/Read` (in av_iface, below this crate) reach the gz-serializable write and read functions. This is needed because av_iface sits below this crate and cannot reference these functions directly. A second call keeps the first registration.
pub fn register_gz_serializable_io() {
    let _ = av_iface::GZ_SERIALIZABLE_IO.set(av_iface::GzSerializableIo {
        write: |os, c| write_serializable_rc(os, c),
        read: |is, iid, add_ref| read_serializable_as(is, iid, add_ref).ok().flatten(),
    });
}

#[cfg(test)]
mod tests;
