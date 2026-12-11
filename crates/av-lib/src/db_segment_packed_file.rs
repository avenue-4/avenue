//! Segment-based persistence for the COM serializer, the DB segment, and its input and output streams.
//! The segment's base is an `Rc<dyn PersistDBSegment>`, because the base is not yet a COM object here. Direct calls to the base's methods go through this `Rc`.
//! `Init`, `Shutdown`, `Open`, `IsOpen` and `Close` are implemented on the segment itself. All other `PersistDBSegment` methods are forwarded to the base.
//! The object ID written by `WriteSerializable` is the object's address (`Rc::as_ptr`).
//! Not yet implemented: loading and saving the class-object directory, and the `onSetSerializable` hook.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::{
    COMSerializerInterface, DBSegmentIStreamInterface, DBSegmentInterface, DBSegmentOStreamInterface, EngineString,
    IID_IGZ_SERIALIZABLE, IStream, OStream, Object, PersistDBRecord, PersistDBSegment, PersistResourceKey,
    PersistResourceKeyFilter, PersistResourceKeyListInterface, Serializable, VariantInterface,
};
use framework::message2::MessageServer2Interface;

/// The serial record trait from av_iface, under the short name used in this file and by the exemplar reader.
pub use av_iface::{IID_IGZ_PERSIST_DB_SERIAL_RECORD, PersistDBSerialRecord as SerialRecord};
/// IID of the `DBSegmentInterface` interface, as answered by the segment's the interface lookup.
pub const IID_DB_SEGMENT: u32 = 0x499899da;
/// Marca de variant serializável (ReadVariant/WriteVariant: -1447106132).
pub const VARIANT_SERIALIZABLE_TAG: u32 = 0xa9bee9ac;
/// `GetType()` de variant que guarda um Object* (`WriteVariant`: `cmp $16`).
pub const VARIANT_TYPE_UNKNOWN: u32 = 16;
/// Group of the keys of the class objects (loadSingleObject: 698035483).
pub const CLASS_OBJECTS_GROUP: u32 = 0x299b2d1b;
/// Type ID of the class directory record. Its full key is (0x499b23fe, 0x299b2d1b, 0), used when loading and saving the class objects (not yet implemented).
pub const CLASS_DIRECTORY_TYPE: u32 = 0x499b_23fe;
/// Tipo da mensagem de progresso (`SetPercentageCompletion`: -907868379).
pub const MSG_PERCENTAGE_COMPLETION: u32 = <msg::PercentageCompletion as MessageId>::ID;

/// The interface lookup (0xc56b8f08) of an open record: the PersistDBSerialRecord.
fn query_serial_record(record: &Rc<dyn PersistDBRecord>) -> Option<Rc<dyn SerialRecord>> {
    Rc::clone(record).as_serial_record()
}

/// Same COM object (compares only the address of the data).
fn same_object<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

use framework::x86::cvttss2si as cvtt_i32;

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt_i64;

pub struct DBSegmentIStream {
    /// O próprio objeto como `Rc` (o `this` que o the interface lookup entrega).
    me: Weak<DBSegmentIStream>,
    /// 1 while the reads succeed (`GetError` returns the opposite).
    pub ok: Cell<bool>,
    /// The open record (a serial record).
    pub record: RefCell<Option<Rc<dyn SerialRecord>>>,
    /// The segment (an `DBSegmentInterface`).
    pub segment: RefCell<Option<Rc<dyn DBSegmentInterface>>>,
    /// User data (a variant).
    pub user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
}

impl DBSegmentIStream {
    /// Creates the stream in a no-error state with no record, segment or user data attached.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ok: Cell::new(true),
            record: RefCell::new(None),
            segment: RefCell::new(None),
            user_data: RefCell::new(None),
        })
    }
}

impl Drop for DBSegmentIStream {
    /// Releases user data, segment and record, in that order, then drops the base.
    fn drop(&mut self) {
        drop(self.user_data.get_mut().take());
        drop(self.segment.get_mut().take());
        drop(self.record.get_mut().take());
    }
}

/// The pattern of the Get*/Set* methods of the two streams: with `ok` set, calls the record's method
/// and writes the result to `ok`; cleared, writes 0. Returns the new `ok`.
fn stream_step(
    ok: &Cell<bool>,
    record: &RefCell<Option<Rc<dyn SerialRecord>>>,
    f: impl FnOnce(&dyn SerialRecord) -> bool,
) -> bool {
    let r = if ok.get() {
        let rec = record.borrow().clone().expect("stream without record (the original follows the null pointer)");
        f(&*rec)
    } else {
        false
    };
    ok.set(r);
    r
}

/// Setting the same value again does nothing. Otherwise the new value is retained, stored, and the previous one released.
fn assign_user_data(slot: &RefCell<Option<Rc<dyn VariantInterface>>>, v: Option<&Rc<dyn VariantInterface>>) {
    let same = match (slot.borrow().as_ref(), v) {
        (Some(a), Some(b)) => same_object(a, b),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let old = slot.replace(v.cloned());
    drop(old);
}

/// The segment swap of the streams' Open: the same pointer does nothing; otherwise `AddRef` of the new
/// one, write, and Release of the old one.
fn assign_segment(slot: &RefCell<Option<Rc<dyn DBSegmentInterface>>>, seg: &Rc<dyn DBSegmentInterface>) {
    let same = slot.borrow().as_ref().is_some_and(|cur| same_object(cur, seg));
    if !same {
        let old = slot.replace(Some(seg.clone()));
        drop(old);
    }
}

/// Without a segment or a record, returns the ok flag. Otherwise closes the record through the segment's `CloseRecord`. On failure the ok flag is cleared and false is returned; on success the record and segment are released.
fn stream_close(
    ok: &Cell<bool>,
    record: &RefCell<Option<Rc<dyn SerialRecord>>>,
    segment: &RefCell<Option<Rc<dyn DBSegmentInterface>>>,
) -> bool {
    let seg = segment.borrow().clone();
    let rec = record.borrow().clone();
    let (Some(seg), Some(rec)) = (seg, rec) else {
        return ok.get();
    };
    let pseg = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment");
    let db_rec = rec.as_igz_persist_db_record();
    if pseg.close_record(db_rec.as_ref()).trunc::<u8>() == 0 {
        ok.set(false);
        return false;
    }
    drop(record.borrow_mut().take());
    drop(segment.borrow_mut().take());
    true
}

impl DBSegmentIStream {
    /// Calling `close` first; if that fails, returns false. With a segment: swaps it in, opens the record in mode 1, releases the previous record, and queries the serial-record interface directly. If that interface is missing, the record is closed. The ok flag is set to whether a record was obtained, and that value is returned.
    pub fn open(&self, segment: Option<&Rc<dyn DBSegmentInterface>>, key: &PersistResourceKey) -> bool {
        if !self.close() {
            return false;
        }
        if let Some(seg) = segment {
            assign_segment(&self.segment, seg);
            let pseg = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment");
            let rec: Option<Rc<dyn PersistDBRecord>> = pseg.open_record(key, 1);
            if rec.is_some() {
                let r = rec.clone().expect("OpenRecord returned 1 without record");
                drop(self.record.borrow_mut().take());
                let serial = query_serial_record(&r);
                let found = serial.is_some();
                *self.record.borrow_mut() = serial;
                if !found {
                    pseg.close_record(Some(&r));
                }
            }
            drop(rec);
        }
        let ok = self.record.borrow().is_some();
        self.ok.set(ok);
        ok
    }

    pub fn close(&self) -> bool {
        stream_close(&self.ok, &self.record, &self.segment)
    }

    /// Reports whether both a record and a segment are attached.
    pub fn is_open(&self) -> bool {
        self.record.borrow().is_some() && self.segment.borrow().is_some()
    }

    /// Returns the current record, if any.
    pub fn record(&self) -> Option<Rc<dyn SerialRecord>> {
        self.record.borrow().clone()
    }

    /// Returns the current segment, if any.
    pub fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.segment.borrow().clone()
    }

    /// Always asks the segment for the serializer. If the ok flag is set, passes the stream, output and load flag on to the serializer's read. The result is stored in the ok flag.
    pub fn read_gz_serializable(&self, out: &mut Option<Rc<dyn Serializable>>, load: bool) -> bool {
        let seg = self.segment.borrow().clone().expect("stream without segment");
        let ser = seg.get_com_serializer();
        let r = if self.ok.get() {
            ser.expect("segmento sem serializador").read_gz_serializable(self, out, load)
        } else {
            false
        };
        self.ok.set(r);
        r
    }

    pub fn read_res_key(&self, key: &mut PersistResourceKey) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_res_key(key))
    }

    /// Reads a u32 marker regardless of the ok flag. Marker 0xa9bee9ac: reads a serializable without loading it; on success returns true, and when there is an object, calls `SetValUnknown`. Any other marker: fetches the field variant from the record (even when the ok flag is clear) and copies it. On failure the ok flag is cleared and false is returned.
    pub fn read_variant(&self, v: &dyn VariantInterface) -> bool {
        let mut tag = 0u32;
        self.get_uint32(&mut tag);
        if tag == VARIANT_SERIALIZABLE_TAG {
            let mut obj: Option<Rc<dyn Serializable>> = None;
            if self.read_gz_serializable(&mut obj, false) {
                if let Some(o) = obj {
                    framework::concrete_slot::publish_role(&o);
                    let unk: Rc<dyn Object> = o;
                    v.set_val_unknown(Some(&unk));
                }
                return true;
            }
        } else {
            let rec = self.record.borrow().clone().expect("stream without record");
            let mut var: Option<Rc<dyn VariantInterface>> = None;
            if rec.get_field_variant(&mut var) {
                v.copy_from(&*var.expect("GetFieldVariant returned 1 without variant"));
                return true;
            }
        }
        self.ok.set(false);
        false
    }

    /// Skips n bytes: while more than 2047 remain (the count is handled as a signed int), discards 1024-byte blocks via `GetVoid`, then the remaining bytes one at a time via `GetSint8`. Returns the ok flag.
    pub fn skip(&self, n: u32) -> bool {
        let mut buf = [0u8; 1024];
        let mut rest = n;
        if n >= 1024 {
            let neg_n = !(n.cast_signed());
            let block_mask = ((if neg_n > -2049 { neg_n } else { -2048 })
                .wrapping_add(n.cast_signed())
                .wrapping_add(1024)
                .cast_unsigned())
                & 0xffff_fc00;
            let mut remaining = n.wrapping_add(1024).cast_signed();
            loop {
                self.get_void(&mut buf);
                remaining = remaining.wrapping_sub(1024);
                if remaining <= 2047 {
                    break;
                }
            }
            rest = n.wrapping_sub(1024).wrapping_sub(block_mask);
        }
        let mut b = 0i8;
        let mut i = 0u32;
        while i != rest {
            self.get_sint8(&mut b);
            i = i.wrapping_add(1);
        }
        self.ok.get()
    }

    pub fn get_sint8(&self, v: &mut i8) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_sint8(v))
    }

    pub fn get_uint8(&self, v: &mut u8) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_uint8_ref(v))
    }

    pub fn get_sint16(&self, v: &mut i16) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_sint16(v))
    }

    pub fn get_uint16(&self, v: &mut u16) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_uint16(v))
    }

    pub fn get_sint32(&self, v: &mut i32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_sint32(v))
    }

    pub fn get_uint32(&self, v: &mut u32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_uint32(v))
    }

    pub fn get_sint64(&self, v: &mut i64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_sint64(v))
    }

    pub fn get_uint64(&self, v: &mut u64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_uint64(v))
    }

    pub fn get_float32(&self, v: &mut f32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_float32(v))
    }

    pub fn get_float64(&self, v: &mut f64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_float64(v))
    }

    /// Reads into a temporary string (only when the ok flag is set) and copies min(strlen + 1, size) bytes, without guaranteeing the NUL terminator when truncated. Returns the ok flag.
    pub fn get_rz_char_str(&self, dst: &mut [u8]) -> bool {
        let mut s = EngineString::new();
        stream_step(&self.ok, &self.record, |r| r.get_field_string(&mut s));
        let bytes = s.to_char().as_bytes();
        let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let n = (len + 1).min(dst.len());
        for (i, d) in dst[..n].iter_mut().enumerate() {
            *d = if i < len { bytes[i] } else { 0 };
        }
        self.ok.get()
    }

    pub fn get_gz_str(&self, v: &mut EngineString) -> bool {
        stream_step(&self.ok, &self.record, |r| r.get_field_string(v))
    }

    /// Reads the object by calling its read method with this stream.
    pub fn get_gz_serializable(&self, obj: &dyn Serializable) -> bool {
        let r = if self.ok.get() { obj.read(self) } else { false };
        self.ok.set(r);
        r
    }

    pub fn get_void(&self, dst: &mut [u8]) -> bool {
        let count = dst.len().trunc::<u32>();
        stream_step(&self.ok, &self.record, |r| r.get_field_void(dst, count))
    }

    /// Returns true when the stream is in an error state, i.e. the ok flag is clear.
    pub fn get_error(&self) -> bool {
        !self.ok.get()
    }

    pub fn set_user_data(&self, v: Option<&Rc<dyn VariantInterface>>) {
        assign_user_data(&self.user_data, v);
    }

    /// Returns the stored user data.
    pub fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.user_data.borrow().clone()
    }
}

impl Object for DBSegmentIStream {
    // The embedded stream subobject answers the `IStream` and `DBSegmentIStreamInterface` interface IDs. Other IDs go to the base, which only answers ID 1. `AddRef` and `Release` come from the base with no side effects, so the trait defaults apply.
    framework::interfaces! { DBSegmentIStream {
        dyn IStream,
        dyn DBSegmentIStreamInterface,
        dyn Object,
    } }
}

impl DBSegmentIStreamInterface for DBSegmentIStream {
    fn as_istream(self: Rc<Self>) -> Option<Rc<dyn IStream>> {
        Some(self)
    }
    fn skip(&self, count: u32) -> bool {
        self.skip(count)
    }
    fn get_sint8(&self, out_byte: &mut i8) -> bool {
        self.get_sint8(out_byte)
    }
    fn get_uint8(&self, out_ubyte: &mut u8) -> bool {
        self.get_uint8(out_ubyte)
    }
    fn get_sint16(&self, out_short: &mut i16) -> bool {
        self.get_sint16(out_short)
    }
    fn get_uint16(&self, out_ushort: &mut u16) -> bool {
        self.get_uint16(out_ushort)
    }
    fn get_sint32(&self, out_int: &mut i32) -> bool {
        self.get_sint32(out_int)
    }
    fn get_uint32(&self, out_uint: &mut u32) -> bool {
        self.get_uint32(out_uint)
    }
    fn get_sint64(&self, out_long: &mut i64) -> bool {
        self.get_sint64(out_long)
    }
    fn get_uint64(&self, out_ulong: &mut u64) -> bool {
        self.get_uint64(out_ulong)
    }
    fn get_float32(&self, out_float: &mut f32) -> bool {
        self.get_float32(out_float)
    }
    fn get_float64(&self, out_double: &mut f64) -> bool {
        self.get_float64(out_double)
    }
    fn get_rz_char_str(&self, out_chars: &mut [u8]) -> bool {
        self.get_rz_char_str(out_chars)
    }
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool {
        self.get_gz_str(out_string)
    }
    fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        self.get_gz_serializable(serializable)
    }
    fn get_void(&self, out_bytes: &mut [u8]) -> bool {
        self.get_void(out_bytes)
    }
    fn get_error(&self) -> bool {
        self.get_error()
    }
    fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>) {
        self.set_user_data(user_data);
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.get_user_data()
    }
    fn open(&self, db_segment: Option<&Rc<dyn DBSegmentInterface>>, key: &PersistResourceKey) -> bool {
        self.open(db_segment, key)
    }
    fn close(&self) -> bool {
        self.close()
    }
    fn is_open(&self) -> bool {
        self.is_open()
    }
    fn get_record(&self) -> Option<Rc<dyn SerialRecord>> {
        self.record()
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.get_segment()
    }
    fn read_gz_serializable(&self, out_serializable: &mut Option<Rc<dyn Serializable>>, add_ref: bool) -> bool {
        self.read_gz_serializable(out_serializable, add_ref)
    }
    fn read_res_key(&self, out_key: &mut PersistResourceKey) -> bool {
        self.read_res_key(out_key)
    }
    fn read_variant(&self, variant: &dyn VariantInterface) -> bool {
        self.read_variant(variant)
    }
}

impl IStream for DBSegmentIStream {
    /// The interface lookup (this, DBSegmentIStream) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn DBSegmentIStreamInterface>)
    }
    fn skip(&self, count: u32) -> bool {
        self.skip(count)
    }
    fn get_sint8(&self, out_byte: &mut i8) -> bool {
        self.get_sint8(out_byte)
    }
    fn get_uint8(&self, out_ubyte: &mut u8) -> bool {
        self.get_uint8(out_ubyte)
    }
    fn get_sint16(&self, out_short: &mut i16) -> bool {
        self.get_sint16(out_short)
    }
    fn get_uint16(&self, out_ushort: &mut u16) -> bool {
        self.get_uint16(out_ushort)
    }
    fn get_sint32(&self, out_int: &mut i32) -> bool {
        self.get_sint32(out_int)
    }
    fn get_uint32(&self, out_uint: &mut u32) -> bool {
        self.get_uint32(out_uint)
    }
    fn get_sint64(&self, out_long: &mut i64) -> bool {
        self.get_sint64(out_long)
    }
    fn get_uint64(&self, out_ulong: &mut u64) -> bool {
        self.get_uint64(out_ulong)
    }
    fn get_float32(&self, out_float: &mut f32) -> bool {
        self.get_float32(out_float)
    }
    fn get_float64(&self, out_double: &mut f64) -> bool {
        self.get_float64(out_double)
    }
    fn get_rz_char_str(&self, out: &mut [u8]) -> u32 {
        u32::from(self.get_rz_char_str(out))
    }
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool {
        self.get_gz_str(out_string)
    }
    fn get_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        self.get_gz_serializable(serializable)
    }
    fn get_void(&self, out: &mut [u8]) -> bool {
        self.get_void(out)
    }
    fn get_error(&self) -> bool {
        self.get_error()
    }
    fn set_user_data(&self, variant: Option<&Rc<dyn VariantInterface>>) {
        self.set_user_data(variant);
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.get_user_data()
    }
}

/// The mirror of the input stream, `DBSegmentIStream`.
pub struct DBSegmentOStream {
    /// O próprio objeto como `Rc` (o `this` que o the interface lookup entrega).
    me: Weak<DBSegmentOStream>,
    /// 1 while the writes succeed.
    pub ok: Cell<bool>,
    /// The open record (a serial record).
    pub record: RefCell<Option<Rc<dyn SerialRecord>>>,
    /// The segment (an `DBSegmentInterface`).
    pub segment: RefCell<Option<Rc<dyn DBSegmentInterface>>>,
    /// User data (a variant).
    pub user_data: RefCell<Option<Rc<dyn VariantInterface>>>,
}

impl DBSegmentOStream {
    /// Creates the stream in a no-error state with no record, segment or user data attached.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ok: Cell::new(true),
            record: RefCell::new(None),
            segment: RefCell::new(None),
            user_data: RefCell::new(None),
        })
    }
}

impl Drop for DBSegmentOStream {
    /// Releases user data, segment and record, in that order, then drops the base.
    fn drop(&mut self) {
        drop(self.user_data.get_mut().take());
        drop(self.segment.get_mut().take());
        drop(self.record.get_mut().take());
    }
}

impl DBSegmentOStream {
    /// Calling `close` first; if that fails, returns false. With a segment: swaps it in, opens the record in mode 2 and creates a new record if that fails. Without a record, returns false and releases the segment. The serial-record interface is taken directly from the record; if it is missing, the record is closed and false is returned. Otherwise seeks to absolute position 0 when `from_start` is set, else to `GetSize()`. The ok flag is set when a record is held.
    pub fn open(
        &self,
        segment: Option<&Rc<dyn DBSegmentInterface>>,
        key: &PersistResourceKey,
        from_start: bool,
    ) -> bool {
        if !self.close() {
            return false;
        }
        if let Some(seg) = segment {
            assign_segment(&self.segment, seg);
            let pseg = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment");
            let rec: Option<Rc<dyn PersistDBRecord>> = pseg.open_record(key, 2).or_else(|| pseg.create_new_record(key));
            let Some(r) = rec.clone() else {
                return false;
            };
            drop(self.record.borrow_mut().take());
            let serial = query_serial_record(&r);
            *self.record.borrow_mut() = serial.clone();
            let Some(serial) = serial else {
                pseg.close_record(Some(&r));
                return false;
            };
            let pos = if from_start { 0 } else { serial.get_size() };
            serial.seek_absolute(pos);
            drop(rec);
        }
        let ok = self.record.borrow().is_some();
        self.ok.set(ok);
        if !ok {
            drop(self.segment.borrow_mut().take());
        }
        self.ok.get()
    }

    pub fn close(&self) -> bool {
        stream_close(&self.ok, &self.record, &self.segment)
    }

    /// Reports whether the output stream is open.
    pub fn is_open(&self) -> bool {
        self.record.borrow().is_some() && self.segment.borrow().is_some()
    }

    /// Returns the record the stream writes to, if any.
    pub fn record(&self) -> Option<Rc<dyn SerialRecord>> {
        self.record.borrow().clone()
    }

    /// Returns the segment the stream belongs to, if any.
    pub fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.segment.borrow().clone()
    }

    /// Writes an object through the segment's COM serializer, provided the stream has not failed.
    pub fn write_gz_serializable(&self, obj: Option<&Rc<dyn Serializable>>) -> bool {
        let r = if self.ok.get() {
            let seg = self.segment.borrow().clone().expect("stream without segment");
            seg.get_com_serializer().expect("segmento sem serializador").write_gz_serializable(self, obj)
        } else {
            false
        };
        self.ok.set(r);
        r
    }

    /// Writes a resource key to the stream.
    pub fn write_res_key(&self, key: &PersistResourceKey) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_res_key(key))
    }

    /// Writes a variant, preceded by a mark: `0xa9bee9ac` when the type is 16, otherwise 0.
    /// For type 16, writes the contained serializable object, or null if that fails. For any other type, stores the value as a field on the record.
    /// A failure clears the stream's ok state and returns false.
    pub fn write_variant(&self, v: &dyn VariantInterface) -> bool {
        let t = v.get_type();
        if self.set_uint32(if t == VARIANT_TYPE_UNKNOWN { VARIANT_SERIALIZABLE_TAG } else { 0 }) {
            if t == VARIANT_TYPE_UNKNOWN {
                let mut unk: Option<Rc<dyn Object>> = None;
                if v.get_val_unknown(IID_IGZ_SERIALIZABLE, &mut unk) {
                    let obj = unk.as_ref().and_then(framework::object::role::<dyn Serializable, _>);
                    let r = self.write_gz_serializable(obj.as_ref());
                    drop(obj);
                    drop(unk);
                    if r {
                        return true;
                    }
                } else if self.write_gz_serializable(None) {
                    return true;
                }
            } else {
                let rec = self.record.borrow().clone().expect("stream without record");
                if rec.set_field_variant(v) {
                    return true;
                }
            }
        }
        self.ok.set(false);
        false
    }

    /// Flushing is a no-op.
    pub fn flush(&self) {}

    /// Writes a signed 8-bit value.
    pub fn set_sint8(&self, v: i8) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_sint8(v))
    }

    /// Writes an unsigned 8-bit value.
    pub fn set_uint8(&self, v: u8) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_uint8(v))
    }

    /// Writes a signed 16-bit value.
    pub fn set_sint16(&self, v: i16) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_sint16(v))
    }

    /// Writes an unsigned 16-bit value.
    pub fn set_uint16(&self, v: u16) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_uint16(v))
    }

    /// Writes a signed 32-bit value.
    pub fn set_sint32(&self, v: i32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_sint32(v))
    }

    /// Writes an unsigned 32-bit value.
    pub fn set_uint32(&self, v: u32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_uint32(v))
    }

    /// Writes a signed 64-bit value.
    pub fn set_sint64(&self, v: i64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_sint64(v))
    }

    /// Writes an unsigned 64-bit value.
    pub fn set_uint64(&self, v: u64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_uint64(v))
    }

    /// Writes a 32-bit float.
    pub fn set_float32(&self, v: f32) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_float32(v))
    }

    /// Writes a 64-bit float.
    pub fn set_float64(&self, v: f64) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_float64(v))
    }

    /// Wraps the bytes of the C string, with length taken from the bytes, in a string and writes it with the string setter.
    pub fn set_rz_char_str(&self, s: &str) -> bool {
        let len = s.as_bytes().iter().position(|&b| b == 0).unwrap_or(s.len());
        let tmp = EngineString::from_str(std::str::from_utf8(&s.as_bytes()[..len]).unwrap_or(""));
        self.set_gz_str(&tmp)
    }

    /// Writes a string value.
    pub fn set_gz_str(&self, v: &EngineString) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_string(v))
    }

    /// Writes the serializable object by having it serialize itself into this stream.
    pub fn set_gz_serializable(&self, obj: &dyn Serializable) -> bool {
        let r = if self.ok.get() { obj.write(self) } else { false };
        self.ok.set(r);
        r
    }

    /// Writes a raw byte buffer.
    pub fn set_void(&self, src: &[u8]) -> bool {
        stream_step(&self.ok, &self.record, |r| r.set_field_void(src))
    }

    /// Returns true when the stream is in a failed state.
    pub fn get_error(&self) -> bool {
        !self.ok.get()
    }

    /// Sets the user data attached to the stream.
    pub fn set_user_data(&self, v: Option<&Rc<dyn VariantInterface>>) {
        assign_user_data(&self.user_data, v);
    }

    /// Returns the user data attached to the stream.
    pub fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.user_data.borrow().clone()
    }
}

impl Object for DBSegmentOStream {
    // Answers the generic stream and segment-stream interface IDs with the embedded interface subobject.
    // Other IIDs are delegated to the base unknown, which answers only the basic IID.
    // Reference counting comes from the base with no side effect, so the trait defaults apply.
    framework::interfaces! { DBSegmentOStream {
        dyn OStream,
        dyn DBSegmentOStreamInterface,
        dyn Object,
    } }
}

impl DBSegmentOStreamInterface for DBSegmentOStream {
    fn as_ostream(self: Rc<Self>) -> Option<Rc<dyn OStream>> {
        Some(self)
    }
    fn flush(&self) {
        self.flush();
    }
    fn set_sint8(&self, signed_byte: i8) -> bool {
        self.set_sint8(signed_byte)
    }
    fn set_uint8(&self, unsigned_byte: u8) -> bool {
        self.set_uint8(unsigned_byte)
    }
    fn set_sint16(&self, signed_short: i16) -> bool {
        self.set_sint16(signed_short)
    }
    fn set_uint16(&self, unsigned_short: u16) -> bool {
        self.set_uint16(unsigned_short)
    }
    fn set_sint32(&self, signed_int: i32) -> bool {
        self.set_sint32(signed_int)
    }
    fn set_uint32(&self, value: u32) -> bool {
        self.set_uint32(value)
    }
    fn set_sint64(&self, value: i64) -> bool {
        self.set_sint64(value)
    }
    fn set_uint64(&self, value: u64) -> bool {
        self.set_uint64(value)
    }
    fn set_float32(&self, value: f32) -> bool {
        self.set_float32(value)
    }
    fn set_float64(&self, value: f64) -> bool {
        self.set_float64(value)
    }
    fn set_rz_char_str(&self, string: &str) -> bool {
        self.set_rz_char_str(string)
    }
    fn set_gz_str(&self, string: &EngineString) -> bool {
        self.set_gz_str(string)
    }
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        self.set_gz_serializable(serializable)
    }
    fn set_void(&self, values: &[u8]) -> bool {
        self.set_void(values)
    }
    fn get_error(&self) -> bool {
        self.get_error()
    }
    fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>) {
        self.set_user_data(user_data);
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.get_user_data()
    }
    fn open(&self, db_segment: Option<&Rc<dyn DBSegmentInterface>>, key: &PersistResourceKey, create: bool) -> bool {
        self.open(db_segment, key, create)
    }
    fn close(&self) -> bool {
        self.close()
    }
    fn is_open(&self) -> bool {
        self.is_open()
    }
    /// Returns the stream's record.
    fn get_record(&self) -> Option<Rc<dyn SerialRecord>> {
        self.record()
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.get_segment()
    }
    fn write_gz_serializable(&self, serializable: Option<&Rc<dyn Serializable>>) -> bool {
        self.write_gz_serializable(serializable)
    }
    fn write_res_key(&self, key: &PersistResourceKey) -> bool {
        self.write_res_key(key)
    }
    fn write_variant(&self, variant: &dyn VariantInterface) -> bool {
        self.write_variant(variant)
    }
}

impl OStream for DBSegmentOStream {
    /// The interface lookup (this, DBSegmentOStream) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn as_db_segment_o_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentOStreamInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn DBSegmentOStreamInterface>)
    }
    fn flush(&self) {
        self.flush();
    }
    fn set_sint8(&self, value: i8) -> bool {
        self.set_sint8(value)
    }
    fn set_uint8(&self, value: u8) -> bool {
        self.set_uint8(value)
    }
    fn set_sint16(&self, value: i16) -> bool {
        self.set_sint16(value)
    }
    fn set_uint16(&self, value: u16) -> bool {
        self.set_uint16(value)
    }
    fn set_sint32(&self, value: i32) -> bool {
        self.set_sint32(value)
    }
    fn set_uint32(&self, value: u32) -> bool {
        self.set_uint32(value)
    }
    fn set_sint64(&self, value: i64) -> bool {
        self.set_sint64(value)
    }
    fn set_uint64(&self, value: u64) -> bool {
        self.set_uint64(value)
    }
    fn set_float32(&self, value: f32) -> bool {
        self.set_float32(value)
    }
    fn set_float64(&self, value: f64) -> bool {
        self.set_float64(value)
    }
    // Trait method of the raw-pointer stream interface: the caller guarantees the pointer.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let tmp = EngineString::from_str(&value.to_string_lossy());
        u32::from(self.set_gz_str(&tmp))
    }
    fn set_gz_str(&self, string: &EngineString) -> bool {
        self.set_gz_str(string)
    }
    fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool {
        self.set_gz_serializable(serializable)
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.set_void(value)
    }
    fn get_error(&self) -> bool {
        self.get_error()
    }
    fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>) {
        self.set_user_data(user_data);
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        self.get_user_data()
    }
}

pub struct DBSegment {
    /// O próprio objeto como `Rc` (o `this` que Open e OpenIStream/OpenOStream repassam).
    me: Weak<DBSegment>,
    /// The packed-file segment base (see the top of the file).
    pub base: Rc<dyn PersistDBSegment>,
    /// The serializer (an `COMSerializerInterface`).
    pub com_serializer: RefCell<Option<Rc<dyn COMSerializerInterface>>>,
    /// The server that handles messages (an `MessageServer2Interface`).
    pub message_server: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub last_error: Cell<u32>,
    /// The progress, as a percentage.
    pub percentage: Cell<f32>,
}

type PackedFileBaseCtor = Rc<dyn Fn() -> Rc<dyn PersistDBSegment>>;

thread_local! {
    static NEW_PACKED_FILE_BASE: RefCell<Option<PackedFileBaseCtor>> = const { RefCell::new(None) };
}

/// Hook for the base packed-file constructor that the segment constructor calls.
/// The base type lives in the upper avenue crate, above av_lib, so the application installs this hook at boot.
/// avenue can also call [`DBSegment::new_with_base`] directly.
pub fn set_new_packed_file_base(f: Option<Rc<dyn Fn() -> Rc<dyn PersistDBSegment>>>) {
    NEW_PACKED_FILE_BASE.with(|g| *g.borrow_mut() = f);
}

impl DBSegment {
    /// Creates a segment: builds the base packed file through the installed hook, then delegates to [`Self::new_with_base`].
    pub fn new() -> Rc<Self> {
        let f = NEW_PACKED_FILE_BASE
            .with(|g| g.borrow().clone())
            .expect("the cGZDBSegmentPackedFile base hook is not installed (avenue's SL::OnAppCreate installs avenue::db_segment::GZDBSegmentPackedFile::new with set_new_packed_file_base)");
        Self::new_with_base(f())
    }

    /// Initializes the segment on an existing base: the last error and the two fields are zeroed.
    /// A new COM serializer is created and stored, and the message server is stored, with reference counts taken.
    /// The percentage is not set here; it stays 0.0 until open resets it before use.
    pub fn new_with_base(base: Rc<dyn PersistDBSegment>) -> Rc<Self> {
        let ser: Rc<dyn COMSerializerInterface> = COMSerializer::new().into_rc();
        let ms2 = ctx().try_ms2();
        Self::from_parts(base, Some(ser), ms2)
    }

    /// Assembles the object already with its members (not the original's constructor, which is not
    /// part of this card).
    pub fn from_parts(
        base: Rc<dyn PersistDBSegment>,
        com_serializer: Option<Rc<dyn COMSerializerInterface>>,
        message_server: Option<Rc<dyn MessageServer2Interface>>,
    ) -> Rc<Self> {
        let seg = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base,
            com_serializer: RefCell::new(com_serializer),
            message_server: RefCell::new(message_server),
            last_error: Cell::new(0),
            percentage: Cell::new(0.0),
        });
        framework::concrete_slot::publish_role(&(seg.clone() as Rc<dyn DBSegmentInterface>));
        seg
    }

    fn this_rc(&self) -> Rc<dyn DBSegmentInterface> {
        self.me.upgrade().expect("cSC4DBSegment outside the Rc")
    }

    fn serializer(&self) -> Option<Rc<dyn COMSerializerInterface>> {
        self.com_serializer.borrow().clone()
    }

    /// Initializes the segment by delegating to the base's init.
    pub fn init(&self) -> bool {
        self.base.init()
    }

    /// Reports whether the segment is open, by delegating to the base.
    pub fn is_open(&self) -> bool {
        self.base.is_open()
    }

    /// If already closed, returns true.
    /// Otherwise saves class objects, then closes the serializer and the base; the three results are combined with bitwise AND, so the close succeeds only if all succeed.
    pub fn close(&self) -> bool {
        if !self.is_open() {
            return true;
        }
        let ser = self.serializer().expect("cSC4DBSegment sem serializador");
        let saved = ser.save_class_objects();
        let closed = ser.close();
        let base = self.base.close().trunc::<u8>() != 0;
        base && (saved & closed)
    }

    /// Closes the segment, releases the serializer and the message server (clearing each before release), then shuts down the base.
    pub fn shutdown(&self) -> bool {
        self.close();
        let s = self.com_serializer.borrow_mut().take();
        drop(s);
        let m = self.message_server.borrow_mut().take();
        drop(m);
        self.base.shutdown()
    }

    /// Resets the percentage to zero, then opens the base and the serializer in read mode.
    /// If any step fails, whatever was opened is closed and it returns false.
    pub fn open(&self, read: bool, create: bool) -> bool {
        self.percentage.set(0.0);
        if self.base.open(read, create) {
            let ser = self.serializer().expect("cSC4DBSegment sem serializador");
            if ser.open(Some(&self.this_rc()), 2 - i32::from(read)) {
                return true;
            }
        }
        if !self.is_open() {
            return false;
        }
        self.close();
        false
    }

    /// Clamps the value to 0..=100 and stores it.
    /// If the halved, truncated value increased, sends a progress message (0xc9e30725) carrying the stored value through the message server.
    pub fn set_percentage_completion(&self, x: f32) {
        let floored = if 0.0 > x { 0.0 } else { x };
        let clamped = if 100.0 < floored { 100.0 } else { floored };
        let old_half = cvtt_i32(self.percentage.get()) / 2;
        let new_half = cvtt_i32(clamped) / 2;
        if clamped > self.percentage.get() {
            self.percentage.set(clamped);
        }
        if new_half <= old_half {
            return;
        }
        let server = self.message_server.borrow().clone().expect("cSC4DBSegment without message server");
        server.send(&msg::PercentageCompletion { percent: cvtt_i64(self.percentage.get()) });
    }
}

impl Drop for DBSegment {
    /// Closes the segment, releases the serializer and the message server, and drops the base.
    fn drop(&mut self) {
        self.close();
        drop(self.com_serializer.get_mut().take());
        drop(self.message_server.get_mut().take());
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for DBSegment {
    // Answers the persist-segment and segment interface IDs with the object itself.
    // Other IIDs are delegated to the base.
    framework::interfaces! { DBSegment {
        dyn PersistDBSegment,
        dyn DBSegmentInterface,
        _ => |o| std::rc::Rc::clone(&o.base) as framework::DynObj,
    } }

    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the base's count.
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.base),
            // Releases a reference through the base's count.
            framework::refcount::Op::Release => framework::refcount::release(&*self.base),
            framework::refcount::Op::Get => framework::refcount::get(&*self.base),
        }
    }
}

/// The persist-segment subobject: Init, Shutdown, Open, `IsOpen` and Close forward to this segment's implementations.
/// The remaining methods forward to the base.
impl PersistDBSegment for DBSegment {
    /// Initialises the segment.
    fn init(&self) -> bool {
        DBSegment::init(self)
    }
    /// Shuts the segment down.
    fn shutdown(&self) -> bool {
        DBSegment::shutdown(self)
    }
    /// Opens the segment with the given flags.
    fn open(&self, read: bool, create: bool) -> bool {
        DBSegment::open(self, read, create)
    }
    /// Reports whether the segment is open.
    fn is_open(&self) -> bool {
        DBSegment::is_open(self)
    }
    /// Closes the segment; the bool result is returned as a `u32`.
    fn close(&self) -> u32 {
        u32::from(DBSegment::close(self))
    }
    framework::delegate! { to self.base;
        fn flush(&self) -> bool;
        fn get_path(&self, out_path: &mut EngineString);
        fn set_path(&self, new_path: &EngineString) -> u32;
        fn lock(&self) -> bool;
        fn unlock(&self) -> bool;
        fn get_segment_id(&self) -> u32;
        fn set_segment_id(&self, id: u32) -> bool;
        fn get_record_count(&self, key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32;
        fn get_resource_key_list(&self, out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>, key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32;
        fn get_resource_key_list_2(&self, out_list: &dyn PersistResourceKeyListInterface) -> bool;
        fn test_for_record(&self, res_key: &PersistResourceKey) -> u32;
        fn get_record_size(&self, res_key: &PersistResourceKey) -> u32;
        fn open_record(&self, res_key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>>;
        fn create_new_record(&self, res_key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>>;
        fn close_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        fn close_record_2(&self, rec_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        fn abort_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        fn abort_record_2(&self, rec_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        fn delete_record(&self, res_key: &PersistResourceKey) -> u32;
        fn read_record(&self, res_key: &PersistResourceKey, buf: *mut c_void, out_size: &mut u32) -> u32;
        fn write_record(&self, res_key: &PersistResourceKey, buf: *mut c_void, len: u32) -> u32;
        fn init_2(&self, id: u32, path: Option<&EngineString>, create: bool) -> bool;
    }
}

impl DBSegmentInterface for DBSegment {
    /// Returns this object's `PersistDBSegment` interface, which is part of the object itself.
    fn as_igz_persist_db_segment(&self) -> Option<Rc<dyn PersistDBSegment>> {
        Some(self.me.upgrade().expect("cSC4DBSegment outside the Rc") as Rc<dyn PersistDBSegment>)
    }

    /// Returns the COM serializer held by the segment.
    fn get_com_serializer(&self) -> Option<Rc<dyn COMSerializerInterface>> {
        self.serializer()
    }

    /// Creates an input stream and opens it on the key.
    /// If opening succeeds, the stream's `DBSegmentIStreamInterface` interface is returned.
    /// The local reference is released before returning.
    fn open_i_stream(&self, key: &PersistResourceKey) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        let s = DBSegmentIStream::new();
        framework::refcount::add_ref(&*s); // Takes an extra reference on the stream.
        let r: Option<Rc<dyn DBSegmentIStreamInterface>> = if s.open(Some(&self.this_rc()), key) {
            framework::refcount::add_ref(&*s); // Takes an extra reference on the stream.
            Some(s.clone())
        } else {
            None
        };
        framework::refcount::release(&*s); // Drops the local reference.
        r
    }

    /// Closes the given input stream.
    fn close_i_stream(&self, s: Option<&Rc<dyn DBSegmentIStreamInterface>>) -> bool {
        s.expect("CloseIStream(0)").close()
    }

    /// Loads the class objects, passing no serializer.
    fn load_class_objects(&self, n: u32) -> bool {
        match self.serializer() {
            Some(s) => s.load_class_objects(n),
            None => false,
        }
    }

    /// Mirror image of `open_i_stream` for output streams.
    fn open_o_stream(&self, key: &PersistResourceKey, from_start: bool) -> Option<Rc<dyn DBSegmentOStreamInterface>> {
        let s = DBSegmentOStream::new();
        framework::refcount::add_ref(&*s); // Takes an extra reference on the stream.
        let r: Option<Rc<dyn DBSegmentOStreamInterface>> = if s.open(Some(&self.this_rc()), key, from_start) {
            framework::refcount::add_ref(&*s); // Takes an extra reference on the stream.
            Some(s.clone())
        } else {
            None
        };
        framework::refcount::release(&*s); // Drops the local reference.
        r
    }

    /// Closes the given output stream.
    fn close_o_stream(&self, s: Option<&Rc<dyn DBSegmentOStreamInterface>>) -> bool {
        s.expect("CloseOStream(0)").close()
    }

    /// Saves the class objects, passing no serializer.
    fn save_class_objects(&self) -> bool {
        match self.serializer() {
            Some(s) => s.save_class_objects(),
            None => false,
        }
    }

    /// Returns the last error code recorded for the segment.
    fn get_last_error(&self) -> i32 {
        self.last_error.get().cast_signed()
    }

    /// Returns the completion percentage of the current operation.
    fn get_percentage_completion(&self) -> f32 {
        self.percentage.get()
    }

    fn set_percentage_completion(&self, percentage: f32) {
        DBSegment::set_percentage_completion(self, percentage);
    }
}

/// `COM()->CreateInstance(clsid, Serializable, &obj)` of onGetSerializable: the framework's
/// `GetClassObject` creates the instance and answers the Serializable face (0xe4fda3d4).
fn gzcom_create_serializable(clsid: u32) -> Option<Rc<dyn Serializable>> {
    ctx().create::<dyn Serializable>(clsid)
}

/// The object for an ID (the node's value).
/// The map node holds a reference: copying the node adds a reference and dropping it releases one.
#[derive(Clone, Default)]
pub struct IDInfo {
    pub object: Option<Rc<dyn Serializable>>,
}

/// Class info: two `u32` counters (the second is incremented when an object of the class is read in) and a map from ID to ID info.
#[derive(Default)]
pub struct ClassInfo {
    pub object_count: u32,
    pub gz_count: u32,
    pub ids: BTreeMap<u64, IDInfo>,
}

impl Clone for ClassInfo {
    /// Copies both counters and every map entry in order, producing an identical map.
    fn clone(&self) -> Self {
        Self { object_count: self.object_count, gz_count: self.gz_count, ids: self.ids.clone() }
    }
}

/// Largest size `get_crc` accepts.
pub const GET_CRC_MAX_SIZE: u32 = 250_000;

pub struct COMSerializer {
    /// The object's own `Rc` (what the interface lookup hands out), set by [`COMSerializer::into_rc`].
    me: crate::occupant_filter::ComSelf<Self>,
    pub tracking_snapshot: Cell<u8>,
    /// A map of `ClassInfo` keyed by `u32`.
    pub map_20: RefCell<BTreeMap<u32, ClassInfo>>,
    /// A map of `ClassInfo` keyed by `u32` (per class, the table that onGet/onSet look up).
    pub map_38: RefCell<BTreeMap<u32, ClassInfo>>,
    /// The current mode.
    pub mode: Cell<u32>,
    /// Cleared by the reset together with the mode (8 bytes); onGetSerializable increments it.
    pub gz_count: Cell<u32>,
    /// The reset clears this and the following byte together, as one u16.
    pub classes_loaded: Cell<u8>,
    pub classes_saved: Cell<u8>,
    /// The open segment (an `DBSegmentInterface`).
    pub segment: RefCell<Option<Rc<dyn DBSegmentInterface>>>,
    /// A `Vec<u8>` that the CRC routine reuses.
    pub crc_buffer: RefCell<Vec<u8>>,
}

impl Default for COMSerializer {
    fn default() -> Self {
        Self::new()
    }
}

impl COMSerializer {
    /// Creates an empty serializer with zeroed fields and empty maps, then resets it.
    pub fn new() -> Self {
        let s = Self {
            me: crate::occupant_filter::ComSelf::default(),
            tracking_snapshot: Cell::new(0),
            map_20: RefCell::new(BTreeMap::new()),
            map_38: RefCell::new(BTreeMap::new()),
            mode: Cell::new(0),
            gz_count: Cell::new(0),
            classes_loaded: Cell::new(0),
            classes_saved: Cell::new(0),
            segment: RefCell::new(None),
            crc_buffer: RefCell::new(Vec::new()),
        };
        s.reset();
        s
    }

    /// Moves the object into its `Rc` and links `me` (every interface answers through it).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Resets the serializer: clears the counter, empties both maps, zeroes the mode and the two flag bytes after it, and drops the segment reference (clearing the field before releasing).
    pub fn reset(&self) {
        self.tracking_snapshot.set(0);
        self.map_20.borrow_mut().clear();
        self.map_38.borrow_mut().clear();
        self.mode.set(0);
        self.gz_count.set(0);
        self.classes_loaded.set(0);
        self.classes_saved.set(0);
        let segment = self.segment.borrow_mut().take();
        drop(segment);
    }

    /// In mode 2 with the saved flag clear, saves the class objects first; otherwise returns true.
    /// Always resets afterwards.
    pub fn close(&self) -> bool {
        let r = if self.mode.get() == 2 && self.classes_saved.get() == 0 { self.save_class_objects() } else { true };
        self.reset();
        r
    }

    /// If already open with a non-zero mode, closes first.
    /// Without a segment, mode 0 or a closed segment returns false; otherwise keeps the segment and the mode.
    pub fn open(&self, segment: Option<&Rc<dyn DBSegmentInterface>>, mode: i32) -> bool {
        if self.segment.borrow().is_some() && self.mode.get() != 0 {
            self.close();
        }
        let Some(seg) = segment else {
            return false;
        };
        let pseg = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment");
        let open = pseg.is_open();
        if mode == 0 || !open {
            return false;
        }
        let same = self.segment.borrow().as_ref().is_some_and(|c| same_object(c, seg));
        if !same {
            let old = self.segment.replace(Some(seg.clone()));
            drop(old);
        }
        self.mode.set(mode.cast_unsigned());
        true
    }

    /// Loads the class objects. Only runs in mode 1 while the directory-tried flag is clear; otherwise returns false.
    /// The version object is used as the streams' user data.
    /// The directory (key 0x499b23fe, 0x299b2d1b, 0) holds a format, a class count and an unused `u32`; the format must be 1.
    /// Each class reads its CLSID (added to the class map if missing), its object count into the first counter and zeroes the second.
    /// Success requires no error, format 1 and closing the directory stream.
    /// Then, for each class in order: opens its stream (clsid, 0x299b2d1b, 0), replacing the previous one, and reads up to 9999999 records (more fails).
    /// Each record: position, size (beyond position + record size fails), CRC checked against the CRC of min(size - 8, 250000) bytes, then the ID (`u32` for versions up to 65, else `u64`).
    /// A CRC mismatch or failed read seeks past the record and fails; otherwise the object is read, and the stream seeks past the record if it is not already there.
    /// Fails if the second counter differs from the first or closing fails.
    /// Progress is reported after each class as i * 100 / classes.
    /// The directory-tried flag is set whenever the directory was attempted.
    pub fn load_class_objects(&self, version: u32) -> bool {
        let variant = crate::property::VariantCom::new();
        variant.set_val_uint32(version);
        let variant: Rc<dyn VariantInterface> = Rc::new(variant);
        if self.mode.get() != 1 || self.classes_loaded.get() != 0 {
            return false;
        }
        let seg = self.segment.borrow().clone().expect("serializer without segment (the original follows the null)");
        let key = PersistResourceKey { type_id: CLASS_DIRECTORY_TYPE, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
        let dir: Option<Rc<dyn DBSegmentIStreamInterface>> = seg.open_i_stream(&key);
        let mut ok = false;
        if dir.is_some() {
            let d = dir.clone().expect("OpenIStream returned 1 without stream");
            d.set_user_data(Some(&variant));
            let mut format = 0u32;
            d.get_uint32(&mut format);
            let mut classes = 0u32;
            d.get_uint32(&mut classes);
            let mut unused = 0u32;
            d.get_uint32(&mut unused);
            // A corrupt class count must not spin for billions of iterations.
            const MAX_CLASS_COUNT: u32 = 999_999;
            if classes > MAX_CLASS_COUNT {
                format = 0;
            }
            if format == 1 {
                while classes != 0 {
                    classes -= 1;
                    if d.get_error() {
                        break;
                    }
                    let mut clsid = 0u32;
                    d.get_uint32(&mut clsid);
                    // Reads straight into the node's `f0` (a failed read keeps it).
                    let mut f0 = self.map_38.borrow_mut().entry(clsid).or_default().object_count;
                    d.get_uint32(&mut f0);
                    let mut map = self.map_38.borrow_mut();
                    let ci = map.get_mut(&clsid).expect("classe inserida");
                    ci.object_count = f0;
                    ci.gz_count = 0;
                }
            }
            let err = d.get_error();
            let closed = seg.close_i_stream(Some(&d));
            ok = closed && !err && (format == 1);
            if ok {
                let total = (self.map_38.borrow().len().trunc::<u32>()).to_f32_lossy();
                let mut stream: Option<Rc<dyn DBSegmentIStreamInterface>> = None;
                let mut i = 0u32;
                let mut cur = self.map_38.borrow().keys().next().copied();
                while let Some(clsid) = cur {
                    let key = PersistResourceKey { type_id: clsid, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
                    drop(stream.take());
                    stream = seg.open_i_stream(&key);
                    if stream.is_some() {
                        let st = stream.clone().expect("OpenIStream returned 1 without stream");
                        st.set_user_data(Some(&variant));
                        // The stream of a segment is always an `DBSegmentIStream`.
                        let rec = st.get_record().expect("an open stream has a record");
                        // The segment's stream is its own IStream (a base class in the original).
                        let is = st.clone().as_istream().expect("the segment stream is an input stream");
                        let count = self.map_38.borrow()[&clsid].object_count;
                        if count <= 9_999_999 {
                            let mut n = 0u32;
                            while n != count {
                                let pos = rec.get_position();
                                let mut size = 0u32;
                                st.get_uint32(&mut size);
                                if size > pos.wrapping_add(rec.get_size()) {
                                    ok = false;
                                    break;
                                }
                                let mut crc = 0u32;
                                st.get_uint32(&mut crc);
                                let len = size.wrapping_sub(8).min(GET_CRC_MAX_SIZE);
                                if self.get_crc(&*rec, len) != Some(crc) {
                                    rec.seek_absolute(pos.wrapping_add(size));
                                    ok = false;
                                    break;
                                }
                                ok = true;
                                let id = if version <= 65 {
                                    let mut v = 0u32;
                                    st.get_uint32(&mut v);
                                    u64::from(v)
                                } else {
                                    let mut v = 0u64;
                                    st.get_uint64(&mut v);
                                    v
                                };
                                let obj = self.on_get_gz_serializable(id, clsid);
                                if let Some(o) = &obj {
                                    o.read(&*is);
                                    let end = pos.wrapping_add(size);
                                    if rec.get_position() != end {
                                        rec.seek_absolute(end);
                                    }
                                } else {
                                    rec.seek_absolute(pos.wrapping_add(size));
                                }
                                drop(obj);
                                n += 1;
                            }
                        } else {
                            ok = false;
                        }
                        let closed = seg.close_i_stream(Some(&st));
                        let (f0, f4) = {
                            let map = self.map_38.borrow();
                            (map[&clsid].object_count, map[&clsid].gz_count)
                        };
                        if f4 != f0 {
                            ok = false;
                        }
                        ok = closed && ok;
                    }
                    seg.set_percentage_completion(i.to_f32_lossy() * 100.0 / total);
                    cur = self
                        .map_38
                        .borrow()
                        .range(clsid.wrapping_add(1)..)
                        .next()
                        .map(|(k, _)| *k)
                        .filter(|k| *k > clsid);
                    if cur.is_none() {
                        break;
                    }
                    i = i.wrapping_add(1);
                }
                drop(stream);
            }
        }
        self.classes_loaded.set(1);
        drop(dir);
        drop(variant);
        ok
    }

    /// Returns true unless in mode 2 with the saved flag clear and either the directory-tried flag is set or the class map is non-empty.
    /// Sets the tracking flag and copies the class map into the snapshot map.
    /// With objects pending, passes over the snapshot until the processed count reaches the object count (re-read each pass, since writes may add more).
    /// For each class with IDs, opens its output stream (clsid, 0x299b2d1b, 0); it must be at the start, otherwise false.
    /// Per ID: writes `u32` 0, `u32` 0, the ID as `u64`, then the object.
    /// On success, records the size at offset 0 and the CRC of min(size - 8, 250000) bytes from offset 8 at offset 4, seeks to the end and increments the written count; on failure seeks back to the start.
    /// The ID is removed from the map; a stream error closes and fails, and failing to close fails.
    /// Progress is reported after each pass as processed * 100 / object count.
    /// Then clears the tracking flag and writes the directory (0x499b23fe, 0x299b2d1b, 0) from the start: `u32` 1, `u32` class count, `s32` written count, then each class's CLSID and second counter.
    /// Closing it with no error sets the saved flag and returns true; otherwise false.
    /// If the directory cannot be opened, sets the saved flag and returns true.
    pub fn save_class_objects(&self) -> bool {
        if self.mode.get() != 2 || self.classes_saved.get() != 0 {
            return true;
        }
        if self.classes_loaded.get() == 0 && self.map_38.borrow().is_empty() {
            return true;
        }
        let seg = self.segment.borrow().clone().expect("serializer without segment (the original follows the null)");
        let mut stream: Option<Rc<dyn DBSegmentOStreamInterface>> = None;
        self.tracking_snapshot.set(1);
        self.map_20.borrow_mut().clear();
        {
            let src = self.map_38.borrow();
            let mut dst = self.map_20.borrow_mut();
            for (k, v) in src.iter() {
                dst.entry(*k).or_insert_with(|| v.clone());
            }
        }
        let mut written = 0u32;
        let mut processed = 0i32;
        if self.gz_count.get() != 0 {
            loop {
                let mut cur = self.map_20.borrow().keys().next().copied();
                while let Some(clsid) = cur {
                    let next = self
                        .map_20
                        .borrow()
                        .range(clsid.wrapping_add(1)..)
                        .next()
                        .map(|(k, _)| *k)
                        .filter(|k| *k > clsid);
                    if !self.map_20.borrow()[&clsid].ids.is_empty() {
                        let key = PersistResourceKey { type_id: clsid, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
                        drop(stream.take());
                        stream = seg.open_o_stream(&key, false);
                        if stream.is_none() {
                            return false;
                        }
                        let st = stream.clone().expect("OpenOStream returned 1 without stream");
                        let rec = st.get_record().expect("an open stream has a record");
                        // The segment's stream is its own OStream (a base class in the original).
                        let os = st.clone().as_ostream().expect("the segment stream is an output stream");
                        let mut it = self.map_20.borrow()[&clsid].ids.keys().next().copied();
                        while let Some(id) = it {
                            let pos = rec.get_position();
                            let (obj, nxt) = {
                                let map = self.map_20.borrow();
                                let ids = &map[&clsid].ids;
                                (
                                    ids[&id].object.clone(),
                                    ids.range(id.wrapping_add(1)..).next().map(|(k, _)| *k).filter(|k| *k > id),
                                )
                            };
                            st.set_uint32(0);
                            st.set_uint32(0);
                            st.set_uint64(id);
                            if obj
                                .as_ref()
                                .expect("cIDInfo without an object (the original follows the null)")
                                .write(&*os)
                            {
                                let end = rec.get_position();
                                rec.seek_absolute(pos);
                                let size = end.wrapping_sub(pos);
                                st.set_uint32(size);
                                rec.seek_absolute(pos.wrapping_add(8));
                                let len = size.wrapping_sub(8).min(GET_CRC_MAX_SIZE);
                                let crc = self.get_crc(&*rec, len).unwrap_or(0);
                                rec.seek_absolute(pos.wrapping_add(4));
                                st.set_uint32(crc);
                                rec.seek_absolute(end);
                                written = written.wrapping_add(1);
                            } else {
                                rec.seek_absolute(pos);
                            }
                            let erased = self.map_20.borrow_mut().get_mut(&clsid).and_then(|c| c.ids.remove(&id));
                            drop(erased);
                            drop(obj);
                            if st.get_error() {
                                seg.close_o_stream(Some(&st));
                                return false;
                            }
                            processed = processed.wrapping_add(1);
                            it = nxt;
                        }
                        if !seg.close_o_stream(Some(&st)) {
                            return false;
                        }
                    }
                    cur = next;
                }
                let total = self.gz_count.get().cast_signed();
                seg.set_percentage_completion(processed.to_f32_lossy() * 100.0 / total.to_f32_lossy());
                if processed == self.gz_count.get().cast_signed() {
                    break;
                }
            }
        }
        self.tracking_snapshot.set(0);
        let key = PersistResourceKey { type_id: CLASS_DIRECTORY_TYPE, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
        drop(stream.take());
        stream = seg.open_o_stream(&key, true);
        if stream.is_none() {
            self.classes_saved.set(1);
            return true;
        }
        let st = stream.clone().expect("OpenOStream returned 1 without stream");
        st.set_uint32(1);
        st.set_uint32(self.map_38.borrow().len().trunc::<u32>());
        st.set_sint32(written.cast_signed());
        let classes: Vec<(u32, u32)> = self.map_38.borrow().iter().map(|(k, c)| (*k, c.gz_count)).collect();
        for (clsid, f4) in classes {
            st.set_uint32(clsid);
            st.set_uint32(f4);
        }
        if !seg.close_o_stream(Some(&st)) || st.get_error() {
            return false;
        }
        self.classes_saved.set(1);
        true
    }

    /// A class not yet in the map first deletes its old stream record (clsid, 0x299b2d1b, 0) if the segment reports that the record exists, then is inserted with both counters zero.
    /// If the ID is already in the class, returns true and does nothing else.
    /// Otherwise inserts the ID, increments the class's second counter and the object count, and keeps a reference to the object.
    /// With the tracking flag set, the object is also recorded in the snapshot. Returns true.
    pub fn on_set_gz_serializable(&self, obj: &Rc<dyn Serializable>, id: u64, clsid: u32) -> bool {
        if !self.map_38.borrow().contains_key(&clsid) {
            let key = PersistResourceKey { type_id: clsid, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
            let seg =
                self.segment.borrow().clone().expect("serializer without segment (the original follows the null)");
            let p = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment (the original follows the null)");
            if p.test_for_record(&key).trunc::<u8>() != 0 {
                let p = seg.as_igz_persist_db_segment().expect("AsIGZPersistDBSegment (the original follows the null)");
                p.delete_record(&key);
            }
            let mut map = self.map_38.borrow_mut();
            let ci = map.entry(clsid).or_default();
            ci.object_count = 0;
            ci.gz_count = 0;
        }
        {
            let mut map = self.map_38.borrow_mut();
            let ci = map.get_mut(&clsid).expect("classe inserida");
            if ci.ids.contains_key(&id) {
                return true;
            }
            ci.ids.insert(id, IDInfo::default());
            ci.gz_count = ci.gz_count.wrapping_add(1);
            self.gz_count.set(self.gz_count.get().wrapping_add(1));
            ci.ids.get_mut(&id).expect("ID inserido").object = Some(obj.clone());
        }
        if self.tracking_snapshot.get() == 0 {
            return true;
        }
        let mut map = self.map_20.borrow_mut();
        let node = map.entry(clsid).or_default().ids.entry(id).or_default();
        node.object = Some(obj.clone());
        true
    }

    /// Without a segment or in mode 0, returns false.
    /// Writes the ID (the object's address) as 64 bits and, if there is an object, its CLSID and registers it via the set step.
    /// Returns whether no error occurred.
    pub fn write_gz_serializable(&self, os: &dyn OStream, obj: Option<&Rc<dyn Serializable>>) -> bool {
        if self.segment.borrow().is_none() || self.mode.get() == 0 {
            return false;
        }
        let clsid = obj.map_or(0, |o| o.get_gzclsid());
        let id = obj.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64);
        os.set_uint64(id);
        if let Some(o) = obj {
            os.set_uint32(clsid);
            self.on_set_gz_serializable(o, id, clsid);
        }
        !os.get_error()
    }

    /// Without a segment or in mode 0, returns false.
    /// Reads the ID as 32 bits if the version from user data is 65 or lower, otherwise as 64 bits.
    /// An ID of 0 yields a null output; otherwise reads the CLSID and fetches the object, and if that succeeds and loading is requested, loads it.
    /// Returns whether no error occurred. The ID and CLSID start at zero.
    pub fn read_gz_serializable(&self, is: &dyn IStream, out: &mut Option<Rc<dyn Serializable>>, load: bool) -> bool {
        if self.segment.borrow().is_none() || self.mode.get() == 0 {
            return false;
        }
        let ud = is.get_user_data().expect("stream without user data (the original follows the null)");
        // SAFETY: the stream's user data is a uint32 variant whose `as_uint32` points at its live value.
        let version = unsafe { *ud.as_uint32() };
        let id = if version <= 65 {
            let mut v = 0u32;
            is.get_uint32(&mut v);
            u64::from(v)
        } else {
            let mut v = 0u64;
            is.get_uint64(&mut v);
            v
        };
        if id == 0 {
            *out = None;
        } else {
            let mut clsid = 0u32;
            is.get_uint32(&mut clsid);
            *out = self.on_get_gz_serializable(id, clsid);
            let ok = out.is_some();
            if ok && load {
                let obj = out.clone().expect("checked just above");
                self.load_single_object(&*obj, id, clsid);
            }
            if !ok {
                return false;
            }
        }
        !is.get_error()
    }

    /// The object for (`id`, `clsid`): `None` when the class is not registered with this
    /// serializer. An ID already known returns its object with an extra reference; otherwise the
    /// object is created through the class registry (`None` on failure), recorded under the ID, and
    /// the class's and the serializer's created-object counters go up.
    pub fn on_get_gz_serializable(&self, id: u64, clsid: u32) -> Option<Rc<dyn Serializable>> {
        {
            let map = self.map_38.borrow();
            let ci = map.get(&clsid)?;
            if let Some(info) = ci.ids.get(&id) {
                let o = info.object.clone().expect("cIDInfo without an object (the original follows the null)");
                framework::refcount::add_ref(&*o); // Takes an extra reference on the object.
                return Some(o);
            }
        }
        let out = gzcom_create_serializable(clsid)?;
        let mut map = self.map_38.borrow_mut();
        let ci = map.get_mut(&clsid).expect("class disappears from the map during CreateInstance");
        let node = ci.ids.entry(id).or_default();
        ci.gz_count = ci.gz_count.wrapping_add(1);
        self.gz_count.set(self.gz_count.get().wrapping_add(1));
        // __construct_node copies the cIDInfo with AddRef: the node keeps its reference.
        framework::refcount::add_ref(&*out);
        node.object = Some(out.clone());
        Some(out)
    }

    /// Looks up (creating if missing) the class entry for clsid and opens its stream (clsid, 0x299b2d1b, 0).
    /// Reads records up to the class's first counter: size (`u32`, must not exceed position + record size), CRC (`u32`, checked against the CRC of min(size - 8, 250000) bytes), then ID (`u64`).
    /// The requested ID reads the object; other records are skipped to position + size.
    /// A wrong CRC seeks to the end of the block and fails.
    /// Returns true only if closing succeeded, there was no error, and the class's second counter equals its first.
    pub fn load_single_object(&self, obj: &dyn Serializable, id: u64, clsid: u32) -> bool {
        self.map_38.borrow_mut().entry(clsid).or_default();
        let key = PersistResourceKey { type_id: clsid, group_id: CLASS_OBJECTS_GROUP, instance_id: 0 };
        let seg = self.segment.borrow().clone().expect("serializer without segment");
        let Some(stream) = seg.open_i_stream(&key) else {
            return false;
        };
        // GetRecord (slot 24)
        let rec = stream.get_record().expect("an open stream has a record");
        // The segment's stream is its own IStream (a base class in the original).
        let is = stream.clone().as_istream().expect("the segment stream is an input stream");
        let count = self.map_38.borrow()[&clsid].object_count;
        let ok = if count.wrapping_sub(1) > 9_999_998 {
            false
        } else {
            let mut i = 0u32;
            loop {
                let pos = rec.get_position();
                let mut size = 0u32;
                is.get_uint32(&mut size);
                let rec_size = rec.get_size();
                if size > pos.wrapping_add(rec_size) {
                    break false;
                }
                let mut crc = 0u32;
                is.get_uint32(&mut crc);
                let n = size.wrapping_sub(8).min(GET_CRC_MAX_SIZE);
                if self.get_crc(&*rec, n) != Some(crc) {
                    rec.seek_absolute(pos.wrapping_add(size));
                    break false;
                }
                let mut oid = 0u64;
                is.get_uint64(&mut oid);
                if oid == id {
                    let r = obj.read(&*is);
                    if r {
                        rec.get_position();
                    }
                    break r;
                }
                rec.seek_absolute(pos.wrapping_add(size));
                i = i.wrapping_add(1);
                if i == count {
                    break true;
                }
            }
        };
        let closed = seg.close_i_stream(Some(&stream));
        let (f0, f4) = {
            let map = self.map_38.borrow();
            let ci = &map[&clsid];
            (ci.object_count, ci.gz_count)
        };
        closed & ok && (f4 == f0)
    }

    /// Returns `None` without touching the record when size exceeds 250000.
    /// Otherwise saves the record position, resizes the buffer to size + 1 (zero-filled on growth, truncated on shrink) and reads size bytes.
    /// If the read succeeds, zeroes the byte at index size and returns the CRC32 of the size bytes; otherwise `None`.
    /// Always restores the saved position.
    pub fn get_crc(&self, record: &dyn SerialRecord, size: u32) -> Option<u32> {
        if size > GET_CRC_MAX_SIZE {
            return None;
        }
        let position = record.get_position();
        let crc = {
            let mut buf = self.crc_buffer.borrow_mut();
            buf.resize(size as usize + 1, 0);
            if record.get_field_void(&mut buf[..], size) {
                buf[size as usize] = 0;
                Some(framework::crc32(&buf[..size as usize]))
            } else {
                None
            }
        };
        record.seek_absolute(position);
        crc
    }
}

impl Drop for COMSerializer {
    /// Closes the serializer, frees the buffer, releases the segment and destroys the two maps, in that order.
    fn drop(&mut self) {
        self.close();
        *self.crc_buffer.get_mut() = Vec::new();
        drop(self.segment.get_mut().take());
        self.map_38.get_mut().clear();
        self.map_20.get_mut().clear();
    }
}

impl Object for COMSerializer {
    // The `COMSerializerInterface` interface (id 0x699899ea) is answered by the inner subobject; other IIDs go to the base object (IID 1 only).
    // AddRef and Release are the base's, with no side effect: the trait defaults.
    framework::interfaces! { COMSerializer {
        dyn COMSerializerInterface,
        dyn Object,
    } }
}

impl COMSerializerInterface for COMSerializer {
    fn open(&self, db_segment: Option<&Rc<dyn DBSegmentInterface>>, version: i32) -> bool {
        self.open(db_segment, version)
    }
    fn close(&self) -> bool {
        self.close()
    }
    /// Returns the current mode.
    fn get_mode(&self) -> i32 {
        self.mode.get().cast_signed()
    }
    fn load_class_objects(&self, version: u32) -> bool {
        self.load_class_objects(version)
    }
    fn save_class_objects(&self) -> bool {
        self.save_class_objects()
    }
    fn write_gz_serializable(&self, ostream: &dyn OStream, serializable: Option<&Rc<dyn Serializable>>) -> bool {
        self.write_gz_serializable(ostream, serializable)
    }
    fn read_gz_serializable(
        &self,
        istream: &dyn IStream,
        out_serializable: &mut Option<Rc<dyn Serializable>>,
        load: bool,
    ) -> bool {
        self.read_gz_serializable(istream, out_serializable, load)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_b0400_prop_pox;

#[cfg(test)]
mod tests_new_base {
    //! The packed-file field is supplied by a hook that the host application installs. Without that hook in place, the hook panics.
    use super::*;

    /// An opaque base: the test only checks that the segment keeps the hook's object.
    struct Base;
    impl framework::Object for Base {}
    impl persist::iface::FakePersistDBSegment for Base {
        // The segment's destructor asks; never opened.
        fn is_open(&self) -> bool {
            false
        }
    }

    #[test]
    fn new_takes_the_installed_packed_file_base() {
        let base: Rc<dyn PersistDBSegment> = Rc::new(Base);
        let b2 = base.clone();
        set_new_packed_file_base(Some(Rc::new(move || b2.clone())));
        let seg = DBSegment::new();
        assert!(Rc::ptr_eq(&seg.base, &base), "+0x08 is the hook's object");
        assert!(seg.com_serializer.borrow().is_some(), "new cSC4COMSerializer at +0x2c8");
        assert_eq!(seg.last_error.get(), 0);
        set_new_packed_file_base(None);
        let err = std::panic::catch_unwind(DBSegment::new).map(|_| ()).expect_err("no base hook");
        let msg = err
            .downcast_ref::<&str>()
            .map(std::string::ToString::to_string)
            .or_else(|| err.downcast_ref::<String>().cloned())
            .unwrap();
        assert!(msg.contains("base hook is not installed"), "{msg}");
    }
}
