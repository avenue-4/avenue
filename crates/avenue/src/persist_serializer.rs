//! The `Persist` object serializers: the surveyor writer ([`PersistSurveyorWriter`], CLSID 0xbb194c78), the binary reader (CLSID 0x5b101e6b), the binary writer (CLSID 0xbb100367) and the ASCII writer (CLSID 0x3b0ab2b4). Each is created through COM by the resource-manager COM director.
//! They write an object graph rooted at an `PersistResource2`. The surveyor walks the graph: the objects the root reaches through `write_object_ref`, and the other resources those objects live in. The binary or ASCII writer then emits the dependent resources' keys, the objects' class IDs and each object's own write. The reader rebuilds the graph: dependent resources come from the resource manager, objects are created through COM by class ID, and each object then reads itself.
//! Nothing in this port implements `PersistResource2`, `PersistSerializableReferent` or `PersistSerializable2`, so their methods are named after what these serializers call on them:
//! - `PersistSerializable2`: `read`, `get_type_info` (returns a type info by value) and `write`.
//! - `PersistSerializableReferent`: the resource it lives in.
//! - `PersistResource2`: its `PersistResourceInterface` (used to get keys), an object ID lookup, and a hook called on every dependent once the root is written.
//!   Differences in this port:
//! - `char const*` name arguments are `&str`. Array overloads take a slice, whose length is the count. Write methods return nothing, since no caller reads the stream setter's result.
//! - Object identity is the `Rc`'s data address.
//! - Where a null pointer would be dereferenced (no root, no surveyor class, no resource manager, a class COM does not make, or an index past a vector), this port stops or returns null instead. Each place says so.
//! - COM and resource-manager calls go through [`SerializerEnv`] ([`GzEnv`] is the game's), so the classes can be driven without a framework.

use framework::object::RoleLookup as _;

use av_iface::prelude::ctx;
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::rc::Rc;

use av_iface::gz::{IStream, OStream};
use framework::DynObj;
use framework::Object;
use framework::cast::*;
use framework::string::EngineString;
use persist::iface::{PersistResourceInterface, PersistResourceKey, PersistResourceManagerInterface};

/// IID of the `PersistWriter` interface, which the surveyor writer answers to.
pub const IID_IGZ_PERSIST_WRITER: u32 = 0x1b0a_ab0e;
/// IID of the `PersistSurveyorWriterInterface` interface.
pub const IID_IGZ_PERSIST_SURVEYOR_WRITER: u32 = 0x9b19_4c66;
/// IID of the `PersistReader` interface, which the binary reader answers to.
pub const IID_IGZ_PERSIST_READER: u32 = 0xfb0c_4344;
/// IID requested when the reader creates an object from its class ID, i.e. `PersistSerializable2`.
pub const IID_IGZ_PERSIST_SERIALIZABLE2: u32 = 0x5b0a_aa74;
/// IID of `PersistSerializableReferent`. It is queried when writing an object reference from an unknown object, and requested when the reader creates the root.
pub const IID_IGZ_PERSIST_SERIALIZABLE_REFERENT: u32 = 0xbb11_a53e;
/// PersistResource2: `ReadRoot`'s `GetResource` iid for the dependent resources.
pub const IID_IGZ_PERSIST_RESOURCE2: u32 = 0x9b11_bf70;
/// CLSIDs of the COM classes registered by the resource-manager COM director.
pub const CLSID_GZ_PERSIST_SURVEYOR_WRITER: u32 = 0xbb19_4c78;
pub const CLSID_GZ_PERSIST_BINARY_READER: u32 = 0x5b10_1e6b;
pub const CLSID_GZ_PERSIST_BINARY_WRITER: u32 = 0xbb10_0367;
pub const CLSID_GZ_PERSIST_ASCII_WRITER: u32 = 0x3b0a_b2b4;

framework::interface_id!(
    dyn PersistWriter = IID_IGZ_PERSIST_WRITER;
    dyn PersistSurveyorWriterInterface = IID_IGZ_PERSIST_SURVEYOR_WRITER;
    dyn PersistReader = IID_IGZ_PERSIST_READER;
    dyn PersistSerializable2 = IID_IGZ_PERSIST_SERIALIZABLE2;
    dyn PersistSerializableReferent = IID_IGZ_PERSIST_SERIALIZABLE_REFERENT;
    dyn PersistResource2 = IID_IGZ_PERSIST_RESOURCE2;
);

/// Type info record: the type name (a ref-counted string), the COM class ID, and the version.
#[derive(Default)]
pub struct PersistTypeInfo {
    pub name: EngineString,
    pub clsid: u32,
    pub version: u32,
}

/// PersistSerializable2 (see the module doc for the slots).
pub trait PersistSerializable2: Object {
    fn read(&self, reader: &dyn PersistReader);
    fn get_type_info(&self) -> PersistTypeInfo;
    fn write(&self, writer: &dyn PersistWriter);
}

/// PersistSerializableReferent: a serializable object other objects point to.
pub trait PersistSerializableReferent: PersistSerializable2 {
    /// The resource the object lives in.
    fn resource(&self) -> Option<Rc<dyn PersistResource2>>;
}

/// PersistResource2: a resource whose content is an object graph.
pub trait PersistResource2: PersistSerializableReferent {
    /// The resource as a persist resource, used as the key when the root is read and when resources
    /// are registered.
    fn persist_resource(&self) -> Rc<dyn PersistResourceInterface>;
    /// Called on every dependent resource after the root was written.
    fn on_dependent_written(&self);
    /// The ID of one of this resource's objects, as used in the ASCII writer's object references.
    fn object_id(&self, obj: &Rc<dyn PersistSerializableReferent>) -> i32;
    /// The resource as a persist resource (the writers' keys).
    fn persist_resource_const(&self) -> Rc<dyn PersistResourceInterface>;
}

/// PersistWriter: slots 3..28 of the writers' vtables (tools/sc4skel.py
/// PersistBinaryWriter).
pub trait PersistWriter: Object {
    /// slot 3 WriteRoot(PersistResource2 const*, OStream*)
    fn write_root(&self, root: Option<&Rc<dyn PersistResource2>>, os: Option<&Rc<dyn OStream>>);
    /// slot 4 `WriteBool`
    fn write_bool(&self, name: &str, v: bool);
    /// slot 5 `WriteSint8`
    fn write_sint8(&self, name: &str, v: i8);
    /// slot 6 `WriteUint8`
    fn write_uint8(&self, name: &str, v: u8);
    /// slot 7 `WriteSint16`
    fn write_sint16(&self, name: &str, v: i16);
    /// slot 8 `WriteUint16`
    fn write_uint16(&self, name: &str, v: u16);
    /// slot 9 `WriteSint32`
    fn write_sint32(&self, name: &str, v: i32);
    /// slot 10 `WriteUint32`
    fn write_uint32(&self, name: &str, v: u32);
    /// slot 11 `WriteFloat32`
    fn write_float32(&self, name: &str, v: f32);
    /// slot 12 `WriteFloat64`
    fn write_float64(&self, name: &str, v: f64);
    /// slot 13 `WriteBoolArray`
    fn write_bool_array(&self, name: &str, v: &[bool]);
    /// slot 14 `WriteSint8Array`
    fn write_sint8_array(&self, name: &str, v: &[i8]);
    /// slot 15 `WriteUint8Array`
    fn write_uint8_array(&self, name: &str, v: &[u8]);
    /// slot 16 `WriteSint16Array`
    fn write_sint16_array(&self, name: &str, v: &[i16]);
    /// slot 17 `WriteUint16Array`
    fn write_uint16_array(&self, name: &str, v: &[u16]);
    /// slot 18 `WriteSint32Array`
    fn write_sint32_array(&self, name: &str, v: &[i32]);
    /// slot 19 `WriteUint32Array`
    fn write_uint32_array(&self, name: &str, v: &[u32]);
    /// slot 20 `WriteFloat32Array`
    fn write_float32_array(&self, name: &str, v: &[f32]);
    /// slot 21 `WriteFloat64Array`
    fn write_float64_array(&self, name: &str, v: &[f64]);
    /// slot 22 WriteString(char const*, StringInterface const*)
    fn write_string(&self, name: &str, v: &EngineString);
    /// slot 23 WriteString(char const*, char const*)
    fn write_cstr(&self, name: &str, v: &str);
    /// slot 24 WriteObject(char const*, PersistSerializable2 const*)
    fn write_object(&self, name: &str, obj: Option<&Rc<dyn PersistSerializable2>>);
    /// slot 25 WriteObjectRef(char const*, PersistSerializableReferent const*)
    fn write_object_ref(&self, name: &str, obj: Option<&Rc<dyn PersistSerializableReferent>>);
    /// Writes an object reference from an unknown-typed object. It queries the object for its referent interface (null if it has none), then forwards to the referent-taking write. The three writers share this body.
    fn write_object_ref_unknown(&self, name: &str, obj: Option<&Rc<dyn Object>>) {
        let r = obj.and_then(framework::object::role::<dyn PersistSerializableReferent, _>);
        self.write_object_ref(name, r.as_ref());
    }
    /// slot 27 WriteTypeInfo(PersistTypeInfo const&)
    fn write_type_info(&self, ti: &PersistTypeInfo);
    /// slot 28 `OutputStream()`
    fn output_stream(&self) -> Option<Rc<dyn OStream>>;
}

/// Methods the surveyor writer adds on top of the writer interface.
pub trait PersistSurveyorWriterInterface: PersistWriter {
    /// slot 29 `Clear()`
    fn clear(&self);
    /// slot 30 `Resource()` const
    fn resource(&self) -> Option<Rc<dyn PersistResource2>>;
    /// slot 31 `NumObjectRefs()` const
    fn num_object_refs(&self) -> u32;
    /// slot 32 ObjectRef(int) const
    fn object_ref(&self, i: i32) -> Option<Rc<dyn PersistSerializableReferent>>;
    /// slot 33 IndexOfObjectRef(PersistSerializableReferent const*) const
    fn index_of_object_ref(&self, obj: Option<&Rc<dyn PersistSerializableReferent>>) -> i32;
    /// slot 34 `NumDependentResources()` const
    fn num_dependent_resources(&self) -> u32;
    /// slot 35 DependentResource(int) const
    fn dependent_resource(&self, i: i32) -> Option<Rc<dyn PersistResource2>>;
    /// slot 36 IndexOfDependentResource(PersistResource2 const*) const
    fn index_of_dependent_resource(&self, res: Option<&Rc<dyn PersistResource2>>) -> i32;
}

/// The reader interface, as a trait extending `Object`.
pub trait PersistReader: Object {
    /// slot 3 ReadRoot(PersistResource2*, IStream*)
    fn read_root(&self, root: Option<&Rc<dyn PersistResource2>>, is: Option<&Rc<dyn IStream>>);
    /// slot 4 `ReadBool`
    fn read_bool(&self, name: &str) -> bool;
    /// slot 5 `ReadSint8`
    fn read_sint8(&self, name: &str) -> i8;
    /// slot 6 `ReadUint8`
    fn read_uint8(&self, name: &str) -> u8;
    /// slot 7 `ReadSint16`
    fn read_sint16(&self, name: &str) -> i16;
    /// slot 8 `ReadUint16`
    fn read_uint16(&self, name: &str) -> u16;
    /// slot 9 `ReadSint32`
    fn read_sint32(&self, name: &str) -> i32;
    /// slot 10 `ReadUint32`
    fn read_uint32(&self, name: &str) -> u32;
    /// slot 11 `ReadFloat32`
    fn read_float32(&self, name: &str) -> f32;
    /// slot 12 `ReadFloat64`
    fn read_float64(&self, name: &str) -> f64;
    /// slot 13 `ReadBoolArray`
    fn read_bool_array(&self, name: &str, v: &mut [bool]);
    /// slot 14 `ReadSint8Array`
    fn read_sint8_array(&self, name: &str, v: &mut [i8]);
    /// slot 15 `ReadUint8Array`
    fn read_uint8_array(&self, name: &str, v: &mut [u8]);
    /// slot 16 `ReadSint16Array`
    fn read_sint16_array(&self, name: &str, v: &mut [i16]);
    /// slot 17 `ReadUint16Array`
    fn read_uint16_array(&self, name: &str, v: &mut [u16]);
    /// slot 18 `ReadSint32Array`
    fn read_sint32_array(&self, name: &str, v: &mut [i32]);
    /// slot 19 `ReadUint32Array`
    fn read_uint32_array(&self, name: &str, v: &mut [u32]);
    /// slot 20 `ReadFloat32Array`
    fn read_float32_array(&self, name: &str, v: &mut [f32]);
    /// slot 21 `ReadFloat64Array`
    fn read_float64_array(&self, name: &str, v: &mut [f64]);
    /// slot 22 ReadString(char const*, StringInterface*)
    fn read_string(&self, name: &str, v: &mut EngineString) -> bool;
    /// slot 23 SkipBytes(char const*, unsigned int)
    fn skip_bytes(&self, name: &str, n: u32) -> bool;
    /// slot 24 ReadObject(char const*, unsigned int, void**)
    fn read_object(&self, name: &str, iid: u32) -> Option<DynObj>;
    /// slot 25 ReadObjectRef(char const*, unsigned int, void**)
    fn read_object_ref(&self, name: &str, iid: u32) -> Option<DynObj>;
    /// slot 26 `ReadTypeInfo()`
    fn read_type_info(&self) -> PersistTypeInfo;
    /// slot 27 `InputStream()`
    fn input_stream(&self) -> Option<Rc<dyn IStream>>;
}

/// What the serializers ask of COM and the framework.
pub trait SerializerEnv {
    /// `COM()->CreateInstance(0xbb194c78, 0x9b194c66)`: a PersistSurveyorWriter.
    fn create_surveyor(&self) -> Option<Rc<dyn PersistSurveyorWriterInterface>>;
    /// `COM()->CreateInstance(clsid, iid)`: the face `query_face(iid)` gives.
    fn create_instance(&self, clsid: u32, iid: u32) -> Option<DynObj>;
    /// `GetFramework()->GetSystemService(0x056b906e, 0x656b8efc)`: the resource manager.
    fn resource_manager(&self) -> Option<Rc<dyn PersistResourceManagerInterface>>;
}

/// The game's [`SerializerEnv`]: av_base's COM and the app's resource manager.
pub struct GzEnv;

impl SerializerEnv for GzEnv {
    fn create_surveyor(&self) -> Option<Rc<dyn PersistSurveyorWriterInterface>> {
        ctx().create_any::<dyn PersistSurveyorWriterInterface>(
            CLSID_GZ_PERSIST_SURVEYOR_WRITER,
            IID_IGZ_PERSIST_SURVEYOR_WRITER,
        )
    }
    fn create_instance(&self, clsid: u32, iid: u32) -> Option<DynObj> {
        let fw = ctx().try_fw()?;
        fw.com_ref().get_class_object_rc(clsid, iid)?.by_id(iid)
    }
    fn resource_manager(&self) -> Option<Rc<dyn PersistResourceManagerInterface>> {
        crate::app::sl_statics::real_rm().map(|r| r as Rc<dyn PersistResourceManagerInterface>)
    }
}

/// The data address of an `Rc` (the original's `T const*` map keys), 0 for null.
fn addr<T: ?Sized>(r: Option<&Rc<T>>) -> usize {
    r.map_or(0, |r| Rc::as_ptr(r).cast::<()>() as usize)
}

/// Sets the stream's value to a string literal, via the stream's char-string setter.
fn put(os: &dyn OStream, s: &str) {
    let c = CString::new(s).expect("no NUL in the serializer's text");
    os.set_rz_char_str(&c);
}

/// `sprintf(buf, "0x%08x", v)` of the ASCII writer.
fn hex8(v: u32) -> String {
    format!("0x{v:08x}")
}

thread_local! {
    /// A single shared null stream, returned when no output stream is set.
    static NULL_STREAM: Rc<NullOStream> = Rc::new(NullOStream);
}

/// A discarding stream. Every setter ends in `set_void`, which returns 1. Flush does nothing, and `get_error` is always 0.
pub struct NullOStream;

impl Object for NullOStream {
    // `query_interface` answers the stream's IID and the IID `1`.
    framework::interfaces! { NullOStream {
        dyn OStream,
        dyn Object,
    } }
}

impl OStream for NullOStream {
    fn flush(&self) {}
    fn set_sint8(&self, _: i8) -> bool {
        true
    }
    fn set_uint8(&self, _: u8) -> bool {
        true
    }
    fn set_sint16(&self, _: i16) -> bool {
        true
    }
    fn set_uint16(&self, _: u16) -> bool {
        true
    }
    fn set_sint32(&self, _: i32) -> bool {
        true
    }
    fn set_uint32(&self, _: u32) -> bool {
        true
    }
    fn set_sint64(&self, _: i64) -> bool {
        true
    }
    fn set_uint64(&self, _: u64) -> bool {
        true
    }
    fn set_float32(&self, _: f32) -> bool {
        true
    }
    fn set_float64(&self, _: f64) -> bool {
        true
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        1
    }
    fn set_gz_str(&self, _: &EngineString) -> bool {
        true
    }
    fn set_gz_serializable(&self, _: &dyn av_iface::gz::Serializable) -> bool {
        true
    }
    fn set_void(&self, _: &[u8]) -> bool {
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

/// The Object of the four classes: a count (AddRef/Release), the last Rc frees.
macro_rules! com_unknown {
    ($t:ty, [$($face:path),*]) => {
        impl Object for $t {
            framework::interfaces! { $t {
                $(dyn $face,)*
                dyn Object,
            } }
        }
    };
}

// ---------------------------------------------------------------------------------------------
// PersistSurveyorWriter
// ---------------------------------------------------------------------------------------------

/// `PersistSurveyorWriter` keeps `stream` (the stream) and `root` (the root),
/// the object refs and their index map, and the dependent resources and theirs.
pub struct PersistSurveyorWriter {
    stream: RefCell<Option<Rc<dyn OStream>>>,
    root: RefCell<Option<Rc<dyn PersistResource2>>>,
    refs: RefCell<Vec<Option<Rc<dyn PersistSerializableReferent>>>>,
    ref_index: RefCell<BTreeMap<usize, i32>>,
    deps: RefCell<Vec<Option<Rc<dyn PersistResource2>>>>,
    dep_index: RefCell<BTreeMap<usize, i32>>,
}

impl PersistSurveyorWriter {
    /// Creates an empty surveyor: no root, objects, dependents or stream.
    pub fn new() -> Rc<Self> {
        Rc::new(PersistSurveyorWriter {
            stream: RefCell::new(None),
            root: RefCell::new(None),
            refs: RefCell::new(Vec::new()),
            ref_index: RefCell::new(BTreeMap::new()),
            deps: RefCell::new(Vec::new()),
            dep_index: RefCell::new(BTreeMap::new()),
        })
    }

    /// Records an object once. It is kept with a new reference, and its index is entered into the map keyed by identity.
    pub fn add_object_ref(&self, obj: Option<&Rc<dyn PersistSerializableReferent>>) {
        let k = addr(obj);
        if self.ref_index.borrow().contains_key(&k) {
            return;
        }
        let i = {
            let mut refs = self.refs.borrow_mut();
            refs.push(obj.cloned());
            refs.len().trunc::<i32>() - 1
        };
        self.ref_index.borrow_mut().insert(k, i);
    }

    /// As `add_object_ref`, but for dependent resources. A null resource still takes an entry.
    pub fn add_dep_resource(&self, res: Option<&Rc<dyn PersistResource2>>) {
        let k = addr(res);
        if self.dep_index.borrow().contains_key(&k) {
            return;
        }
        let i = {
            let mut deps = self.deps.borrow_mut();
            deps.push(res.cloned());
            deps.len().trunc::<i32>() - 1
        };
        self.dep_index.borrow_mut().insert(k, i);
    }
}

// Dropping the writer drops its maps, vectors, root and stream.

com_unknown!(PersistSurveyorWriter, [PersistWriter, PersistSurveyorWriterInterface]);

impl PersistWriter for PersistSurveyorWriter {
    /// Writes the root. It clears previous state, keeps the root, and adds it as the first object. Then it calls each object's write, with this writer, in order. The list may grow while it is walked, so newly added objects are written too. Finally it keeps the stream.
    fn write_root(&self, root: Option<&Rc<dyn PersistResource2>>, os: Option<&Rc<dyn OStream>>) {
        self.clear();
        *self.root.borrow_mut() = root.cloned();
        let as_ref: Option<Rc<dyn PersistSerializableReferent>> =
            root.map(|r| r.clone() as Rc<dyn PersistSerializableReferent>);
        self.add_object_ref(as_ref.as_ref());
        let mut i = 0;
        loop {
            // The borrow ends before Write: the object calls back into this writer.
            let obj = {
                let refs = self.refs.borrow();
                if i >= refs.len() {
                    break;
                }
                refs[i].clone()
            };
            // The original calls through the entry; a null one is a crash there.
            if let Some(o) = obj {
                o.write(self);
            }
            i += 1;
        }
        *self.stream.borrow_mut() = os.cloned();
    }
    /// Writes of bool, numbers, arrays, strings and type info do nothing, since the surveyor only follows references.
    fn write_bool(&self, _: &str, _: bool) {}
    fn write_sint8(&self, _: &str, _: i8) {}
    fn write_uint8(&self, _: &str, _: u8) {}
    fn write_sint16(&self, _: &str, _: i16) {}
    fn write_uint16(&self, _: &str, _: u16) {}
    fn write_sint32(&self, _: &str, _: i32) {}
    fn write_uint32(&self, _: &str, _: u32) {}
    fn write_float32(&self, _: &str, _: f32) {}
    fn write_float64(&self, _: &str, _: f64) {}
    fn write_bool_array(&self, _: &str, _: &[bool]) {}
    fn write_sint8_array(&self, _: &str, _: &[i8]) {}
    fn write_uint8_array(&self, _: &str, _: &[u8]) {}
    fn write_sint16_array(&self, _: &str, _: &[i16]) {}
    fn write_uint16_array(&self, _: &str, _: &[u16]) {}
    fn write_sint32_array(&self, _: &str, _: &[i32]) {}
    fn write_uint32_array(&self, _: &str, _: &[u32]) {}
    fn write_float32_array(&self, _: &str, _: &[f32]) {}
    fn write_float64_array(&self, _: &str, _: &[f64]) {}
    fn write_string(&self, _: &str, _: &EngineString) {}
    fn write_cstr(&self, _: &str, _: &str) {}
    /// Writing an object calls its write with this surveyor.
    fn write_object(&self, _: &str, obj: Option<&Rc<dyn PersistSerializable2>>) {
        if let Some(o) = obj {
            o.write(self);
        }
    }
    /// Writing an object reference: a referent in another resource adds that resource as a dependent, and one in the root adds the object.
    fn write_object_ref(&self, _: &str, obj: Option<&Rc<dyn PersistSerializableReferent>>) {
        let Some(o) = obj else { return };
        let res = o.resource();
        let root = self.root.borrow().clone();
        if addr(res.as_ref()) != addr(root.as_ref()) {
            self.add_dep_resource(res.as_ref());
            return;
        }
        self.add_object_ref(Some(o));
    }
    fn write_type_info(&self, _: &PersistTypeInfo) {}
    /// The output stream, or the shared null stream if none is set.
    fn output_stream(&self) -> Option<Rc<dyn OStream>> {
        if let Some(s) = self.stream.borrow().clone() {
            return Some(s);
        }
        Some(NULL_STREAM.with(|n| n.clone() as Rc<dyn OStream>))
    }
}

impl PersistSurveyorWriterInterface for PersistSurveyorWriter {
    /// Clears the root, references and dependents, emptying their maps. The stream is kept.
    fn clear(&self) {
        let root = self.root.borrow_mut().take();
        drop(root);
        let refs = std::mem::take(&mut *self.refs.borrow_mut());
        drop(refs);
        self.ref_index.borrow_mut().clear();
        let deps = std::mem::take(&mut *self.deps.borrow_mut());
        drop(deps);
        self.dep_index.borrow_mut().clear();
    }
    /// The root resource.
    fn resource(&self) -> Option<Rc<dyn PersistResource2>> {
        self.root.borrow().clone()
    }
    /// Number of recorded object references.
    fn num_object_refs(&self) -> u32 {
        self.refs.borrow().len().trunc::<u32>()
    }
    /// The object reference at index `i`. An out-of-range index gives null.
    fn object_ref(&self, i: i32) -> Option<Rc<dyn PersistSerializableReferent>> {
        self.refs.borrow().get(i.wrap::<usize>()).cloned().flatten()
    }
    /// Index of an object reference in the list, or -1 if it is absent.
    fn index_of_object_ref(&self, obj: Option<&Rc<dyn PersistSerializableReferent>>) -> i32 {
        self.ref_index.borrow().get(&addr(obj)).copied().unwrap_or(-1)
    }
    /// Number of dependent resources.
    fn num_dependent_resources(&self) -> u32 {
        self.deps.borrow().len().trunc::<u32>()
    }
    /// The dependent resource at index `i`. An out-of-range index gives null.
    fn dependent_resource(&self, i: i32) -> Option<Rc<dyn PersistResource2>> {
        self.deps.borrow().get(i.wrap::<usize>()).cloned().flatten()
    }
    /// Index of a dependent resource in the list, or -1 if it is absent.
    fn index_of_dependent_resource(&self, res: Option<&Rc<dyn PersistResource2>>) -> i32 {
        self.dep_index.borrow().get(&addr(res)).copied().unwrap_or(-1)
    }
}

// ---------------------------------------------------------------------------------------------
// The writers' surveyor stack (the binary and ASCII writers)
// ---------------------------------------------------------------------------------------------

/// The surveyor stack of both writers: a list of surveyor writers in `SurveyorStack`,
/// one per `WriteRoot` in progress; the methods use the last one.
struct SurveyorStack(RefCell<Vec<Rc<dyn PersistSurveyorWriterInterface>>>);

impl SurveyorStack {
    fn back(&self) -> Rc<dyn PersistSurveyorWriterInterface> {
        self.0.borrow().last().cloned().expect("cIGZPersistWriter used outside WriteRoot (empty surveyor deque)")
    }
    fn push(&self, s: Rc<dyn PersistSurveyorWriterInterface>) {
        self.0.borrow_mut().push(s);
    }
    fn pop(&self) {
        let s = self.0.borrow_mut().pop();
        drop(s);
    }
    /// The writer's output stream, the same stream the surveyor's `output_stream` returns.
    fn out(&self) -> Rc<dyn OStream> {
        self.back().output_stream().expect("the surveyor always has a stream")
    }
}

/// The key of a resource as the writers emit it: `persist_resource_const`, then `get_key`.
fn key_of(res: &dyn PersistResource2) -> PersistResourceKey {
    res.persist_resource_const().get_key()
}

// ---------------------------------------------------------------------------------------------
// PersistBinaryWriter
// ---------------------------------------------------------------------------------------------

/// PersistBinaryWriter (0x40 B): the count and the surveyor deque.
pub struct PersistBinaryWriter {
    surveyors: SurveyorStack,
    env: Rc<dyn SerializerEnv>,
}

impl PersistBinaryWriter {
    /// Creates a binary writer.
    pub fn new() -> Rc<Self> {
        Self::with_env(Rc::new(GzEnv))
    }
    pub fn with_env(env: Rc<dyn SerializerEnv>) -> Rc<Self> {
        Rc::new(PersistBinaryWriter { surveyors: SurveyorStack(RefCell::new(Vec::new())), env })
    }
}

com_unknown!(PersistBinaryWriter, [PersistWriter]);

impl PersistWriter for PersistBinaryWriter {
    /// Writes the root. A fresh surveyor is created through COM and pushed, then run on the root. The writer then emits the dependent count and each dependent's key (group, instance, type), then the object count and each object's class ID (from its type info). It writes each object, flushes, calls each dependent's post-write hook, and pops the surveyor.
    /// Without a surveyor class from COM, nothing is written.
    fn write_root(&self, root: Option<&Rc<dyn PersistResource2>>, os: Option<&Rc<dyn OStream>>) {
        let Some(sv) = self.env.create_surveyor() else { return };
        self.surveyors.push(sv.clone());
        sv.write_root(root, os);
        let out = self.surveyors.out();
        out.set_uint32(sv.num_dependent_resources());
        let mut i = 0;
        while i < sv.num_dependent_resources() {
            // The original calls through a null dependent here (a crash); the port writes a zero key.
            let k = sv
                .dependent_resource(i.cast_signed())
                .map_or(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, |d| key_of(&*d));
            let out = self.surveyors.out();
            out.set_uint32(k.group_id);
            out.set_uint32(k.instance_id);
            out.set_uint32(k.type_id);
            i += 1;
        }
        self.surveyors.out().set_uint32(sv.num_object_refs());
        let mut i = 0;
        while i < sv.num_object_refs() {
            let clsid = sv.object_ref(i.cast_signed()).map_or(0, |o| o.get_type_info().clsid);
            self.surveyors.out().set_uint32(clsid);
            i += 1;
        }
        let mut i = 0;
        while i < sv.num_object_refs() {
            if let Some(o) = sv.object_ref(i.cast_signed()) {
                o.write(self);
            }
            i += 1;
        }
        self.surveyors.out().flush();
        let mut i = 0;
        while i < sv.num_dependent_resources() {
            if let Some(d) = sv.dependent_resource(i.cast_signed()) {
                d.on_dependent_written();
            }
            i += 1;
        }
        self.surveyors.pop();
    }
    /// Writes a bool as a uint8 through the stream's uint8 setter.
    fn write_bool(&self, _: &str, v: bool) {
        self.surveyors.out().set_uint8(u8::from(v));
    }
    /// Writes an i8 through the stream's sint8 setter.
    fn write_sint8(&self, _: &str, v: i8) {
        self.surveyors.out().set_sint8(v);
    }
    /// Writes a u8 through the stream's uint8 setter.
    fn write_uint8(&self, _: &str, v: u8) {
        self.surveyors.out().set_uint8(v);
    }
    /// Writes an i16 through the stream's sint16 setter.
    fn write_sint16(&self, _: &str, v: i16) {
        self.surveyors.out().set_sint16(v);
    }
    /// Writes a `u16` through the stream's `SetUint16` setter.
    fn write_uint16(&self, _: &str, v: u16) {
        self.surveyors.out().set_uint16(v);
    }
    /// Writes an `i32` through the stream's `SetSint32` setter.
    fn write_sint32(&self, _: &str, v: i32) {
        self.surveyors.out().set_sint32(v);
    }
    /// Writes a `u32` through the stream's `SetUint32` setter.
    fn write_uint32(&self, _: &str, v: u32) {
        self.surveyors.out().set_uint32(v);
    }
    /// Writes an `f32` through the stream's `SetFloat32` setter.
    fn write_float32(&self, _: &str, v: f32) {
        self.surveyors.out().set_float32(v);
    }
    /// Writes an `f64` through the stream's `SetFloat64` setter.
    fn write_float64(&self, _: &str, v: f64) {
        self.surveyors.out().set_float64(v);
    }
    /// Writes each bool as a `u8` through the stream's `SetUint8` setter.
    fn write_bool_array(&self, _: &str, v: &[bool]) {
        for &b in v {
            self.surveyors.out().set_uint8(u8::from(b));
        }
    }
    /// Writes the `i8` slice as raw bytes via `SetVoid`.
    fn write_sint8_array(&self, _: &str, v: &[i8]) {
        let bytes: Vec<u8> = v.iter().map(|&x| x.cast_unsigned()).collect();
        self.surveyors.out().set_void(&bytes);
    }
    /// Writes the `u8` slice as raw bytes via `SetVoid`.
    fn write_uint8_array(&self, _: &str, v: &[u8]) {
        self.surveyors.out().set_void(v);
    }
    /// Writes each `i16` element via `SetSint16`.
    fn write_sint16_array(&self, _: &str, v: &[i16]) {
        for &x in v {
            self.surveyors.out().set_sint16(x);
        }
    }
    /// Writes each `u16` element via `SetUint16`.
    fn write_uint16_array(&self, _: &str, v: &[u16]) {
        for &x in v {
            self.surveyors.out().set_uint16(x);
        }
    }
    /// Writes each `i32` element via `SetSint32`.
    fn write_sint32_array(&self, _: &str, v: &[i32]) {
        for &x in v {
            self.surveyors.out().set_sint32(x);
        }
    }
    /// Writes each `u32` element via `SetUint32`.
    fn write_uint32_array(&self, _: &str, v: &[u32]) {
        for &x in v {
            self.surveyors.out().set_uint32(x);
        }
    }
    /// Writes each `f32` element via `SetFloat32`.
    fn write_float32_array(&self, _: &str, v: &[f32]) {
        for &x in v {
            self.surveyors.out().set_float32(x);
        }
    }
    /// Writes each `f64` element via `SetFloat64`.
    fn write_float64_array(&self, _: &str, v: &[f64]) {
        for &x in v {
            self.surveyors.out().set_float64(x);
        }
    }
    /// Writes the string through the stream's `SetStr` setter.
    fn write_string(&self, _: &str, v: &EngineString) {
        self.surveyors.out().set_gz_str(v);
    }
    /// Writes a C string through the stream's `SetCharStr` setter.
    fn write_cstr(&self, _: &str, v: &str) {
        put(&*self.surveyors.out(), v);
    }
    /// Writes a `u32` of 0 for a null object.
    /// Otherwise writes the object's class ID (from `GetTypeInfo`), then the object's own `Write` output.
    fn write_object(&self, _: &str, obj: Option<&Rc<dyn PersistSerializable2>>) {
        let out = self.surveyors.out();
        let Some(o) = obj else {
            out.set_uint32(0);
            return;
        };
        out.set_uint32(o.get_type_info().clsid);
        o.write(self);
    }
    /// Writes a `u8` presence flag, then a `u8` saying whether the object lives in another resource, then a `u32` index.
    /// For an object in another resource the index comes from `IndexOfDependentResource`; otherwise it comes from `IndexOfObjectRef`.
    fn write_object_ref(&self, _: &str, obj: Option<&Rc<dyn PersistSerializableReferent>>) {
        self.surveyors.out().set_uint8(u8::from(obj.is_some()));
        let Some(o) = obj else { return };
        let res = o.resource();
        let sv = self.surveyors.back();
        let other = addr(sv.resource().as_ref()) != addr(res.as_ref());
        self.surveyors.out().set_uint8(u8::from(other));
        let idx = if other { sv.index_of_dependent_resource(res.as_ref()) } else { sv.index_of_object_ref(Some(o)) };
        self.surveyors.out().set_uint32(idx.cast_unsigned());
    }
    /// Writes the type's name via `SetStr`, then its class ID and version.
    fn write_type_info(&self, ti: &PersistTypeInfo) {
        self.surveyors.out().set_gz_str(&ti.name);
        self.surveyors.out().set_uint32(ti.clsid);
        self.surveyors.out().set_uint32(ti.version);
    }
    /// Returns the output stream of the last surveyor.
    fn output_stream(&self) -> Option<Rc<dyn OStream>> {
        Some(self.surveyors.out())
    }
}

// ---------------------------------------------------------------------------------------------
// PersistASCIIWriter
// ---------------------------------------------------------------------------------------------

/// PersistASCIIWriter (0x40 B): as the binary writer, emitting text through the stream.
pub struct PersistASCIIWriter {
    surveyors: SurveyorStack,
    env: Rc<dyn SerializerEnv>,
}

impl PersistASCIIWriter {
    pub fn new() -> Rc<Self> {
        Self::with_env(Rc::new(GzEnv))
    }
    pub fn with_env(env: Rc<dyn SerializerEnv>) -> Rc<Self> {
        Rc::new(PersistASCIIWriter { surveyors: SurveyorStack(RefCell::new(Vec::new())), env })
    }

    fn out(&self) -> Rc<dyn OStream> {
        self.surveyors.out()
    }

    /// Writes the key in the form `G:0x%08x I:0x%08x T:0x%08x`.
    pub fn write_key(&self, k: &PersistResourceKey) {
        put(&*self.out(), "G:");
        put(&*self.out(), &hex8(k.group_id));
        put(&*self.out(), " I:");
        put(&*self.out(), &hex8(k.instance_id));
        put(&*self.out(), " T:");
        put(&*self.out(), &hex8(k.type_id));
    }

    /// Each scalar is written on its own line as `<type> <name> = <value>`, indented by six spaces, using the stream's setter.
    fn scalar(&self, ty: &str, name: &str, set: impl FnOnce(&dyn OStream)) {
        let os = self.out();
        put(&*os, ty);
        put(&*os, name);
        put(&*os, " = ");
        set(&*os);
        put(&*os, "\n");
    }

    /// Each array is written on one line as `<type> <name>[<count>] = v, v, ...`, indented by six spaces.
    /// The count is written via `SetUint32`, and each value is followed by `, `.
    fn array<T: Copy>(&self, ty: &str, name: &str, v: &[T], set: impl Fn(&dyn OStream, T)) {
        let os = self.out();
        put(&*os, ty);
        put(&*os, name);
        put(&*os, "[");
        os.set_uint32(v.len().trunc::<u32>());
        put(&*os, "] = ");
        for &x in v {
            let os = self.out();
            set(&*os, x);
            put(&*os, ", ");
        }
        put(&*self.out(), "\n");
    }
}

com_unknown!(PersistASCIIWriter, [PersistWriter]);

impl PersistWriter for PersistASCIIWriter {
    /// Writes the root resource in ASCII form, with the surveyor set to the binary writer's.
    /// Writes a header line for the resource, then one line per dependent resource and per object, then a blank line.
    /// Each object's body follows in braces.
    /// Finally it writes a blank line, flushes, runs each dependent's finishing step, and pops the surveyor.
    fn write_root(&self, root: Option<&Rc<dyn PersistResource2>>, os: Option<&Rc<dyn OStream>>) {
        let Some(sv) = self.env.create_surveyor() else { return };
        self.surveyors.push(sv.clone());
        sv.write_root(root, os);
        // The original calls through the root; a null root is a crash there.
        if let Some(r) = root {
            let o = self.out();
            put(&*o, "Resource ");
            o.set_gz_str(&r.get_type_info().name);
            put(&*o, " ");
            self.write_key(&key_of(&**r));
            put(&*self.out(), "\n");
        }
        let mut i = 0;
        while i < sv.num_dependent_resources() {
            let d = sv.dependent_resource(i.cast_signed());
            let o = self.out();
            put(&*o, "   Dep. Resource #");
            o.set_uint32(i);
            put(&*o, " ");
            if let Some(d) = d {
                o.set_gz_str(&d.get_type_info().name);
                put(&*o, " ");
                self.write_key(&key_of(&*d));
            }
            put(&*self.out(), "\n");
            i += 1;
        }
        let mut i = 0;
        while i < sv.num_object_refs() {
            let obj = sv.object_ref(i.cast_signed());
            let o = self.out();
            put(&*o, "   Object #");
            o.set_uint32(i);
            put(&*o, " ");
            if let Some(obj) = &obj {
                o.set_gz_str(&obj.get_type_info().name);
            }
            put(&*o, "\n");
            i += 1;
        }
        put(&*self.out(), "\n");
        let mut i = 0;
        while i < sv.num_object_refs() {
            let obj = sv.object_ref(i.cast_signed());
            let o = self.out();
            put(&*o, "   Object #");
            o.set_uint32(i);
            put(&*o, " ");
            if let Some(obj) = &obj {
                o.set_gz_str(&obj.get_type_info().name);
            }
            put(&*o, "\n");
            put(&*self.out(), "   {\n");
            if let Some(obj) = obj {
                obj.write(self);
            }
            put(&*self.out(), "   }\n\n");
            i += 1;
        }
        put(&*self.out(), "\n");
        self.out().flush();
        let mut i = 0;
        while i < sv.num_dependent_resources() {
            if let Some(d) = sv.dependent_resource(i.cast_signed()) {
                d.on_dependent_written();
            }
            i += 1;
        }
        self.surveyors.pop();
    }
    /// Writes a bool as `true` or `false`.
    fn write_bool(&self, name: &str, v: bool) {
        self.scalar("      bool ", name, |o| put(o, if v { "true" } else { "false" }));
    }
    fn write_sint8(&self, name: &str, v: i8) {
        self.scalar("      Sint8 ", name, |o| {
            o.set_sint8(v);
        });
    }
    fn write_uint8(&self, name: &str, v: u8) {
        self.scalar("      Uint8 ", name, |o| {
            o.set_uint8(v);
        });
    }
    fn write_sint16(&self, name: &str, v: i16) {
        self.scalar("      Sint16 ", name, |o| {
            o.set_sint16(v);
        });
    }
    fn write_uint16(&self, name: &str, v: u16) {
        self.scalar("      Uint16 ", name, |o| {
            o.set_uint16(v);
        });
    }
    fn write_sint32(&self, name: &str, v: i32) {
        self.scalar("      Sint32 ", name, |o| {
            o.set_sint32(v);
        });
    }
    fn write_uint32(&self, name: &str, v: u32) {
        self.scalar("      Uint32 ", name, |o| {
            o.set_uint32(v);
        });
    }
    fn write_float32(&self, name: &str, v: f32) {
        self.scalar("      Float32 ", name, |o| {
            o.set_float32(v);
        });
    }
    fn write_float64(&self, name: &str, v: f64) {
        self.scalar("      Float64 ", name, |o| {
            o.set_float64(v);
        });
    }
    fn write_bool_array(&self, name: &str, v: &[bool]) {
        self.array("      bool ", name, v, |o, b| put(o, if b { "true" } else { "false" }));
    }
    fn write_sint8_array(&self, name: &str, v: &[i8]) {
        self.array("      Sint8 ", name, v, |o, x| {
            o.set_sint8(x);
        });
    }
    fn write_uint8_array(&self, name: &str, v: &[u8]) {
        self.array("      Uint8 ", name, v, |o, x| {
            o.set_uint8(x);
        });
    }
    fn write_sint16_array(&self, name: &str, v: &[i16]) {
        self.array("      Sint16 ", name, v, |o, x| {
            o.set_sint16(x);
        });
    }
    fn write_uint16_array(&self, name: &str, v: &[u16]) {
        self.array("      Uint16 ", name, v, |o, x| {
            o.set_uint16(x);
        });
    }
    fn write_sint32_array(&self, name: &str, v: &[i32]) {
        self.array("      Sint32 ", name, v, |o, x| {
            o.set_sint32(x);
        });
    }
    fn write_uint32_array(&self, name: &str, v: &[u32]) {
        self.array("      Uint32 ", name, v, |o, x| {
            o.set_uint32(x);
        });
    }
    fn write_float32_array(&self, name: &str, v: &[f32]) {
        self.array("      Float32 ", name, v, |o, x| {
            o.set_float32(x);
        });
    }
    fn write_float64_array(&self, name: &str, v: &[f64]) {
        self.array("      Float64 ", name, v, |o, x| {
            o.set_float64(x);
        });
    }
    /// Overload that writes an `EngineString` value.
    fn write_string(&self, name: &str, v: &EngineString) {
        self.scalar("      RZString ", name, |o| {
            o.set_gz_str(v);
        });
    }
    /// Overload that writes a plain C string.
    fn write_cstr(&self, name: &str, v: &str) {
        self.scalar("      RZChar* ", name, |o| put(o, v));
    }
    /// Writes the object's class ID. For a non-null object, its body (via `Write`) follows in braces, then a blank line. A null object is written as class ID 0 with no body.
    fn write_object(&self, _: &str, obj: Option<&Rc<dyn PersistSerializable2>>) {
        put(&*self.out(), "      Object GZCLSID: ");
        let Some(o) = obj else {
            put(&*self.out(), &hex8(0));
            put(&*self.out(), "\n");
            return;
        };
        put(&*self.out(), &hex8(o.get_type_info().clsid));
        put(&*self.out(), "\n      {\n");
        o.write(self);
        put(&*self.out(), "      }\n");
        put(&*self.out(), "\n");
    }
    /// Writes a reference to an object, starting with the field name. `0` means null. For an object owned by a dependent resource, it writes the object's ID, type name, dependency index and key. Otherwise it writes the object's index, type name and class ID. Ends with a newline.
    fn write_object_ref(&self, name: &str, obj: Option<&Rc<dyn PersistSerializableReferent>>) {
        let o = self.out();
        put(&*o, "      cIGZPersistSerializableReferent* ");
        put(&*o, name);
        put(&*o, " = ");
        match obj {
            None => put(&*self.out(), "0"),
            Some(r) => {
                let res = r.resource();
                let sv = self.surveyors.back();
                let o = self.out();
                if addr(sv.resource().as_ref()) == addr(res.as_ref()) {
                    put(&*o, "Object #");
                    o.set_uint32(sv.index_of_object_ref(Some(r)).cast_unsigned());
                    put(&*o, " ");
                    o.set_gz_str(&r.get_type_info().name);
                    put(&*self.out(), " GZCLSID: ");
                    put(&*self.out(), &hex8(r.get_type_info().clsid));
                } else {
                    put(&*o, "Object ID ");
                    // The original calls through the object's resource; null crashes there.
                    let id = res.as_ref().map_or(0, |res| res.object_id(r));
                    o.set_uint32(id.cast_unsigned());
                    put(&*o, " ");
                    o.set_gz_str(&r.get_type_info().name);
                    put(&*o, " in dep. resource #");
                    o.set_uint32(sv.index_of_dependent_resource(res.as_ref()).cast_unsigned());
                    put(&*o, " ");
                    if let Some(res) = &res {
                        self.write_key(&res.persist_resource().get_key());
                    }
                }
            }
        }
        put(&*self.out(), "\n");
    }
    fn write_type_info(&self, ti: &PersistTypeInfo) {
        let o = self.out();
        put(&*o, "      TypeName: ");
        o.set_gz_str(&ti.name);
        put(&*o, " GZCLSID: ");
        put(&*self.out(), &hex8(ti.clsid));
        let o = self.out();
        put(&*o, " Version: ");
        o.set_uint32(ti.version);
        put(&*o, "\n");
    }
    fn output_stream(&self) -> Option<Rc<dyn OStream>> {
        Some(self.surveyors.out())
    }
}

// ---------------------------------------------------------------------------------------------
// PersistBinaryReader
// ---------------------------------------------------------------------------------------------

/// Read state for one resource being loaded: its dependent resources, its objects, and the input stream, which is reference-counted when the info is created.
struct ResourceInfo {
    deps: Vec<Option<Rc<dyn PersistResource2>>>,
    objects: Vec<Option<Rc<dyn PersistSerializableReferent>>>,
    stream: Option<Rc<dyn IStream>>,
}

/// The binary reader (`PersistBinaryReader`) keeps the count and a list of resource infos in
/// `infos`.
pub struct PersistBinaryReader {
    infos: RefCell<Vec<ResourceInfo>>,
    env: Rc<dyn SerializerEnv>,
}

impl PersistBinaryReader {
    pub fn new() -> Rc<Self> {
        Self::with_env(Rc::new(GzEnv))
    }
    pub fn with_env(env: Rc<dyn SerializerEnv>) -> Rc<Self> {
        Rc::new(PersistBinaryReader { infos: RefCell::new(Vec::new()), env })
    }

    fn is(&self) -> Rc<dyn IStream> {
        self.input_stream().expect("cIGZPersistReader used outside ReadRoot (empty deque)")
    }
    fn u32(&self) -> u32 {
        let mut v = 0;
        self.is().get_uint32(&mut v);
        v
    }
    fn u8(&self) -> u8 {
        let mut v = 0;
        self.is().get_uint8(&mut v);
        v
    }
}

com_unknown!(PersistBinaryReader, [PersistReader]);

impl PersistReader for PersistBinaryReader {
    /// Pushes a resource info for the stream. The root is registered with the resource manager unless it already is. Reads a u32 count of dependent resources; each is a key (group, instance, type) loaded through the resource manager, and a type of 0 or a failed load leaves it null. Reads a u32 object count; the root is object 0. Reads one u32 class ID per object (the root's is ignored), each created via COM (0 gives null). Then calls each object's `Read`. The root is unregistered again if this call registered it. The info is then popped.
    /// Returns early without a root. A missing resource manager counts as already registered, so nothing is loaded.
    fn read_root(&self, root: Option<&Rc<dyn PersistResource2>>, is: Option<&Rc<dyn IStream>>) {
        let Some(root) = root else { return };
        self.infos.borrow_mut().push(ResourceInfo { deps: Vec::new(), objects: Vec::new(), stream: is.cloned() });
        let rm = self.env.resource_manager();
        let key = root.persist_resource().get_key();
        let registered = rm.as_ref().is_none_or(|rm| rm.has_registered_resource(&key));
        if !registered && let Some(rm) = &rm {
            rm.register_resource(&key, &root.persist_resource());
        }
        let n = self.u32();
        for _ in 0..n {
            let group_id = self.u32();
            let instance_id = self.u32();
            let type_id = self.u32();
            let k = PersistResourceKey { type_id, group_id, instance_id };
            let mut dep: Option<Rc<dyn PersistResource2>> = None;
            if type_id != 0
                && let Some(rm) = &rm
            {
                let mut out = None;
                if rm.get_resource(&k, IID_IGZ_PERSIST_RESOURCE2, &mut out, 0, None) {
                    dep = out.and_then(|b| b.role::<dyn PersistResource2>());
                }
            }
            self.infos.borrow_mut().last_mut().expect("pushed above").deps.push(dep);
        }
        let count = self.u32();
        let root_ref: Rc<dyn PersistSerializableReferent> = root.clone();
        self.infos.borrow_mut().last_mut().expect("pushed above").objects.push(Some(root_ref));
        let _root_clsid = self.u32();
        let mut i = 1;
        while i < count {
            let clsid = self.u32();
            let obj = if clsid == 0 {
                None
            } else {
                self.env
                    .create_instance(clsid, IID_IGZ_PERSIST_SERIALIZABLE_REFERENT)
                    .and_then(|f| f.role::<dyn PersistSerializableReferent>())
            };
            self.infos.borrow_mut().last_mut().expect("pushed above").objects.push(obj);
            i += 1;
        }
        for i in 0..count as usize {
            // The borrow ends before Read: the object reads through this reader.
            let obj = self.infos.borrow().last().and_then(|inf| inf.objects.get(i).cloned().flatten());
            if let Some(o) = obj {
                o.read(self);
            }
        }
        if !registered && let Some(rm) = &rm {
            rm.unregister_resource(&root.persist_resource().get_key());
        }
        let info = self.infos.borrow_mut().pop();
        drop(info);
    }
    /// Reads one byte as a bool (nonzero is true). Reads as false when the stream fails.
    fn read_bool(&self, _: &str) -> bool {
        self.u8() != 0
    }
    /// Reads a signed 8-bit value from the stream.
    fn read_sint8(&self, _: &str) -> i8 {
        let mut v = 0;
        self.is().get_sint8(&mut v);
        v
    }
    /// Reads an unsigned 8-bit value from the stream.
    fn read_uint8(&self, _: &str) -> u8 {
        self.u8()
    }
    /// Reads a signed 16-bit value from the stream.
    fn read_sint16(&self, _: &str) -> i16 {
        let mut v = 0;
        self.is().get_sint16(&mut v);
        v
    }
    /// Reads an unsigned 16-bit value from the stream.
    fn read_uint16(&self, _: &str) -> u16 {
        let mut v = 0;
        self.is().get_uint16(&mut v);
        v
    }
    /// Reads a signed 32-bit value from the stream.
    fn read_sint32(&self, _: &str) -> i32 {
        let mut v = 0;
        self.is().get_sint32(&mut v);
        v
    }
    /// Reads an unsigned 32-bit value from the stream.
    fn read_uint32(&self, _: &str) -> u32 {
        self.u32()
    }
    /// Reads a 32-bit float from the stream.
    fn read_float32(&self, _: &str) -> f32 {
        let mut v = 0.0;
        self.is().get_float32(&mut v);
        v
    }
    /// Reads a 64-bit float from the stream.
    fn read_float64(&self, _: &str) -> f64 {
        let mut v = 0.0;
        self.is().get_float64(&mut v);
        v
    }
    /// Reads one byte per element; each is true if nonzero.
    fn read_bool_array(&self, _: &str, v: &mut [bool]) {
        for b in v {
            *b = self.u8() != 0;
        }
    }
    /// Reads the whole slice as raw bytes in one call.
    fn read_sint8_array(&self, _: &str, v: &mut [i8]) {
        let mut bytes = vec![0u8; v.len()];
        self.is().get_void(&mut bytes);
        for (x, b) in v.iter_mut().zip(bytes) {
            *x = b.cast_signed();
        }
    }
    /// Reads the whole slice as raw bytes in one call.
    fn read_uint8_array(&self, _: &str, v: &mut [u8]) {
        self.is().get_void(v);
    }
    /// Reads each element as a signed 16-bit value.
    fn read_sint16_array(&self, _: &str, v: &mut [i16]) {
        for x in v {
            self.is().get_sint16(x);
        }
    }
    fn read_uint16_array(&self, _: &str, v: &mut [u16]) {
        for x in v {
            self.is().get_uint16(x);
        }
    }
    fn read_sint32_array(&self, _: &str, v: &mut [i32]) {
        for x in v {
            self.is().get_sint32(x);
        }
    }
    fn read_uint32_array(&self, _: &str, v: &mut [u32]) {
        for x in v {
            self.is().get_uint32(x);
        }
    }
    fn read_float32_array(&self, _: &str, v: &mut [f32]) {
        for x in v {
            self.is().get_float32(x);
        }
    }
    fn read_float64_array(&self, _: &str, v: &mut [f64]) {
        for x in v {
            self.is().get_float64(x);
        }
    }
    /// Reads a string from the stream into `v`.
    fn read_string(&self, _: &str, v: &mut EngineString) -> bool {
        self.is().get_gz_str(v)
    }
    /// Skips `n` bytes of input.
    fn skip_bytes(&self, _: &str, n: u32) -> bool {
        self.is().skip(n)
    }
    /// Reads a u32 class ID; 0 gives null. Otherwise creates an object of that class via COM, reads its body, and queries it for the requested interface. Returns null when no such class exists.
    fn read_object(&self, _: &str, iid: u32) -> Option<DynObj> {
        let clsid = self.u32();
        if clsid == 0 {
            return None;
        }
        let obj = self
            .env
            .create_instance(clsid, IID_IGZ_PERSIST_SERIALIZABLE2)
            .and_then(|f| f.role::<dyn PersistSerializable2>())?;
        obj.read(self);
        obj.by_id(iid)
    }
    /// Reads a u8 presence flag (0 means null), then a u8 saying whether the target lies in a dependent resource, then a u32 index. Returns the dependent resource or object at that index, queried for the requested interface. An out-of-range index yields null instead of reading past the end.
    fn read_object_ref(&self, _: &str, iid: u32) -> Option<DynObj> {
        if self.u8() == 0 {
            return None;
        }
        let dep = self.u8() != 0;
        let idx = self.u32() as usize;
        let unk: Option<Rc<dyn Object>> = {
            let infos = self.infos.borrow();
            let inf = infos.last()?;
            if dep {
                inf.deps.get(idx).cloned().flatten().map(|d| d as Rc<dyn Object>)
            } else {
                inf.objects.get(idx).cloned().flatten().map(|o| o as Rc<dyn Object>)
            }
        };
        unk?.by_id(iid)
    }
    /// Reads a new string for the name, then a u32 class ID and a u32 version.
    fn read_type_info(&self) -> PersistTypeInfo {
        let mut ti = PersistTypeInfo::default();
        self.is().get_gz_str(&mut ti.name);
        ti.clsid = self.u32();
        ti.version = self.u32();
        ti
    }
    /// Returns the input stream of the most recent resource info.
    fn input_stream(&self) -> Option<Rc<dyn IStream>> {
        self.infos.borrow().last().and_then(|i| i.stream.clone())
    }
}

#[cfg(test)]
mod tests;
