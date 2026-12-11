//! Integration without a fake of the game's classes: AutoLoadStream/AutoSaveStream over a real
//! DBSegment, with the real streams. Only the base DBSegmentPackedFile (not yet ported as a COM
//! object) and its record are an in-memory version.
use super::*;
use crate::db_segment_packed_file::{COMSerializer, DBSegment};
use framework::object::RoleLookup;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Weak;

const KEY: PersistResourceKey = PersistResourceKey { type_id: 0x1234, group_id: 0x56, instance_id: 0x78 };

/// Registro em memória (little-endian, como o DBPF).
struct RamRecord {
    me: Weak<RamRecord>,
    data: RefCell<Vec<u8>>,
    pos: Cell<u32>,
    closes: Cell<u32>,
}

impl RamRecord {
    fn read<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get() as usize;
        let d = self.data.borrow();
        let b: [u8; N] = d.get(p..p + N)?.try_into().ok()?;
        self.pos.set((p + N).trunc::<u32>());
        Some(b)
    }
    fn write(&self, b: &[u8]) -> bool {
        let p = self.pos.get() as usize;
        let mut d = self.data.borrow_mut();
        if d.len() < p + b.len() {
            d.resize(p + b.len(), 0);
        }
        d[p..p + b.len()].copy_from_slice(b);
        self.pos.set((p + b.len()).trunc::<u32>());
        true
    }
}

impl Object for RamRecord {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        match iid {
            IID_IGZ_PERSIST_DB_SERIAL_RECORD => {
                Some(framework::answer!(dyn PersistDBSerialRecord, std::rc::Rc::clone(&self)))
            }
            _ => None,
        }
    }
}

impl PersistDBRecord for RamRecord {
    fn as_serial_record(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn av_iface::PersistDBSerialRecord>> {
        framework::Object::by_id(self, av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD)?
            .role::<dyn av_iface::PersistDBSerialRecord>()
    }
    fn get_key(&self) -> PersistResourceKey {
        unreachable!()
    }
    fn close(&self) -> bool {
        unreachable!()
    }
}

impl PersistDBSerialRecord for RamRecord {
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        Some(self.me.upgrade()? as Rc<dyn PersistDBRecord>)
    }
    fn get_field_uint16(&self, v: &mut u16) -> bool {
        self.read().map(|b| *v = u16::from_le_bytes(b)).is_some()
    }
    fn get_field_uint32(&self, v: &mut u32) -> bool {
        self.read().map(|b| *v = u32::from_le_bytes(b)).is_some()
    }
    fn get_field_uint64(&self, v: &mut u64) -> bool {
        self.read().map(|b| *v = u64::from_le_bytes(b)).is_some()
    }
    fn set_field_uint16(&self, v: u16) -> bool {
        self.write(&v.to_le_bytes())
    }
    fn set_field_uint32(&self, v: u32) -> bool {
        self.write(&v.to_le_bytes())
    }
    fn set_field_uint64(&self, v: u64) -> bool {
        self.write(&v.to_le_bytes())
    }
    fn get_size(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }
    fn get_position(&self) -> u32 {
        self.pos.get()
    }
    fn seek_absolute(&self, pos: u32) -> bool {
        self.pos.set(pos);
        true
    }
    fn get_field_uint8_ref(&self, _v: &mut u8) -> bool {
        unreachable!()
    }
    fn get_field_uint8(&self, _d: &mut [u8], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint8(&self, _v: &mut i8) -> bool {
        unreachable!()
    }
    fn get_field_sint8_array(&self, _d: &mut [i8], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint16_array(&self, _d: &mut [u16], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint16(&self, _v: &mut i16) -> bool {
        unreachable!()
    }
    fn get_field_sint16_array(&self, _d: &mut [i16], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint32_array(&self, _d: &mut [u32], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint32(&self, _v: &mut i32) -> bool {
        unreachable!()
    }
    fn get_field_sint32_array(&self, _d: &mut [i32], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint64_array(&self, _d: &mut [u64], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint64(&self, _v: &mut i64) -> bool {
        unreachable!()
    }
    fn get_field_sint64_array(&self, _d: &mut [i64], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_float32(&self, _v: &mut f32) -> bool {
        unreachable!()
    }
    fn get_field_float32_array(&self, _d: &mut [f32], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_float64(&self, _v: &mut f64) -> bool {
        unreachable!()
    }
    fn get_field_float64_array(&self, _d: &mut [f64], _c: u32) -> bool {
        unreachable!()
    }
    fn get_field_string(&self, _v: &mut EngineString) -> bool {
        unreachable!()
    }
    fn get_field_res_key(&self, _v: &mut PersistResourceKey) -> bool {
        unreachable!()
    }
    fn get_field_variant(&self, _v: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        unreachable!()
    }
    fn get_field_void(&self, _d: &mut [u8], _c: u32) -> bool {
        unreachable!()
    }
    fn set_field_uint8(&self, _v: u8) -> bool {
        unreachable!()
    }
    fn set_field_uint8_array(&self, _s: &[u8]) -> bool {
        unreachable!()
    }
    fn set_field_sint8(&self, _v: i8) -> bool {
        unreachable!()
    }
    fn set_field_sint8_array(&self, _s: &[i8]) -> bool {
        unreachable!()
    }
    fn set_field_uint16_array(&self, _s: &[u16]) -> bool {
        unreachable!()
    }
    fn set_field_sint16(&self, _v: i16) -> bool {
        unreachable!()
    }
    fn set_field_sint16_array(&self, _s: &[i16]) -> bool {
        unreachable!()
    }
    fn set_field_uint32_array(&self, _s: &[u32]) -> bool {
        unreachable!()
    }
    fn set_field_sint32(&self, _v: i32) -> bool {
        unreachable!()
    }
    fn set_field_sint32_array(&self, _s: &[i32]) -> bool {
        unreachable!()
    }
    fn set_field_uint64_array(&self, _s: &[u64]) -> bool {
        unreachable!()
    }
    fn set_field_sint64(&self, _v: i64) -> bool {
        unreachable!()
    }
    fn set_field_sint64_array(&self, _s: &[i64]) -> bool {
        unreachable!()
    }
    fn set_field_float32(&self, _v: f32) -> bool {
        unreachable!()
    }
    fn set_field_float32_array(&self, _s: &[f32]) -> bool {
        unreachable!()
    }
    fn set_field_float64(&self, _v: f64) -> bool {
        unreachable!()
    }
    fn set_field_float64_array(&self, _s: &[f64]) -> bool {
        unreachable!()
    }
    fn set_field_string(&self, _v: &EngineString) -> bool {
        unreachable!()
    }
    fn set_field_res_key(&self, _v: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn set_field_variant(&self, _v: &dyn VariantInterface) -> bool {
        unreachable!()
    }
    fn set_field_void(&self, _s: &[u8]) -> bool {
        unreachable!()
    }
    fn set_size(&self, _size: u32) -> bool {
        unreachable!()
    }
    fn seek_relative(&self, _d: i32) -> bool {
        unreachable!()
    }
}

/// A base DBSegmentPackedFile em memória, com um registro na chave `KEY`.
struct RamBase {
    open: Cell<bool>,
    record: Rc<RamRecord>,
}

impl Object for RamBase {}

impl PersistDBSegment for RamBase {
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn open_record(&self, key: &PersistResourceKey, _mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        if *key != KEY {
            return None;
        }
        self.record.pos.set(0);
        Some(self.record.clone())
    }
    fn close_record(&self, r: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        assert!(r.is_some());
        self.record.closes.set(self.record.closes.get() + 1);
        1
    }
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn open(&self, _a0: bool, _a1: bool) -> bool {
        unreachable!()
    }
    fn close(&self) -> u32 {
        unreachable!()
    }
    fn flush(&self) -> bool {
        unreachable!()
    }
    fn get_path(&self, _a0: &mut EngineString) {
        unreachable!()
    }
    fn set_path(&self, _a0: &EngineString) -> u32 {
        unreachable!()
    }
    fn lock(&self) -> bool {
        unreachable!()
    }
    fn unlock(&self) -> bool {
        unreachable!()
    }
    fn get_segment_id(&self) -> u32 {
        unreachable!()
    }
    fn set_segment_id(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn get_record_count(&self, _a0: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        unreachable!()
    }
    fn get_resource_key_list(
        &self,
        _a0: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        _a1: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        unreachable!()
    }
    fn get_resource_key_list_2(&self, _a0: &dyn PersistResourceKeyListInterface) -> bool {
        unreachable!()
    }
    /// No old class record exists: the serializer asks before it first saves an object of a class.
    fn test_for_record(&self, _a0: &PersistResourceKey) -> u32 {
        0
    }
    fn get_record_size(&self, _a0: &PersistResourceKey) -> u32 {
        unreachable!()
    }
    fn create_new_record(&self, _a0: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        unreachable!()
    }
    fn close_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        unreachable!()
    }
    fn abort_record(&self, _a0: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        unreachable!()
    }
    fn abort_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        unreachable!()
    }
    fn delete_record(&self, _a0: &PersistResourceKey) -> u32 {
        unreachable!()
    }
    fn read_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: &mut u32) -> u32 {
        unreachable!()
    }
    fn write_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: u32) -> u32 {
        unreachable!()
    }
    fn init_2(&self, _a0: u32, _a1: Option<&EngineString>, _a2: bool) -> bool {
        unreachable!()
    }
}

fn segment(bytes: Vec<u8>) -> (Rc<DBSegment>, Rc<RamBase>) {
    let record = Rc::new_cyclic(|me| RamRecord {
        me: me.clone(),
        data: RefCell::new(bytes),
        pos: Cell::new(0),
        closes: Cell::new(0),
    });
    let base = Rc::new(RamBase { open: Cell::new(true), record });
    (DBSegment::from_parts(base.clone(), None, None), base)
}

/// The auto-load stream reads from the DB segment: it gets the persist interface from the segment, opens the record as an input stream, and queries the serial record from that stream.
/// The version and a uint32 are read from this serial record.
#[test]
fn auto_load_stream_reads_real_segment() {
    let (seg, base) = segment(vec![0x07, 0x00, 0xef, 0xbe, 0xad, 0xde]);
    let pseg: Rc<dyn PersistDBSegment> = seg.clone();
    let db = pseg.role::<dyn DBSegmentInterface>().expect("QI cISC4DBSegment");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&db), Rc::as_ptr(&seg)));
    drop(db);
    {
        let s = AutoLoadStream::new(Some(&pseg), KEY.type_id, KEY.group_id, KEY.instance_id);
        assert!(s.is_open());
        assert_eq!(s.version, 7);
        let is = s.stream.clone().unwrap();
        let rec = is.get_record().expect("GetRecord");
        assert!(std::ptr::addr_eq(Rc::as_ptr(&rec), Rc::as_ptr(&base.record)));
        let mut v = 0u32;
        assert!(is.get_uint32(&mut v));
        assert_eq!(v, 0xdead_beef);
        assert!(!is.get_error());
    }
    // ~AutoLoadStream: CloseIStream -> CloseRecord na base.
    assert_eq!(base.record.closes.get(), 1);
    let miss = AutoLoadStream::new(Some(&pseg), KEY.type_id, KEY.group_id, 0);
    assert!(!miss.is_open());
    drop(miss);
    base.open.set(false);
}

/// A serializable object with a count of its own, like a lot: its last release runs its shutdown.
struct CountedSerializable {
    ref_count: framework::refcount::RefCount,
    shutdowns: Cell<u32>,
}

impl Object for CountedSerializable {
    framework::count_op!(ref_count => |o: &CountedSerializable| o.shutdowns.set(o.shutdowns.get() + 1));

    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        match iid {
            IID_IGZ_SERIALIZABLE => Some(framework::answer!(dyn Serializable, std::rc::Rc::clone(&self))),
            _ => None,
        }
    }
}

impl Serializable for CountedSerializable {
    fn write(&self, _ostream: &dyn OStream) -> bool {
        unreachable!("the object body is written when the serializer closes")
    }
    fn read(&self, _istream: &dyn IStream) -> bool {
        unreachable!()
    }
    fn get_gzclsid(&self) -> u32 {
        0x0bad_cafe
    }
}

/// Writing an object into a save leaves its reference count as it was. The original's interface
/// lookup adds a reference and the writer releases it again; a release without that reference would
/// take one from every saved lot, shutting down a lot that is still in the city (its population
/// lists emptied, and the next `SetPopulation` indexing past them).
#[test]
fn writing_a_counted_object_leaves_its_reference_count_as_it_was() {
    let (seg, base) = segment(Vec::new());
    let ser: Rc<dyn COMSerializerInterface> = COMSerializer::new().into_rc();
    let db: Rc<dyn DBSegmentInterface> = seg.clone();
    assert!(ser.open(Some(&db), 1));
    *seg.com_serializer.borrow_mut() = Some(ser);
    let pseg: Rc<dyn PersistDBSegment> = seg.clone();
    let held_once = framework::refcount::RefCount::new(1);
    let lot = Rc::new(CountedSerializable { ref_count: held_once, shutdowns: Cell::new(0) });
    {
        let s = AutoSaveStream::new(Some(&pseg), KEY.type_id, KEY.group_id, KEY.instance_id, 1);
        let os = s.output_stream.clone().unwrap();
        assert!(write_serializable_rc(&*os, Some(&lot)));
    }
    assert_eq!(lot.ref_count.get(), 1);
    assert_eq!(lot.shutdowns.get(), 0, "the save must not shut the object down");
    base.open.set(false);
    drop(seg.com_serializer.borrow_mut().take());
}

/// The auto-save stream writes the version, then the serializer writes the null object as ID 0 through the output stream interface it queries from the segment stream.
/// The load stream reads this back.
#[test]
fn auto_save_stream_and_write_gz_serializable() {
    let (seg, base) = segment(Vec::new());
    let ser: Rc<dyn COMSerializerInterface> = COMSerializer::new().into_rc();
    let db: Rc<dyn DBSegmentInterface> = seg.clone();
    // `WriteSerializable` only requires a non-zero mode. Mode 1 avoids the class-object save on the serializer's close, which is still pending.
    assert!(ser.open(Some(&db), 1));
    *seg.com_serializer.borrow_mut() = Some(ser);
    let pseg: Rc<dyn PersistDBSegment> = seg.clone();
    {
        let s = AutoSaveStream::new(Some(&pseg), KEY.type_id, KEY.group_id, KEY.instance_id, 3);
        assert!(s.is_open());
        let os = s.output_stream.clone().unwrap();
        assert!(write_serializable_rc::<dyn Object>(&*os, None));
        os.set_uint32(0x0102_0304);
    }
    assert_eq!(base.record.closes.get(), 1);
    assert_eq!(*base.record.data.borrow(), [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 3, 2, 1]);
    let s = AutoLoadStream::new(Some(&pseg), KEY.type_id, KEY.group_id, KEY.instance_id);
    assert_eq!(s.version, 3);
    drop(s);
    // The serializer holds the segment (a cycle, as the original's AddRef does): closes the base so that
    // ~DBSegment does not call SaveClassObjects, and breaks the cycle.
    base.open.set(false);
    drop(seg.com_serializer.borrow_mut().take());
}
