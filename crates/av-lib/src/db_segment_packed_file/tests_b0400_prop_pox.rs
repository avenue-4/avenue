//! B0400 ("prop pox"): save/load round trips of the class objects through the segment and class-object serializer, over an in-memory packed file.
//! Community reports: plugins that redefine a base-game static prop as a timed prop (RTK1 -> RTK4: the one-byte Nighttime State Change replaced by Prop Time of Day, two Float32) got their props corrupted once the prop subfile grew past about 6 MB. What these tests pin down on this side of that path:
//! - Writing and reading a prop occupant never consults the exemplar: a timed and a static prop have the same record layout, and both come back field for field.
//! - A reader whose layout no longer matches the writer's (more or fewer bytes, as a redefined exemplar would cause in a class that reads exemplar-dependent fields) cannot shift the following objects: loading seeks every record to its start plus its size after reading it.
//! - A class subfile well past 6 MB (more than 100 000 props) saves, survives the QFS/RefPack round trip the packed file applies to it, and loads back with every prop.

use super::*;
use crate::prop_occupant::{CLSID_PROP_OCCUPANT, PropOccupantObject};
use framework::class_registry::ComClass;
use framework::object::RoleLookup;
use std::collections::BTreeMap as Map;

/// `(type, group, instance)` of a record.
type Key = (u32, u32, u32);
/// The packed file's records: what survives a segment.
type Store = Rc<RefCell<Map<Key, Vec<u8>>>>;

fn k(key: &PersistResourceKey) -> Key {
    (key.type_id, key.group_id, key.instance_id)
}

/// The test's record of the class objects of one segment: a fake game subsystem that keeps its list
/// of objects with `WriteSerializable`, as PropManager does for its props.
const LIST_KEY: PersistResourceKey = PersistResourceKey { type_id: 0x7e57_b401, group_id: 0, instance_id: 0 };
/// Loading accepts 64-bit IDs for versions above 65, while saving always writes 64-bit IDs, so a save from this build loads with a version above 65.
const LOAD_VERSION: u32 = 66;

// ---------------------------------------------------------------------------------------------------
// In-memory packed file: records with PersistDBSerialRecord's little-endian fields.

/// One open record: either a read record, which reads and seeks only within its size, or a write record, which grows on write, seeks anywhere, and sends its bytes to the store on close.
struct MemRecord {
    me: std::rc::Weak<MemRecord>,
    key: PersistResourceKey,
    store: Store,
    data: RefCell<Vec<u8>>,
    pos: Cell<u32>,
    write: bool,
}

impl MemRecord {
    fn new(key: &PersistResourceKey, store: &Store, bytes: Vec<u8>, write: bool) -> Rc<MemRecord> {
        Rc::new_cyclic(|me| MemRecord {
            me: me.clone(),
            key: *key,
            store: store.clone(),
            data: RefCell::new(bytes),
            pos: Cell::new(0),
            write,
        })
    }
    fn read_bytes(&self, dst: &mut [u8]) -> bool {
        let pos = self.pos.get() as usize;
        let d = self.data.borrow();
        if pos + dst.len() > d.len() {
            return false;
        }
        dst.copy_from_slice(&d[pos..pos + dst.len()]);
        self.pos.set((pos + dst.len()).trunc::<u32>());
        true
    }
    fn write_bytes(&self, src: &[u8]) -> bool {
        if !self.write {
            return false;
        }
        let pos = self.pos.get() as usize;
        let mut d = self.data.borrow_mut();
        if pos + src.len() > d.len() {
            d.resize(pos + src.len(), 0);
        }
        d[pos..pos + src.len()].copy_from_slice(src);
        self.pos.set((pos + src.len()).trunc::<u32>());
        true
    }
}

impl Object for MemRecord {
    framework::interfaces! { MemRecord { dyn SerialRecord, dyn PersistDBRecord, dyn Object } }
}

impl PersistDBRecord for MemRecord {
    fn as_serial_record(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn av_iface::PersistDBSerialRecord>> {
        framework::Object::by_id(self, av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD)?
            .role::<dyn av_iface::PersistDBSerialRecord>()
    }
    fn get_key(&self) -> PersistResourceKey {
        self.key
    }
    fn close(&self) -> bool {
        if self.write {
            self.store.borrow_mut().insert(k(&self.key), self.data.borrow().clone());
        }
        true
    }
}

macro_rules! scalar_fields {
    ($($get:ident $set:ident $t:ty;)*) => {$(
        fn $get(&self, v: &mut $t) -> bool {
            let mut b = [0u8; size_of::<$t>()];
            let ok = self.read_bytes(&mut b);
            if ok {
                *v = <$t>::from_le_bytes(b);
            }
            ok
        }
        fn $set(&self, v: $t) -> bool {
            self.write_bytes(&v.to_le_bytes())
        }
    )*};
}

macro_rules! unused_fields {
    ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
        fn $name(&self, $($a: $t),*) -> $r {
            let _ = ($($a,)*);
            unreachable!(concat!("MemRecord::", stringify!($name), " is not on the class-object path"))
        }
    )*};
}

impl SerialRecord for MemRecord {
    scalar_fields! {
        get_field_uint8_ref set_field_uint8 u8;
        get_field_sint8 set_field_sint8 i8;
        get_field_uint16 set_field_uint16 u16;
        get_field_sint16 set_field_sint16 i16;
        get_field_uint32 set_field_uint32 u32;
        get_field_sint32 set_field_sint32 i32;
        get_field_uint64 set_field_uint64 u64;
        get_field_sint64 set_field_sint64 i64;
        get_field_float32 set_field_float32 f32;
        get_field_float64 set_field_float64 f64;
    }
    unused_fields! {
        get_field_sint8_array(d: &mut [i8], c: u32) -> bool;
        get_field_uint16_array(d: &mut [u16], c: u32) -> bool;
        get_field_sint16_array(d: &mut [i16], c: u32) -> bool;
        get_field_uint32_array(d: &mut [u32], c: u32) -> bool;
        get_field_sint32_array(d: &mut [i32], c: u32) -> bool;
        get_field_uint64_array(d: &mut [u64], c: u32) -> bool;
        get_field_sint64_array(d: &mut [i64], c: u32) -> bool;
        get_field_float32_array(d: &mut [f32], c: u32) -> bool;
        get_field_float64_array(d: &mut [f64], c: u32) -> bool;
        get_field_string(v: &mut EngineString) -> bool;
        get_field_res_key(v: &mut PersistResourceKey) -> bool;
        get_field_variant(v: &mut Option<Rc<dyn VariantInterface>>) -> bool;
        set_field_sint8_array(s: &[i8]) -> bool;
        set_field_uint16_array(s: &[u16]) -> bool;
        set_field_sint16_array(s: &[i16]) -> bool;
        set_field_uint32_array(s: &[u32]) -> bool;
        set_field_sint32_array(s: &[i32]) -> bool;
        set_field_uint64_array(s: &[u64]) -> bool;
        set_field_sint64_array(s: &[i64]) -> bool;
        set_field_float32_array(s: &[f32]) -> bool;
        set_field_float64_array(s: &[f64]) -> bool;
        set_field_string(v: &EngineString) -> bool;
        set_field_res_key(v: &PersistResourceKey) -> bool;
        set_field_variant(v: &dyn VariantInterface) -> bool;
        set_size(n: u32) -> bool;
        seek_relative(d: i32) -> bool;
    }
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        self.me.upgrade().map(|r| r as Rc<dyn PersistDBRecord>)
    }
    fn get_field_uint8(&self, dst: &mut [u8], count: u32) -> bool {
        self.read_bytes(&mut dst[..count as usize])
    }
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool {
        self.read_bytes(&mut dst[..count as usize])
    }
    fn set_field_uint8_array(&self, src: &[u8]) -> bool {
        self.write_bytes(src)
    }
    fn set_field_void(&self, src: &[u8]) -> bool {
        self.write_bytes(src)
    }
    fn get_size(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }
    fn get_position(&self) -> u32 {
        self.pos.get()
    }
    /// Read record: seeks only below its size; write record: seeks anywhere.
    fn seek_absolute(&self, pos: u32) -> bool {
        if !self.write && pos >= self.get_size() {
            return false;
        }
        self.pos.set(pos);
        true
    }
}

/// The packed file under the database segment.
struct MemBase {
    store: Store,
}

macro_rules! unused_slots {
    ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {$(
        fn $name(&self, $($a: $t),*) -> $r {
            let _ = ($($a,)*);
            unreachable!(concat!("MemBase::", stringify!($name), " is not on the class-object path"))
        }
    )*};
}

impl Object for MemBase {}

impl PersistDBSegment for MemBase {
    unused_slots! {
        shutdown() -> bool;
        flush() -> bool;
        get_path(a0: &mut EngineString) -> ();
        set_path(a0: &EngineString) -> u32;
        lock() -> bool;
        unlock() -> bool;
        get_segment_id() -> u32;
        set_segment_id(a0: u32) -> bool;
        get_record_count(a0: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32;
        get_resource_key_list(a0: Option<&Rc<dyn PersistResourceKeyListInterface>>, a1: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32;
        get_resource_key_list_2(a0: &dyn PersistResourceKeyListInterface) -> bool;
        get_record_size(a0: &PersistResourceKey) -> u32;
        close_record_2(a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        abort_record(a0: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        abort_record_2(a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        read_record(a0: &PersistResourceKey, a1: *mut c_void, a2: &mut u32) -> u32;
        write_record(a0: &PersistResourceKey, a1: *mut c_void, a2: u32) -> u32;
        init_2(a0: u32, a1: Option<&EngineString>, a2: bool) -> bool;
    }
    fn init(&self) -> bool {
        true
    }
    fn open(&self, _read: bool, _create: bool) -> bool {
        true
    }
    fn is_open(&self) -> bool {
        true
    }
    fn close(&self) -> u32 {
        1
    }
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.store.borrow().contains_key(&k(key)))
    }
    fn delete_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.store.borrow_mut().remove(&k(key)).is_some())
    }
    /// Mode 1 reads an existing record; mode 2 writes into it, starting from its bytes.
    fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        let bytes = self.store.borrow().get(&k(key)).cloned()?;
        Some(MemRecord::new(key, &self.store, bytes, mode == 2))
    }
    fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        Some(MemRecord::new(key, &self.store, Vec::new(), true))
    }
    fn close_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        u32::from(rec.is_some_and(|r| r.close()))
    }
}

/// A DBSegment over the store, with its own COMSerializer, opened for `read` or write.
fn open_segment(store: &Store, read: bool) -> (Rc<DBSegment>, Rc<COMSerializer>) {
    let base: Rc<dyn PersistDBSegment> = Rc::new(MemBase { store: store.clone() });
    let ser = COMSerializer::new().into_rc();
    // The real bus: the segment only sends its percentage-completion message, which nobody observes here.
    let ms2: Rc<dyn MessageServer2Interface> = framework::message2::MessageServer2::new();
    let seg = DBSegment::from_parts(base, Some(ser.clone() as Rc<dyn COMSerializerInterface>), Some(ms2));
    assert!(seg.open(read, !read), "cSC4DBSegment::Open");
    (seg, ser)
}

/// Save: the list record (count, then `WriteSerializable` of each object), then `Close` runs
/// `SaveClassObjects`.
fn save(objects: &[Rc<dyn Serializable>]) -> Store {
    let store: Store = Rc::default();
    let (seg, ser) = open_segment(&store, false);
    let dseg: Rc<dyn DBSegmentInterface> = seg.clone();
    let st = dseg.open_o_stream(&LIST_KEY, true).unwrap();
    let os = st.role::<dyn OStream>().unwrap();
    os.set_uint32(objects.len().trunc::<u32>());
    for o in objects {
        assert!(ser.write_gz_serializable(&*os, Some(o)));
    }
    assert!(dseg.close_o_stream(Some(&st)));
    assert!(seg.close(), "cSC4DBSegment::Close (SaveClassObjects)");
    store
}

/// Load: `LoadClassObjects`, then the list record's `ReadSerializable`s. Returns the objects and
/// `LoadClassObjects`' result.
fn load(store: &Store) -> (Vec<Rc<dyn Serializable>>, bool) {
    let (seg, ser) = open_segment(store, true);
    let loaded = ser.load_class_objects(LOAD_VERSION);
    let dseg: Rc<dyn DBSegmentInterface> = seg.clone();
    let st = dseg.open_i_stream(&LIST_KEY).unwrap();
    let variant = crate::property::VariantCom::new();
    variant.set_val_uint32(LOAD_VERSION);
    let variant: Rc<dyn VariantInterface> = Rc::new(variant);
    st.set_user_data(Some(&variant));
    let is = st.role::<dyn IStream>().unwrap();
    let mut n = 0u32;
    is.get_uint32(&mut n);
    let mut out = Vec::new();
    for _ in 0..n {
        let mut o = None;
        assert!(ser.read_gz_serializable(&*is, &mut o, false));
        out.push(o.expect("a saved object"));
    }
    assert!(dseg.close_i_stream(Some(&st)));
    seg.close();
    (out, loaded)
}

/// The QFS (`RefPack`) round trip the packed file applies to a compressed record, on every record of the store.
fn through_qfs(store: &Store) -> Store {
    let out: Store = Rc::default();
    for (key, bytes) in store.borrow().iter() {
        let packed = framework::refpack::compress(bytes, true);
        let unpacked = framework::refpack::decompress(&packed).expect("RefPack stream decodes");
        assert_eq!(unpacked.len(), bytes.len(), "decompressed length of {key:x?}");
        assert!(unpacked == *bytes, "RefPack round trip of {key:x?}");
        out.borrow_mut().insert(*key, unpacked);
    }
    out
}

fn world(extra: &[ComClass]) -> av_testkit::World {
    av_testkit::World::builder().classes(crate::classes::CLASSES).classes(extra).build()
}

// ---------------------------------------------------------------------------------------------------
// Props.

/// A prop of type `t` at `i`; `timed`: the Prop Time of Day range an RTK4 exemplar gives (19.0-6.5,
/// stored x10), else none (RTK1: a static prop).
fn prop(i: u32, t: u32, timed: bool) -> Rc<PropOccupantObject> {
    let p = PropOccupantObject::new();
    p.prop.set_prop_type(t);
    let x = i.to_f32_lossy();
    p.prop.set_bounding_box(&[x, 1.0, -x], &[x + 2.0, 3.0, 2.0 - x]);
    p.prop.set_lot_tag(i);
    p.prop.set_random_chance((i % 100) as u8);
    p.prop.set_prop_usage((i % 7) as u8);
    if timed {
        p.prop.time_start.set(190);
        p.prop.time_end.set(65);
    }
    p.prop.timer_bits.set((i % 16) as u8);
    p
}

type PropFields = (u32, [f32; 3], [f32; 3], u8, u8, u8, u8, i32, u8, u8);

/// The fields the prop occupant writes.
// The data pointer of the serializable face is the `Rc` allocation of the occupant object, which is aligned.
#[allow(clippy::cast_ptr_alignment)]
fn fields(o: &Rc<dyn Serializable>) -> PropFields {
    assert_eq!(o.get_gzclsid(), CLSID_PROP_OCCUPANT, "a cSC4PropOccupant");
    // SAFETY: PropOccupantObject's Serializable face is `self as Rc<dyn Serializable>`
    // (com_class! in prop_occupant.rs), so the face's data pointer is the PropOccupantObject, which
    // `o` keeps alive.
    let q = unsafe { &(*Rc::as_ptr(o).cast::<PropOccupantObject>()).prop };
    (
        q.get_prop_type(),
        q.bbox_min.get(),
        q.bbox_max.get(),
        q.time_start.get(),
        q.time_end.get(),
        q.random_chance.get(),
        q.usage.get(),
        q.lot_tag.get(),
        q.timer_bits.get(),
        q.orientation.get(),
    )
}

/// The class record of the props: (size, CRC, ID, body) per object, in ID order.
fn prop_records(store: &Store) -> Vec<Vec<u8>> {
    let s = store.borrow();
    let bytes = &s[&(CLSID_PROP_OCCUPANT, CLASS_OBJECTS_GROUP, 0)];
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let size = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        out.push(bytes[at..at + size].to_vec());
        at += size;
    }
    out
}

/// RTK1 -> RTK4: the base-game type `0x0a5c_0001` is saved once as a static prop and once as the timed prop a plugin turns it into. Writing and reading always store the time-of-day range and never consult the exemplar, so both records have the same length and both props come back with every field; the class directory counts both.
#[test]
fn b0400_static_and_timed_prop_round_trip_with_the_same_layout() {
    let _w = world(&[]);
    let maxis_type = 0x0a5c_0001;
    let props = [prop(1, maxis_type, false), prop(2, maxis_type, true), prop(3, maxis_type, false)];
    let objs: Vec<Rc<dyn Serializable>> = props.iter().map(|p| p.clone() as Rc<dyn Serializable>).collect();
    let want: Vec<_> = objs.iter().map(fields).collect();
    let store = save(&objs);
    let recs = prop_records(&store);
    assert_eq!(recs.len(), 3);
    assert!(recs.iter().all(|r| r.len() == recs[0].len()), "timed and static props share one layout");
    let (back, ok) = load(&store);
    assert!(ok, "LoadClassObjects");
    let got: Vec<_> = back.iter().map(fields).collect();
    assert_eq!(got, want);
}

/// More than 6 MB of props in one class subfile (the threshold of the community reports), timed and
/// static props mixed, through `SaveClassObjects`, the QFS round trip and `LoadClassObjects`: every prop
/// comes back with every field.
#[test]
fn b0400_prop_subfile_past_6_mb_round_trips() {
    let _w = world(&[]);
    const N: u32 = 110_000;
    let objs: Vec<Rc<dyn Serializable>> =
        (0..N).map(|i| prop(i, 0x0a5c_0000 + i % 37, i % 3 == 0) as Rc<dyn Serializable>).collect();
    let want: Vec<_> = objs.iter().map(fields).collect();
    let store = save(&objs);
    let size = store.borrow()[&(CLSID_PROP_OCCUPANT, CLASS_OBJECTS_GROUP, 0)].len();
    assert!(size > 6 << 20, "the prop subfile is {size} bytes, not past 6 MB");
    let store = through_qfs(&store);
    let (back, ok) = load(&store);
    assert!(ok, "LoadClassObjects");
    assert_eq!(back.len(), N as usize);
    let got: Vec<_> = back.iter().map(fields).collect();
    assert!(got == want, "a prop changed in the >6 MB round trip");
}

// ---------------------------------------------------------------------------------------------------
// A reader whose layout differs from the writer's.

/// Test-only class: a tag and a body of `len` bytes. `Read` reads [`MISREAD`] more (positive) or
/// fewer (negative) bytes than were written for the tag set in [`MISREAD_TAG`], as a class whose
/// layout depended on a redefined exemplar would (RTK1 -> RTK4: one u8 against two f32, 7 bytes).
struct Blob {
    tag: Cell<u32>,
    len: Cell<u32>,
}

const CLSID_BLOB: u32 = 0x7e57_b400;

thread_local! {
    static MISREAD_TAG: Cell<u32> = const { Cell::new(u32::MAX) };
    static MISREAD: Cell<i32> = const { Cell::new(0) };
}

impl Object for Blob {
    framework::interfaces! { Blob { dyn Serializable, dyn Object, struct Blob } }
}

impl framework::object::InterfaceId for Blob {
    const IID: u32 = 0x7e57_b402;
}
framework::role_slot!(Blob);

impl Serializable for Blob {
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint32(self.tag.get());
        s.set_uint32(self.len.get());
        for _ in 0..self.len.get() {
            s.set_uint8(self.tag.get().trunc::<u8>());
        }
        !s.get_error()
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let mut tag = 0;
        s.get_uint32(&mut tag);
        let mut len = 0;
        s.get_uint32(&mut len);
        let skew = if tag == MISREAD_TAG.get() { MISREAD.get() } else { 0 };
        let mut b = 0u8;
        for _ in 0..(len.cast_signed() + skew).max(0) {
            s.get_uint8(&mut b);
        }
        self.tag.set(tag);
        self.len.set(len);
        !s.get_error()
    }
    fn get_gzclsid(&self) -> u32 {
        CLSID_BLOB
    }
}

fn blob(tag: u32, len: u32) -> Rc<dyn Serializable> {
    Rc::new(Blob { tag: Cell::new(tag), len: Cell::new(len) })
}

/// One object read with a different layout (7 bytes too many, then 7 too few) does not move the stream for the objects after it: loading seeks to position plus size after each read, so every other object still loads with its own data.
#[test]
fn b0400_a_misread_object_does_not_shift_the_rest() {
    let _w = world(&[ComClass::new(CLSID_BLOB, || -> Rc<dyn Object> {
        Rc::new(Blob { tag: Cell::new(0), len: Cell::new(0) })
    })]);
    let objs: Vec<Rc<dyn Serializable>> = (0..50).map(|i| blob(i, 3 + i % 11)).collect();
    let store = save(&objs);
    for skew in [7, -7] {
        // The object with the lowest ID: whichever object the class record holds first.
        let first = {
            let s = store.borrow();
            let b = &s[&(CLSID_BLOB, CLASS_OBJECTS_GROUP, 0)];
            u32::from_le_bytes(b[16..20].try_into().unwrap())
        };
        MISREAD_TAG.set(first);
        MISREAD.set(skew);
        let (back, ok) = load(&store);
        assert!(ok, "LoadClassObjects with a skew of {skew}");
        for (i, o) in back.iter().enumerate() {
            let b = o.role::<Blob>().unwrap();
            assert_eq!(
                (b.tag.get(), b.len.get()),
                (i.trunc::<u32>(), 3 + i.trunc::<u32>() % 11),
                "object {i}, skew {skew}"
            );
        }
    }
    MISREAD_TAG.set(u32::MAX);
}
