//! [`RamSegment`]: a save file in memory, for the Save/Load and Write/Read behaviours.
//! It stands in for the database segment the game hands a class while saving. It opens and closes output and input streams for records by key, with typed fields little-endian as the save format stores them. A record is kept when its output stream closes. The records are what the test asserts: their bytes match the layout of each field the class writes.
//! Test fake: there is no COM serializer. Writing a null object stores a u32 0, and reading a u32 0 yields a null object. An object is written as a u32 object id (1, 2, ... per segment, the same object once), and its own bytes go to the record `(clsid, OBJECT_GROUP, id)`. Reading that id creates the object with the factory registered for its CLSID via [`RamSegment::register_class`] and reads it from that record. The real serializer's object-ID class table is not modelled, so only the objects' own bytes match. An object of a class without a factory is `unreachable!` on read.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::EngineString;
use framework::Object;
use framework::cast::*;
use persist::iface::{PersistDBRecord, PersistDBSegment, PersistResourceKeyFilter, PersistResourceKeyListInterface};

/// A record key as `(type, group, instance)`.
pub type Tgi = (u32, u32, u32);

fn tgi(k: &PersistResourceKey) -> Tgi {
    (k.type_id, k.group_id, k.instance_id)
}

/// The group of the records that hold the objects `WriteSerializable` wrote (fake's own key).
pub const OBJECT_GROUP: u32 = 0x7e57_0b1e;

/// What creates an object of one CLSID for `ReadSerializable`.
pub type ClassFactory = fn() -> Rc<dyn Serializable>;

/// The segment: its records by key.
pub struct RamSegment {
    me: Weak<RamSegment>,
    records: RefCell<BTreeMap<Tgi, Vec<u8>>>,
    /// Object id - 1 -> (CLSID, the object's address): what `WriteSerializable` wrote.
    objects: RefCell<Vec<(u32, *const ())>>,
    classes: RefCell<BTreeMap<u32, ClassFactory>>,
    /// Set by [`RamSegment::with_original_references`]: references are encoded as the retail game's saves do.
    original_refs: bool,
    /// Original-reference mode: the objects a read created, by the id the record gave them, in first-read order.
    ref_objects: RefCell<Vec<(u64, u32, Rc<dyn Serializable>)>>,
}

impl RamSegment {
    pub fn new() -> Rc<RamSegment> {
        let seg = Rc::new_cyclic(|me| RamSegment {
            me: me.clone(),
            records: RefCell::default(),
            objects: RefCell::default(),
            classes: RefCell::default(),
            original_refs: false,
            ref_objects: RefCell::default(),
        });
        framework::concrete_slot::publish_role(&(seg.clone() as Rc<dyn DBSegmentInterface>));
        seg
    }

    /// A segment that encodes a reference to another serialized object the way the retail game's saves do: the
    /// object's 64-bit id, then its 32-bit class id (a null reference is id 0 alone). The object's own body is not
    /// part of the record. A read creates a blank object of the class through its registered factory, once per id; a
    /// write gives an object the id the record it was read from gave it (or its address when it was never read), so a
    /// record read and written back keeps its references byte for byte.
    pub fn with_original_references() -> Rc<RamSegment> {
        let seg = Rc::new_cyclic(|me| RamSegment {
            me: me.clone(),
            records: RefCell::default(),
            objects: RefCell::default(),
            classes: RefCell::default(),
            original_refs: true,
            ref_objects: RefCell::default(),
        });
        framework::concrete_slot::publish_role(&(seg.clone() as Rc<dyn DBSegmentInterface>));
        seg
    }

    /// Original-reference mode: the `(id, class id)` of every distinct object a read created, in the order the
    /// records first referenced them.
    pub fn read_references(&self) -> Vec<(u64, u32)> {
        self.ref_objects.borrow().iter().map(|(id, clsid, _)| (*id, *clsid)).collect()
    }

    /// The factory `ReadSerializable` uses for the objects of `clsid` (the game's COM directory).
    pub fn register_class(&self, clsid: u32, factory: ClassFactory) {
        self.classes.borrow_mut().insert(clsid, factory);
    }

    /// The object id `WriteSerializable` gives `obj` (a new one the first time), and whether it
    /// is new (its body still to be written).
    fn object_id(&self, obj: &Rc<dyn Serializable>) -> (u32, bool) {
        let addr = Rc::as_ptr(obj).cast::<()>();
        let mut objs = self.objects.borrow_mut();
        if let Some(i) = objs.iter().position(|(_, a)| *a == addr) {
            return (i.trunc::<u32>() + 1, false);
        }
        objs.push((obj.get_gzclsid(), addr));
        (objs.len().trunc::<u32>(), true)
    }

    /// The segment as the game passes it (`PersistDBSegment*`).
    pub fn segment(&self) -> Rc<dyn PersistDBSegment> {
        self.me.upgrade().expect("RamSegment alive")
    }

    /// Every record, by key.
    pub fn records(&self) -> BTreeMap<Tgi, Vec<u8>> {
        self.records.borrow().clone()
    }

    /// One record's bytes.
    pub fn record(&self, type_id: u32, group_id: u32, instance_id: u32) -> Option<Vec<u8>> {
        self.records.borrow().get(&(type_id, group_id, instance_id)).cloned()
    }

    /// Replaces (or adds) a record.
    pub fn set_record(&self, type_id: u32, group_id: u32, instance_id: u32, bytes: Vec<u8>) {
        self.records.borrow_mut().insert((type_id, group_id, instance_id), bytes);
    }

    /// Writes `obj` into the record `(t, g, i)` through an output stream of this segment, as the serializer does for each saved object. The record is kept.
    pub fn write(&self, obj: &dyn Serializable, t: u32, g: u32, i: u32) -> bool {
        let s = RamOStream::new(self.me.upgrade(), (t, g, i));
        let r = obj.write(&*s);
        s.close_into();
        r
    }

    /// Reads `obj` from the record `(t, g, i)`. Returns false when there is no such record.
    pub fn read(&self, obj: &dyn Serializable, t: u32, g: u32, i: u32) -> bool {
        let Some(bytes) = self.record(t, g, i) else { return false };
        let s = RamIStream::new(self.me.upgrade(), bytes);
        obj.read(&*s)
    }
}

impl Object for RamSegment {
    framework::interfaces! { RamSegment { dyn DBSegmentInterface, dyn PersistDBSegment, dyn Object } }
}

impl FakeDBSegmentInterface for RamSegment {
    fn as_igz_persist_db_segment(&self) -> Option<Rc<dyn PersistDBSegment>> {
        self.me.upgrade().map(|s| s as Rc<dyn PersistDBSegment>)
    }
    fn open_o_stream(&self, key: &PersistResourceKey, _create: bool) -> Option<Rc<dyn DBSegmentOStreamInterface>> {
        Some(RamOStream::new(self.me.upgrade(), tgi(key)))
    }
    fn close_o_stream(&self, s: Option<&Rc<dyn DBSegmentOStreamInterface>>) -> bool {
        let Some(s) = s else { return false };
        match RamOStream::concrete(s) {
            Some(s) => {
                s.close_into();
                true
            }
            None => false,
        }
    }
    fn open_i_stream(&self, key: &PersistResourceKey) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        let bytes = self.record(key.type_id, key.group_id, key.instance_id)?;
        Some(RamIStream::new(self.me.upgrade(), bytes))
    }
    fn close_i_stream(&self, s: Option<&Rc<dyn DBSegmentIStreamInterface>>) -> bool {
        s.is_some()
    }
}

macro_rules! no_slot {
    ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {
        $(fn $name(&self, $($a: $t),*) -> $r {
            let _ = ($($a,)*);
            unreachable!(concat!("RamSegment: cIGZPersistDBSegment::", stringify!($name), " (the terrain's saves go through cISC4DBSegment)"))
        })*
    };
}

impl PersistDBSegment for RamSegment {
    no_slot! {
        init() -> bool;
        shutdown() -> bool;
        open(a0: bool, a1: bool) -> bool;
        close() -> u32;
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
        test_for_record(a0: &PersistResourceKey) -> u32;
        get_record_size(a0: &PersistResourceKey) -> u32;
        open_record(a0: &PersistResourceKey, a2: u32) -> Option<Rc<dyn PersistDBRecord>>;
        create_new_record(a0: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>>;
        close_record(a0: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        close_record_2(a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        abort_record(a0: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        abort_record_2(a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        delete_record(a0: &PersistResourceKey) -> u32;
        read_record(a0: &PersistResourceKey, a1: *mut c_void, a2: &mut u32) -> u32;
        write_record(a0: &PersistResourceKey, a1: *mut c_void, a2: u32) -> u32;
        init_2(a0: u32, a1: Option<&EngineString>, a2: bool) -> bool;
    }
    fn is_open(&self) -> bool {
        true
    }
}

/// An output stream into one record.
pub struct RamOStream {
    me: Weak<RamOStream>,
    seg: Option<Rc<RamSegment>>,
    key: Tgi,
    buf: RefCell<Vec<u8>>,
    closed: Cell<bool>,
}

framework::concrete_slot!(RamOStream);

impl framework::object::InterfaceId for RamOStream {
    const IID: u32 = 0x7e57_0001;
}
framework::role_slot!(RamOStream);

impl RamOStream {
    fn new(seg: Option<Rc<RamSegment>>, key: Tgi) -> Rc<RamOStream> {
        {
            let rc = Rc::new_cyclic(|me| RamOStream {
                me: me.clone(),
                seg,
                key,
                buf: RefCell::default(),
                closed: Cell::new(false),
            });
            RamOStream::publish_concrete(&rc);
            rc
        }
    }
    fn put(&self, b: &[u8]) -> bool {
        self.buf.borrow_mut().extend_from_slice(b);
        true
    }
    fn close_into(&self) {
        if self.closed.replace(true) {
            return;
        }
        if let Some(seg) = &self.seg {
            seg.records.borrow_mut().insert(self.key, self.buf.borrow().clone());
        }
    }
}

impl Object for RamOStream {
    framework::interfaces! { RamOStream { dyn DBSegmentOStreamInterface, dyn OStream, dyn Object, struct RamOStream } }
}

macro_rules! put_fns {
    () => {
        fn set_sint8(&self, v: i8) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_uint8(&self, v: u8) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_sint16(&self, v: i16) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_uint16(&self, v: u16) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_sint32(&self, v: i32) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_uint32(&self, v: u32) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_sint64(&self, v: i64) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_uint64(&self, v: u64) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_float32(&self, v: f32) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn set_float64(&self, v: f64) -> bool {
            self.put(&v.to_le_bytes())
        }
        fn get_error(&self) -> bool {
            false
        }
    };
}

impl FakeDBSegmentOStreamInterface for RamOStream {
    fn as_ostream(self: Rc<Self>) -> Option<Rc<dyn OStream>> {
        Some(self)
    }
    put_fns!();
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.seg.clone().map(|s| s as Rc<dyn DBSegmentInterface>)
    }
    fn write_gz_serializable(&self, obj: Option<&Rc<dyn Serializable>>) -> bool {
        let seg_original = self.seg.as_ref().is_some_and(|s| s.original_refs);
        if seg_original {
            let Some(obj) = obj else { return self.put(&0u64.to_le_bytes()) };
            let addr = Rc::as_ptr(obj).cast::<()>();
            let seg = self.seg.clone().expect("checked above");
            let id = seg
                .ref_objects
                .borrow()
                .iter()
                .find(|(_, _, o)| Rc::as_ptr(o).cast::<()>() == addr)
                .map_or(addr as u64, |(id, _, _)| *id);
            return self.put(&id.to_le_bytes()) && self.put(&obj.get_gzclsid().to_le_bytes());
        }
        let Some(obj) = obj else { return self.put(&0u32.to_le_bytes()) };
        let seg = self.seg.clone().expect("RamOStream: WriteGZSerializable of an object outside a segment");
        let (id, new) = seg.object_id(obj);
        if new {
            let body = RamOStream::new(Some(seg.clone()), (obj.get_gzclsid(), OBJECT_GROUP, id));
            if !obj.write(&*body) {
                return false;
            }
            body.close_into();
        }
        self.put(&id.to_le_bytes())
    }
}

impl FakeOStream for RamOStream {
    /// The interface lookup (this, DBSegmentOStream) from `&self`: the self handle.
    fn as_db_segment_o_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentOStreamInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn DBSegmentOStreamInterface>)
    }
    put_fns!();
    /// Writes the string as the save segment does: its byte count as a little-endian u32, then the bytes (none for an
    /// empty string).
    fn set_gz_str(&self, value: &EngineString) -> bool {
        let s = value.as_str().as_bytes();
        self.put(&s.len().trunc::<u32>().to_le_bytes()) && self.put(s)
    }
}

/// An input stream over one record's bytes.
pub struct RamIStream {
    me: Weak<RamIStream>,
    seg: Option<Rc<RamSegment>>,
    buf: Vec<u8>,
    pos: Cell<usize>,
    error: Cell<bool>,
}

impl RamIStream {
    fn new(seg: Option<Rc<RamSegment>>, buf: Vec<u8>) -> Rc<RamIStream> {
        Rc::new_cyclic(|me| RamIStream { me: me.clone(), seg, buf, pos: Cell::new(0), error: Cell::new(false) })
    }
    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get();
        match self.buf.get(p..p + N) {
            Some(b) if !self.error.get() => {
                self.pos.set(p + N);
                Some(b.try_into().unwrap())
            }
            _ => {
                self.error.set(true);
                None
            }
        }
    }
}

impl RamIStream {
    /// Reads a reference as the retail game's saves hold it (see [`RamSegment::with_original_references`]).
    fn read_original_reference(&self, out: &mut Option<Rc<dyn Serializable>>) -> bool {
        *out = None;
        let Some(id) = self.take::<8>().map(u64::from_le_bytes) else { return false };
        if id == 0 {
            return true;
        }
        let Some(clsid) = self.take::<4>().map(u32::from_le_bytes) else { return false };
        let seg = self.seg.clone().expect("RamIStream: ReadGZSerializable of an object outside a segment");
        let known = seg.ref_objects.borrow().iter().find(|(i, _, _)| *i == id).map(|(_, _, o)| o.clone());
        let obj = match known {
            Some(o) => o,
            None => {
                let factory = seg.classes.borrow().get(&clsid).copied();
                let factory = factory.unwrap_or_else(|| {
                    unreachable!("RamIStream: no factory for CLSID {clsid:#x} (RamSegment::register_class)")
                });
                let o = factory();
                seg.ref_objects.borrow_mut().push((id, clsid, o.clone()));
                o
            }
        };
        *out = Some(obj);
        true
    }
}

impl Object for RamIStream {
    framework::interfaces! { RamIStream { dyn DBSegmentIStreamInterface, dyn IStream, dyn Object } }
}

macro_rules! get_fns {
    () => {
        fn get_sint8(&self, v: &mut i8) -> bool {
            self.take::<1>().map(|b| *v = i8::from_le_bytes(b)).is_some()
        }
        fn get_uint8(&self, v: &mut u8) -> bool {
            self.take::<1>().map(|b| *v = u8::from_le_bytes(b)).is_some()
        }
        fn get_sint16(&self, v: &mut i16) -> bool {
            self.take::<2>().map(|b| *v = i16::from_le_bytes(b)).is_some()
        }
        fn get_uint16(&self, v: &mut u16) -> bool {
            self.take::<2>().map(|b| *v = u16::from_le_bytes(b)).is_some()
        }
        fn get_sint32(&self, v: &mut i32) -> bool {
            self.take::<4>().map(|b| *v = i32::from_le_bytes(b)).is_some()
        }
        fn get_uint32(&self, v: &mut u32) -> bool {
            self.take::<4>().map(|b| *v = u32::from_le_bytes(b)).is_some()
        }
        fn get_sint64(&self, v: &mut i64) -> bool {
            self.take::<8>().map(|b| *v = i64::from_le_bytes(b)).is_some()
        }
        fn get_uint64(&self, v: &mut u64) -> bool {
            self.take::<8>().map(|b| *v = u64::from_le_bytes(b)).is_some()
        }
        fn get_float32(&self, v: &mut f32) -> bool {
            self.take::<4>().map(|b| *v = f32::from_le_bytes(b)).is_some()
        }
        fn get_float64(&self, v: &mut f64) -> bool {
            self.take::<8>().map(|b| *v = f64::from_le_bytes(b)).is_some()
        }
        fn get_error(&self) -> bool {
            self.error.get()
        }
    };
}

impl FakeDBSegmentIStreamInterface for RamIStream {
    fn as_istream(self: Rc<Self>) -> Option<Rc<dyn IStream>> {
        Some(self)
    }
    get_fns!();
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        self.seg.clone().map(|s| s as Rc<dyn DBSegmentInterface>)
    }
    fn read_gz_serializable(&self, out: &mut Option<Rc<dyn Serializable>>, _add_ref: bool) -> bool {
        if self.seg.as_ref().is_some_and(|s| s.original_refs) {
            return self.read_original_reference(out);
        }
        let mut id = 0u32;
        if !FakeDBSegmentIStreamInterface::get_uint32(self, &mut id) {
            return false;
        }
        *out = None;
        if id == 0 {
            return true;
        }
        let seg = self.seg.clone().expect("RamIStream: ReadGZSerializable of an object outside a segment");
        let clsid = seg.objects.borrow().get(id as usize - 1).map(|(c, _)| *c);
        let Some(clsid) = clsid else { return false };
        let factory = seg.classes.borrow().get(&clsid).copied();
        let factory = factory.unwrap_or_else(|| {
            unreachable!("RamIStream: no factory for CLSID {clsid:#x} (RamSegment::register_class)")
        });
        let Some(bytes) = seg.record(clsid, OBJECT_GROUP, id) else { return false };
        let obj = factory();
        let ok = obj.read(&*RamIStream::new(Some(seg.clone()), bytes));
        *out = Some(obj);
        ok
    }
}

impl FakeIStream for RamIStream {
    /// The interface lookup (this, DBSegmentIStream) from `&self`: the self handle.
    fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn DBSegmentIStreamInterface>)
    }
    get_fns!();
    /// Reads a string as the save segment stores it (and [`RamOStream`]'s `set_gz_str` writes it): clears it, reads
    /// the byte count as a little-endian u32, then that many bytes.
    fn get_gz_str(&self, out_string: &mut EngineString) -> bool {
        *out_string = EngineString::from_str("");
        let Some(len) = self.take::<4>() else { return false };
        let n = u32::from_le_bytes(len);
        let p = self.pos.get();
        let Some(bytes) = self.buf.get(p..p + n as usize) else {
            self.error.set(true);
            return false;
        };
        self.pos.set(p + n as usize);
        *out_string = EngineString::from_str(&String::from_utf8_lossy(bytes));
        true
    }
}

/// An input stream whose `ReadSerializable` returns the next object from a queue built in advance. It reads no bytes and uses no class factory. This lets a read site's the interface lookup be tested on the class's own object without running its Write/Read.
/// Test fake: an empty queue reads a null object.
pub struct ObjectIStream {
    me: Weak<ObjectIStream>,
    objects: RefCell<std::collections::VecDeque<Rc<dyn Serializable>>>,
}

impl ObjectIStream {
    /// The stream that reads `objects`, in order, one per `ReadSerializable`.
    pub fn new(objects: Vec<Rc<dyn Serializable>>) -> Rc<ObjectIStream> {
        Rc::new_cyclic(|me| ObjectIStream { me: me.clone(), objects: RefCell::new(objects.into()) })
    }
}

impl Object for ObjectIStream {
    framework::interfaces! { ObjectIStream { dyn DBSegmentIStreamInterface, dyn IStream, dyn Object } }
}

impl FakeDBSegmentIStreamInterface for ObjectIStream {
    fn as_istream(self: Rc<Self>) -> Option<Rc<dyn IStream>> {
        Some(self)
    }
    fn read_gz_serializable(&self, out: &mut Option<Rc<dyn Serializable>>, _add_ref: bool) -> bool {
        *out = self.objects.borrow_mut().pop_front();
        true
    }
}

impl FakeIStream for ObjectIStream {
    /// The interface lookup (this, DBSegmentIStream) from `&self`: the self handle.
    fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn DBSegmentIStreamInterface>)
    }
}
