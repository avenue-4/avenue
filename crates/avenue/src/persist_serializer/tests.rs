use super::*;
use crate::com::classes_persist::CursorResource;
use std::collections::VecDeque;
use std::rc::Weak;

/// An output stream that records what reaches it: text for SetCharStr/SetStr, `<ty>:<v>`
/// for the numbers, and the bytes of the binary setters (little endian) for the reader.
#[derive(Default)]
struct Out {
    log: RefCell<Vec<String>>,
    bytes: RefCell<Vec<u8>>,
    flushes: Cell<u32>,
}
impl Out {
    fn text(&self) -> String {
        self.log.borrow().iter().map(|e| e.split_once(':').map_or(e.as_str(), |(_, v)| v)).collect()
    }
    fn rec(&self, ty: &str, v: impl std::fmt::Display, b: &[u8]) -> bool {
        self.log.borrow_mut().push(format!("{ty}:{v}"));
        self.bytes.borrow_mut().extend_from_slice(b);
        true
    }
}
impl Object for Out {}
impl OStream for Out {
    fn flush(&self) {
        self.flushes.set(self.flushes.get() + 1);
    }
    fn set_sint8(&self, v: i8) -> bool {
        self.rec("i8", v, &v.to_le_bytes())
    }
    fn set_uint8(&self, v: u8) -> bool {
        self.rec("u8", v, &[v])
    }
    fn set_sint16(&self, v: i16) -> bool {
        self.rec("i16", v, &v.to_le_bytes())
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.rec("u16", v, &v.to_le_bytes())
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.rec("i32", v, &v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.rec("u32", v, &v.to_le_bytes())
    }
    fn set_sint64(&self, v: i64) -> bool {
        self.rec("i64", v, &v.to_le_bytes())
    }
    fn set_uint64(&self, v: u64) -> bool {
        self.rec("u64", v, &v.to_le_bytes())
    }
    fn set_float32(&self, v: f32) -> bool {
        self.rec("f32", v, &v.to_le_bytes())
    }
    fn set_float64(&self, v: f64) -> bool {
        self.rec("f64", v, &v.to_le_bytes())
    }
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let s = value.to_string_lossy().into_owned();
        self.log.borrow_mut().push(format!("s:{s}"));
        1
    }
    fn set_gz_str(&self, v: &EngineString) -> bool {
        let s = v.to_string();
        let mut b = (s.len().trunc::<u32>()).to_le_bytes().to_vec();
        b.extend_from_slice(s.as_bytes());
        self.rec("s", s, &b)
    }
    fn set_gz_serializable(&self, _: &dyn av_iface::gz::Serializable) -> bool {
        false
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.rec("void", value.len(), value)
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _: Option<&Rc<dyn av_iface::gz::VariantInterface>>) {}
    fn get_user_data(&self) -> Option<Rc<dyn av_iface::gz::VariantInterface>> {
        None
    }
}

/// An input stream over little-endian bytes (what [`Out`] collected).
struct In(RefCell<VecDeque<u8>>);
impl In {
    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let mut q = self.0.borrow_mut();
        if q.len() < N {
            return None;
        }
        let mut b = [0; N];
        for x in &mut b {
            *x = q.pop_front().unwrap();
        }
        Some(b)
    }
}
impl Object for In {}
macro_rules! get {
    ($f:ident, $t:ty, $n:literal) => {
        fn $f(&self, v: &mut $t) -> bool {
            self.take::<$n>().map(|b| *v = <$t>::from_le_bytes(b)).is_some()
        }
    };
}
impl IStream for In {
    fn skip(&self, n: u32) -> bool {
        let mut q = self.0.borrow_mut();
        let n = (n as usize).min(q.len());
        q.drain(..n);
        true
    }
    get!(get_sint8, i8, 1);
    get!(get_uint8, u8, 1);
    get!(get_sint16, i16, 2);
    get!(get_uint16, u16, 2);
    get!(get_sint32, i32, 4);
    get!(get_uint32, u32, 4);
    get!(get_sint64, i64, 8);
    get!(get_uint64, u64, 8);
    get!(get_float32, f32, 4);
    get!(get_float64, f64, 8);
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        0
    }
    fn get_gz_str(&self, v: &mut EngineString) -> bool {
        let Some(n) = self.take::<4>() else { return false };
        let n = u32::from_le_bytes(n) as usize;
        let s: Vec<u8> = self.0.borrow_mut().drain(..n).collect();
        *v = EngineString::from(String::from_utf8_lossy(&s).as_ref());
        true
    }
    fn get_gz_serializable(&self, _: &dyn av_iface::gz::Serializable) -> bool {
        false
    }
    fn get_void(&self, out: &mut [u8]) -> bool {
        let b: Vec<u8> = self.0.borrow_mut().drain(..out.len()).collect();
        out.copy_from_slice(&b);
        true
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _: Option<&Rc<dyn av_iface::gz::VariantInterface>>) {}
    fn get_user_data(&self) -> Option<Rc<dyn av_iface::gz::VariantInterface>> {
        None
    }
}

const OBJ_CLSID: u32 = 0x1234_5678;

/// A serializable object: a value, an optional reference, and the resource it lives in
/// (itself for a resource). Write emits `v` and `child`; Read reads them back.
struct Obj {
    name: &'static str,
    value: Cell<u32>,
    child: RefCell<Option<Rc<Obj>>>,
    owner: RefCell<Option<Weak<Obj>>>,
    key: Rc<CursorResource>,
    written: Cell<u32>,
}
impl Obj {
    fn new(name: &'static str, value: u32) -> Rc<Obj> {
        let key = CursorResource::with_cursor(None);
        Rc::new(Obj {
            name,
            value: Cell::new(value),
            child: RefCell::new(None),
            owner: RefCell::new(None),
            key,
            written: Cell::new(0),
        })
    }
    /// A resource: its own owner, with a key.
    fn resource(name: &'static str, value: u32, k: PersistResourceKey) -> Rc<Obj> {
        let o = Obj::new(name, value);
        *o.owner.borrow_mut() = Some(Rc::downgrade(&o));
        o.key.set_key(&k);
        o
    }
    fn owned_by(self: Rc<Self>, r: &Rc<Obj>) -> Rc<Obj> {
        *self.owner.borrow_mut() = Some(Rc::downgrade(r));
        self
    }
}
/// The concrete face of the test object (the reader asks for it by the IID 7).
impl framework::object::InterfaceId for Obj {
    const IID: u32 = 7;
}
framework::role_slot!(Obj);
impl Object for Obj {
    framework::interfaces! { Obj {
        dyn PersistSerializableReferent,
        dyn PersistSerializable2,
        dyn PersistResource2,
        struct Obj,
    } }
}
impl PersistSerializable2 for Obj {
    fn read(&self, r: &dyn PersistReader) {
        self.value.set(r.read_uint32("v"));
        let c = r.read_object_ref("child", 7).and_then(|f| f.role::<Obj>());
        *self.child.borrow_mut() = c;
    }
    fn get_type_info(&self) -> PersistTypeInfo {
        PersistTypeInfo { name: EngineString::from(self.name), clsid: OBJ_CLSID, version: 1 }
    }
    fn write(&self, w: &dyn PersistWriter) {
        self.written.set(self.written.get() + 1);
        w.write_uint32("v", self.value.get());
        let c = self.child.borrow().clone().map(|c| c as Rc<dyn PersistSerializableReferent>);
        w.write_object_ref("child", c.as_ref());
    }
}
impl PersistSerializableReferent for Obj {
    fn resource(&self) -> Option<Rc<dyn PersistResource2>> {
        self.owner.borrow().as_ref()?.upgrade().map(|o| o as Rc<dyn PersistResource2>)
    }
}
impl PersistResource2 for Obj {
    fn persist_resource(&self) -> Rc<dyn PersistResourceInterface> {
        self.key.clone()
    }
    fn on_dependent_written(&self) {
        self.written.set(self.written.get() + 100);
    }
    fn object_id(&self, _: &Rc<dyn PersistSerializableReferent>) -> i32 {
        9
    }
    fn persist_resource_const(&self) -> Rc<dyn PersistResourceInterface> {
        self.key.clone()
    }
}

/// COM and the RM for the tests: the surveyor, [`Obj`] for `OBJ_CLSID` (each `CreateInstance`
/// logged), and the port's real resource manager (or none).
struct Env {
    calls: RefCell<Vec<String>>,
    no_rm: bool,
}
impl SerializerEnv for Env {
    fn create_surveyor(&self) -> Option<Rc<dyn PersistSurveyorWriterInterface>> {
        Some(PersistSurveyorWriter::new())
    }
    fn create_instance(&self, clsid: u32, iid: u32) -> Option<framework::DynObj> {
        self.calls.borrow_mut().push(format!("create {clsid:x} {iid:x}"));
        (clsid == OBJ_CLSID).then(|| Obj::new("made", 0)).and_then(|o| o.clone().by_id(iid))
    }
    fn resource_manager(&self) -> Option<Rc<dyn PersistResourceManagerInterface>> {
        if self.no_rm {
            return None;
        }
        Some(persist::PersistResourceManagerImpl::new())
    }
}
fn env() -> Rc<Env> {
    Rc::new(Env { calls: RefCell::new(Vec::new()), no_rm: false })
}

fn key(t: u32, g: u32, i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: t, group_id: g, instance_id: i }
}
fn r2(o: &Rc<Obj>) -> Rc<dyn PersistResource2> {
    o.clone()
}
fn rf(o: &Rc<Obj>) -> Rc<dyn PersistSerializableReferent> {
    o.clone()
}

/// root -> a (in root) -> d (in another resource `dep`); a also points back at root.
fn graph() -> (Rc<Obj>, Rc<Obj>, Rc<Obj>, Rc<Obj>) {
    let root = Obj::resource("Root", 1, key(0x10, 0x20, 0x30));
    let dep = Obj::resource("Dep", 5, key(0x11, 0x21, 0x31));
    let a = Obj::new("A", 2).owned_by(&root);
    let d = Obj::new("D", 3).owned_by(&dep);
    *root.child.borrow_mut() = Some(a.clone());
    *a.child.borrow_mut() = Some(d.clone());
    (root, dep, a, d)
}

#[test]
fn surveyor_collects_objects_and_dependents() {
    let (root, dep, a, d) = graph();
    let s = PersistSurveyorWriter::new();
    let os: Rc<dyn OStream> = Rc::new(Out::default());
    s.write_root(Some(&r2(&root)), Some(&os));
    assert_eq!(s.num_object_refs(), 2, "root and a");
    assert_eq!(s.index_of_object_ref(Some(&rf(&root))), 0);
    assert_eq!(s.index_of_object_ref(Some(&rf(&a))), 1);
    assert_eq!(s.index_of_object_ref(Some(&rf(&d))), -1, "d lives in dep");
    assert_eq!(s.num_dependent_resources(), 1);
    assert_eq!(s.index_of_dependent_resource(Some(&r2(&dep))), 0);
    assert_eq!(s.index_of_dependent_resource(None), -1);
    assert_eq!(addr(s.resource().as_ref()), addr(Some(&r2(&root))));
    assert_eq!(addr(s.dependent_resource(0).as_ref()), addr(Some(&r2(&dep))));
    assert!(s.object_ref(5).is_none());
    assert_eq!((root.written.get(), a.written.get(), d.written.get()), (1, 1, 0));
    // The stream is the one given; without one, the null stream.
    assert!(Rc::ptr_eq(&s.output_stream().unwrap(), &os));
    // Adding twice keeps one entry.
    s.add_object_ref(Some(&rf(&a)));
    s.add_dep_resource(Some(&r2(&dep)));
    assert_eq!((s.num_object_refs(), s.num_dependent_resources()), (2, 1));
    // A null dependent is an entry too.
    s.add_dep_resource(None);
    assert_eq!(s.num_dependent_resources(), 2);
    s.clear();
    assert_eq!((s.num_object_refs(), s.num_dependent_resources()), (0, 0));
    assert!(s.resource().is_none());
    let s2 = PersistSurveyorWriter::new();
    let null = s2.output_stream().unwrap();
    assert!(null.set_uint32(1) && !null.get_error());
    // The scalar slots do nothing; WriteObject runs the object's Write.
    s2.write_uint32("x", 1);
    s2.write_object("o", Some(&(a.clone() as Rc<dyn PersistSerializable2>)));
    assert_eq!(a.written.get(), 2);
    s2.write_object("o", None);
    assert!(s.clone().by_id(IID_IGZ_PERSIST_SURVEYOR_WRITER).is_some());
    assert!(s.clone().by_id(IID_IGZ_PERSIST_WRITER).unwrap().role::<dyn PersistWriter>().is_some());
}

#[test]
fn binary_writer_layout() {
    let (root, dep, _a, _d) = graph();
    let w = PersistBinaryWriter::with_env(env());
    let out = Rc::new(Out::default());
    let os: Rc<dyn OStream> = out.clone();
    w.write_root(Some(&r2(&root)), Some(&os));
    let log = out.log.borrow().clone();
    let want: Vec<String> = [
        // dependents: 1, key group/instance/type
        "u32:1",
        "u32:33",
        "u32:49",
        "u32:17",
        // objects: 2 and their class IDs
        "u32:2",
        "u32:305419896",
        "u32:305419896",
        // root: v, child ref (present, same resource, index 1)
        "u32:1",
        "u8:1",
        "u8:0",
        "u32:1",
        // a: v, child ref to d (present, other resource, dep index 0)
        "u32:2",
        "u8:1",
        "u8:1",
        "u32:0",
    ]
    .iter()
    .map(std::string::ToString::to_string)
    .collect();
    assert_eq!(log, want);
    assert_eq!(out.flushes.get(), 1);
    assert_eq!(dep.written.get(), 100, "the dependent's +0x48 after the write");
    assert!(w.surveyors.0.borrow().is_empty(), "the surveyor is popped");
}

#[test]
fn binary_writer_scalars_and_objects() {
    let (root, ..) = graph();
    let w = PersistBinaryWriter::with_env(env());
    let out = Rc::new(Out::default());
    struct All(
        #[allow(dead_code, reason = "drive the slots inside a WriteRoot through an object that writes everything")]
        Weak<All>,
    );
    impl Object for All {}
    impl PersistSerializable2 for All {
        fn read(&self, _: &dyn PersistReader) {}
        fn get_type_info(&self) -> PersistTypeInfo {
            PersistTypeInfo { name: EngineString::from("All"), clsid: 0x77, version: 3 }
        }
        fn write(&self, w: &dyn PersistWriter) {
            w.write_bool("b", true);
            w.write_sint8("a", -1);
            w.write_sint16("c", -2);
            w.write_uint16("d", 3);
            w.write_sint32("e", -4);
            w.write_float32("f", 1.5);
            w.write_float64("g", 2.5);
            w.write_bool_array("h", &[true, false]);
            w.write_uint8_array("i", &[7, 8]);
            w.write_uint32_array("j", &[9]);
            w.write_string("k", &EngineString::from("hi"));
            w.write_cstr("l", "yo");
            w.write_type_info(&self.get_type_info());
            w.write_object("m", None);
            w.write_object_ref("n", None);
            w.write_object_ref_unknown("o", None);
        }
    }
    impl PersistSerializableReferent for All {
        fn resource(&self) -> Option<Rc<dyn PersistResource2>> {
            None
        }
    }
    let all = Rc::new_cyclic(|me| All(me.clone()));
    let os: Rc<dyn OStream> = out.clone();
    let sv = PersistSurveyorWriter::new();
    w.surveyors.push(sv.clone());
    sv.write_root(Some(&r2(&root)), Some(&os));
    out.log.borrow_mut().clear();
    w.write_object("x", Some(&(all.clone() as Rc<dyn PersistSerializable2>)));
    let log = out.log.borrow().clone();
    assert_eq!(
        log,
        [
            "u32:119", "u8:1", "i8:-1", "i16:-2", "u16:3", "i32:-4", "f32:1.5", "f64:2.5", "u8:1", "u8:0", "void:2",
            "u32:9", "s:hi", "s:yo", "s:All", "u32:119", "u32:3", "u32:0", "u8:0", "u8:0"
        ]
    );
    assert!(Rc::ptr_eq(&w.output_stream().unwrap(), &os));
    assert!(w.clone().by_id(IID_IGZ_PERSIST_WRITER).is_some());
    assert!(w.clone().by_id(IID_IGZ_PERSIST_READER).is_none());
}

#[test]
fn binary_round_trip_through_the_reader() {
    let (root, dep, _a, _d) = graph();
    let e = env();
    let w = PersistBinaryWriter::with_env(e.clone());
    let out = Rc::new(Out::default());
    let os: Rc<dyn OStream> = out.clone();
    w.write_root(Some(&r2(&root)), Some(&os));
    let bytes = out.bytes.borrow().clone();
    // Read into a fresh root of the same key. The dependent is not in the RM: null.
    let root2 = Obj::resource("Root", 0, key(0x10, 0x20, 0x30));
    let r = PersistBinaryReader::with_env(e.clone());
    let is: Rc<dyn IStream> = Rc::new(In(RefCell::new(bytes.into())));
    r.read_root(Some(&r2(&root2)), Some(&is));
    assert_eq!(root2.value.get(), 1);
    let a2 = root2.child.borrow().clone().expect("object 1 made by GZCOM");
    assert_eq!(a2.value.get(), 2);
    assert!(a2.child.borrow().is_none(), "the dependent resource did not load");
    assert_eq!(*e.calls.borrow(), vec![format!("create {OBJ_CLSID:x} {IID_IGZ_PERSIST_SERIALIZABLE_REFERENT:x}")]);
    assert!(r.infos.borrow().is_empty(), "the info is popped");
    assert!(r.input_stream().is_none());
    let _ = dep;
}

#[test]
fn reader_slots() {
    let e = Rc::new(Env { calls: RefCell::new(Vec::new()), no_rm: true });
    let r = PersistBinaryReader::with_env(e.clone());
    let mut b = Vec::new();
    b.extend_from_slice(&0u32.to_le_bytes()); // no dependents
    b.extend_from_slice(&1u32.to_le_bytes()); // one object: the root
    b.extend_from_slice(&OBJ_CLSID.to_le_bytes());
    // The root's Read: v, then a reference to itself (object 0).
    b.extend_from_slice(&42u32.to_le_bytes());
    b.extend_from_slice(&[1, 0]);
    b.extend_from_slice(&0u32.to_le_bytes());
    let root = Obj::resource("R", 0, key(1, 2, 3));
    let is: Rc<dyn IStream> = Rc::new(In(RefCell::new(b.into())));
    r.read_root(Some(&r2(&root)), Some(&is));
    assert_eq!(root.value.get(), 42);
    assert_eq!(addr(root.child.borrow().as_ref()), addr(Some(&root)), "object 0 is the root");
    assert!(e.calls.borrow().is_empty(), "no object to make");
    // Without a root nothing is read.
    r.read_root(None, Some(&is));
    // The scalar and array slots inside a pushed info.
    let mut b = vec![1u8, 0xff, 7];
    b.extend_from_slice(&(-2i16).to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&(-4i32).to_le_bytes());
    b.extend_from_slice(&1.5f32.to_le_bytes());
    b.extend_from_slice(&2.5f64.to_le_bytes());
    b.extend_from_slice(&[1, 0, 2]); // bool array of 3
    b.extend_from_slice(&[9, 8]); // u8 array
    b.extend_from_slice(&[0xaa]); // skipped
    b.extend_from_slice(&2u32.to_le_bytes());
    b.extend_from_slice(b"Ty");
    b.extend_from_slice(&5u32.to_le_bytes());
    b.extend_from_slice(&6u32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // ReadObject null
    b.extend_from_slice(&[0]); // ReadObjectRef null
    b.extend_from_slice(&[1, 1]); // ReadObjectRef dep 99: past the end
    b.extend_from_slice(&99u32.to_le_bytes());
    let is: Rc<dyn IStream> = Rc::new(In(RefCell::new(b.into())));
    r.infos.borrow_mut().push(ResourceInfo { deps: Vec::new(), objects: Vec::new(), stream: Some(is) });
    assert!(r.read_bool("b"));
    assert_eq!(r.read_sint8("a"), -1);
    assert_eq!(r.read_uint8("c"), 7);
    assert_eq!(r.read_sint16("d"), -2);
    assert_eq!(r.read_uint16("e"), 3);
    assert_eq!(r.read_sint32("f"), -4);
    assert_eq!(r.read_float32("g"), 1.5);
    assert_eq!(r.read_float64("h"), 2.5);
    let mut bools = [false; 3];
    r.read_bool_array("i", &mut bools);
    assert_eq!(bools, [true, false, true]);
    let mut u8s = [0u8; 2];
    r.read_uint8_array("j", &mut u8s);
    assert_eq!(u8s, [9, 8]);
    assert!(r.skip_bytes("k", 1));
    let ti = r.read_type_info();
    assert_eq!((ti.name.to_string(), ti.clsid, ti.version), ("Ty".to_string(), 5, 6));
    assert!(r.read_object("l", 7).is_none());
    assert!(r.read_object_ref("m", 7).is_none());
    assert!(r.read_object_ref("n", 7).is_none());
    assert!(r.clone().by_id(IID_IGZ_PERSIST_READER).is_some());
}

#[test]
fn ascii_writer_text() {
    let (root, dep, _a, _d) = graph();
    let w = PersistASCIIWriter::with_env(env());
    let out = Rc::new(Out::default());
    let os: Rc<dyn OStream> = out.clone();
    w.write_root(Some(&r2(&root)), Some(&os));
    let want = concat!(
        "Resource Root G:0x00000020 I:0x00000030 T:0x00000010\n",
        "   Dep. Resource #0 Dep G:0x00000021 I:0x00000031 T:0x00000011\n",
        "   Object #0 Root\n",
        "   Object #1 A\n",
        "\n",
        "   Object #0 Root\n   {\n",
        "      Uint32 v = 1\n",
        "      cIGZPersistSerializableReferent* child = Object #1 A GZCLSID: 0x12345678\n",
        "   }\n\n",
        "   Object #1 A\n   {\n",
        "      Uint32 v = 2\n",
        "      cIGZPersistSerializableReferent* child = Object ID 9 D in dep. resource #0 G:0x00000021 I:0x00000031 T:0x00000011\n",
        "   }\n\n",
        "\n",
    );
    assert_eq!(out.text(), want);
    assert_eq!(out.flushes.get(), 1);
    assert_eq!(dep.written.get(), 100);
    // The other slots, inside a pushed surveyor.
    let sv = PersistSurveyorWriter::new();
    sv.write_root(Some(&r2(&root)), Some(&os));
    w.surveyors.push(sv);
    out.log.borrow_mut().clear();
    w.write_bool("b", false);
    w.write_sint8("c", -3);
    w.write_float32_array("f", &[1.5, 2.0]);
    w.write_bool_array("t", &[true]);
    w.write_string("s", &EngineString::from("x"));
    w.write_cstr("z", "y");
    w.write_object("o", None);
    w.write_object_ref("r", None);
    w.write_type_info(&PersistTypeInfo { name: EngineString::from("T"), clsid: 0xab, version: 2 });
    w.write_object("o", Some(&(root.clone() as Rc<dyn PersistSerializable2>)));
    let want = concat!(
        "      bool b = false\n",
        "      Sint8 c = -3\n",
        "      Float32 f[2] = 1.5, 2, \n",
        "      bool t[1] = true, \n",
        "      RZString s = x\n",
        "      RZChar* z = y\n",
        "      Object GZCLSID: 0x00000000\n",
        "      cIGZPersistSerializableReferent* r = 0\n",
        "      TypeName: T GZCLSID: 0x000000ab Version: 2\n",
        "      Object GZCLSID: 0x12345678\n      {\n",
        "      Uint32 v = 1\n",
        "      cIGZPersistSerializableReferent* child = Object #1 A GZCLSID: 0x12345678\n",
        "      }\n\n",
    );
    assert_eq!(out.text(), want);
}

#[test]
fn director_classes() {
    for (clsid, iid) in [
        (CLSID_GZ_PERSIST_SURVEYOR_WRITER, IID_IGZ_PERSIST_SURVEYOR_WRITER),
        (CLSID_GZ_PERSIST_BINARY_READER, IID_IGZ_PERSIST_READER),
        (CLSID_GZ_PERSIST_BINARY_WRITER, IID_IGZ_PERSIST_WRITER),
        (CLSID_GZ_PERSIST_ASCII_WRITER, IID_IGZ_PERSIST_WRITER),
    ] {
        let obj: Rc<dyn Object> = match clsid {
            CLSID_GZ_PERSIST_SURVEYOR_WRITER => PersistSurveyorWriter::new(),
            CLSID_GZ_PERSIST_BINARY_READER => PersistBinaryReader::new(),
            CLSID_GZ_PERSIST_BINARY_WRITER => PersistBinaryWriter::new(),
            _ => PersistASCIIWriter::new(),
        };
        assert!(obj.clone().by_id(iid).is_some(), "{clsid:x}");
    }
    // Without COM the writers write nothing.
    let w = PersistBinaryWriter::new();
    let out = Rc::new(Out::default());
    let os: Rc<dyn OStream> = out.clone();
    w.write_root(None, Some(&os));
    assert!(out.log.borrow().is_empty());
}
