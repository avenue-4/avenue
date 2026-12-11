//! Tests the cohort factory's serial read and write for the text branch with `PropCount` 0. The same cases run on real objects with the same fakes as a reference run, and the Rust fakes replay them. Both results are compared against a fixture recorded from that reference run.
//! `serial_read_text_properties` covers the property entries through `InterpretEntry` on the Rust side only.
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::property::VariantCom;
use ::av_res::res_exemplar::{COHORT_RESOURCE_TYPE, ResExemplarCohort, ResExemplarCohortFactory};
use av_iface::*;
use framework::cast::*;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    static COH: RefCell<Option<Rc<Coh>>> = const { RefCell::new(None) };
    static RES: RefCell<Option<Rc<Res>>> = const { RefCell::new(None) };
}
fn log(s: &str) {
    OUT.with(|o| o.borrow_mut().push_str(s));
}

const EX: u32 = COHORT_RESOURCE_TYPE;

fn k(t: u32, g: u32, i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: t, group_id: g, instance_id: i }
}

// --- fakes -------------------------------------------------------------------------------------

/// The cohort: `GetKey` and `CompactProperties` print; `AsISCPropertyHolder` gives no
/// property list (the holder's property list call returns 0).
struct Coh;
impl Object for Coh {}
impl ResExemplarCohortInterface for Coh {
    fn write(&self, _: &dyn OStream) -> bool {
        unreachable!()
    }
    fn read(&self, _: &dyn IStream) -> bool {
        unreachable!()
    }
    fn get_gzclsid(&self) -> i32 {
        unreachable!()
    }
    fn get_parent(&self) -> Option<Rc<dyn ResExemplarCohortInterface>> {
        unreachable!()
    }
    fn set_parent(&self, _: Option<&Rc<dyn ResExemplarCohortInterface>>, _: bool) {
        unreachable!()
    }
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        None
    }
    fn as_isc_property_holder_const(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unreachable!()
    }
    fn is_property_local(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_key(&self, key: &mut PersistResourceKey) -> bool {
        log(" coh.getkey");
        *key = k(0xc0, 0xc1, 0xc2);
        true
    }
    fn set_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn compact_properties(&self) {
        log(" coh.compact");
    }
}

/// The resource of the property holder: `GetKey` prints.
struct Res;
impl Object for Res {}
impl PersistResourceInterface for Res {
    fn get_key(&self) -> PersistResourceKey {
        log(" res.getkey");
        k(0x1111, 0x2222, 0x3333)
    }
    fn set_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn get_type(&self) -> u32 {
        unreachable!()
    }
    fn get_group(&self) -> u32 {
        unreachable!()
    }
    fn get_instance(&self) -> u32 {
        unreachable!()
    }
    fn set_type(&self, _: u32) -> bool {
        unreachable!()
    }
    fn set_group(&self, _: u32) -> bool {
        unreachable!()
    }
    fn set_instance(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_ref_count(&self) -> u32 {
        unreachable!()
    }
}

/// Resource manager `GetResource`: instance 0xdead misses; the cohort IID gets the cohort.
fn rm_get(key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
    log(&format!(" rm.get {:x} {:x} {:x} {:x}", key.type_id, key.group_id, key.instance_id, iid));
    if key.instance_id == 0xdead {
        return None;
    }
    if iid == IID_ISC_RES_EXEMPLAR_COHORT {
        let c = COH.with(|c| c.borrow().clone().unwrap());
        return Some(framework::answer!(dyn ResExemplarCohortInterface, c));
    }
    let r = RES.with(|r| r.borrow().clone().unwrap());
    Some(framework::answer!(dyn PersistResourceInterface, r))
}

/// The record of the driver: reads from `data`, counts the Set calls (the `fail_at`-th fails),
/// SetFieldUint8(array) bytes go to `out`.
struct Rec {
    data: Vec<u8>,
    pos: Cell<usize>,
    nset: Cell<i32>,
    fail_at: i32,
    out: RefCell<Vec<u8>>,
}
impl Rec {
    fn new(bytes: Vec<u8>, fail_at: i32) -> Self {
        Self { data: bytes, pos: Cell::new(0), nset: Cell::new(0), fail_at, out: RefCell::new(Vec::new()) }
    }
    fn take(&self, dst: &mut [u8]) -> bool {
        let mut ok = true;
        for d in dst.iter_mut() {
            let p = self.pos.get();
            if p < self.data.len() {
                *d = self.data[p];
                self.pos.set(p + 1);
            } else {
                *d = 0;
                ok = false;
            }
        }
        ok
    }
    fn set_ok(&self) -> bool {
        self.nset.set(self.nset.get() + 1);
        self.nset.get() != self.fail_at
    }
}
impl Object for Rec {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef | framework::refcount::Op::Release | framework::refcount::Op::Get => {
                unreachable!()
            }
        }
    }
}
impl PersistDBSerialRecord for Rec {
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>> {
        unreachable!()
    }
    fn get_field_uint8_ref(&self, v: &mut u8) -> bool {
        log(" r8");
        let mut b = [0u8];
        let ok = self.take(&mut b);
        *v = b[0];
        ok
    }
    fn get_field_uint8(&self, dst: &mut [u8], count: u32) -> bool {
        log(&format!(" r8a{count}"));
        self.take(&mut dst[..count as usize])
    }
    fn get_field_sint8(&self, _: &mut i8) -> bool {
        unreachable!()
    }
    fn get_field_sint8_array(&self, _: &mut [i8], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint16(&self, _: &mut u16) -> bool {
        unreachable!()
    }
    fn get_field_uint16_array(&self, _: &mut [u16], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint16(&self, _: &mut i16) -> bool {
        unreachable!()
    }
    fn get_field_sint16_array(&self, _: &mut [i16], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint32(&self, v: &mut u32) -> bool {
        log(" r32");
        let mut b = [0u8; 4];
        let ok = self.take(&mut b);
        *v = u32::from_le_bytes(b);
        ok
    }
    fn get_field_uint32_array(&self, _: &mut [u32], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint32(&self, _: &mut i32) -> bool {
        unreachable!()
    }
    fn get_field_sint32_array(&self, _: &mut [i32], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_uint64(&self, _: &mut u64) -> bool {
        unreachable!()
    }
    fn get_field_uint64_array(&self, _: &mut [u64], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_sint64(&self, _: &mut i64) -> bool {
        unreachable!()
    }
    fn get_field_sint64_array(&self, _: &mut [i64], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_float32(&self, _: &mut f32) -> bool {
        unreachable!()
    }
    fn get_field_float32_array(&self, _: &mut [f32], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_float64(&self, _: &mut f64) -> bool {
        unreachable!()
    }
    fn get_field_float64_array(&self, _: &mut [f64], _: u32) -> bool {
        unreachable!()
    }
    fn get_field_string(&self, _: &mut EngineString) -> bool {
        unreachable!()
    }
    fn get_field_res_key(&self, v: &mut PersistResourceKey) -> bool {
        log(" rkey");
        let mut b = [0u8; 12];
        let ok = self.take(&mut b);
        let w = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        *v = k(w(0), w(4), w(8));
        ok
    }
    fn get_field_variant(&self, v: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        log(" rvar");
        let mut b = [0u8; 4];
        if !self.take(&mut b) {
            return false;
        }
        *v = Some(VariantCom::from_uint32(u32::from_le_bytes(b)).into_rc());
        true
    }
    fn get_field_void(&self, _: &mut [u8], _: u32) -> bool {
        unreachable!()
    }
    fn set_field_uint8(&self, v: u8) -> bool {
        log(&format!(" w8 {v}"));
        self.set_ok()
    }
    fn set_field_uint8_array(&self, src: &[u8]) -> bool {
        self.out.borrow_mut().extend_from_slice(src);
        self.set_ok()
    }
    fn set_field_sint8(&self, _: i8) -> bool {
        unreachable!()
    }
    fn set_field_sint8_array(&self, _: &[i8]) -> bool {
        unreachable!()
    }
    fn set_field_uint16(&self, _: u16) -> bool {
        unreachable!()
    }
    fn set_field_uint16_array(&self, _: &[u16]) -> bool {
        unreachable!()
    }
    fn set_field_sint16(&self, _: i16) -> bool {
        unreachable!()
    }
    fn set_field_sint16_array(&self, _: &[i16]) -> bool {
        unreachable!()
    }
    fn set_field_uint32(&self, v: u32) -> bool {
        log(&format!(" w32 {v:x}"));
        self.set_ok()
    }
    fn set_field_uint32_array(&self, _: &[u32]) -> bool {
        unreachable!()
    }
    fn set_field_sint32(&self, _: i32) -> bool {
        unreachable!()
    }
    fn set_field_sint32_array(&self, _: &[i32]) -> bool {
        unreachable!()
    }
    fn set_field_uint64(&self, _: u64) -> bool {
        unreachable!()
    }
    fn set_field_uint64_array(&self, _: &[u64]) -> bool {
        unreachable!()
    }
    fn set_field_sint64(&self, _: i64) -> bool {
        unreachable!()
    }
    fn set_field_sint64_array(&self, _: &[i64]) -> bool {
        unreachable!()
    }
    fn set_field_float32(&self, _: f32) -> bool {
        unreachable!()
    }
    fn set_field_float32_array(&self, _: &[f32]) -> bool {
        unreachable!()
    }
    fn set_field_float64(&self, _: f64) -> bool {
        unreachable!()
    }
    fn set_field_float64_array(&self, _: &[f64]) -> bool {
        unreachable!()
    }
    fn set_field_string(&self, _: &EngineString) -> bool {
        unreachable!()
    }
    fn set_field_res_key(&self, v: &PersistResourceKey) -> bool {
        log(&format!(" wkey {:x} {:x} {:x}", v.type_id, v.group_id, v.instance_id));
        self.set_ok()
    }
    fn set_field_variant(&self, v: &dyn VariantInterface) -> bool {
        log(&format!(" wvar {:x} {:x}", v.get_type(), v.get_val_uint32_2()));
        self.set_ok()
    }
    fn set_field_void(&self, _: &[u8]) -> bool {
        unreachable!()
    }
    fn get_size(&self) -> u32 {
        log(" size");
        self.data.len().trunc::<u32>()
    }
    fn set_size(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_position(&self) -> u32 {
        log(" pos");
        self.pos.get().trunc::<u32>()
    }
    fn seek_absolute(&self, _: u32) -> bool {
        unreachable!()
    }
    fn seek_relative(&self, _: i32) -> bool {
        unreachable!()
    }
}

// --- cases -------------------------------------------------------------------------------------

// --- the port's side ---------------------------------------------------------------------------

fn new_exemplar(ty: u32) -> Rc<ResExemplarCohort> {
    let e = ResExemplarCohort::new();
    ResExemplarCohortInterface::set_key(&*e, &k(ty, 0x77, 0x88));
    e
}

/// The text property entries per (id, variant type, uint32 value), in the own vector's order.
fn text_props(e: &ResExemplarCohort) -> Vec<(u32, u32, u32)> {
    e.holder
        .properties()
        .iter()
        .map(|d| {
            let v = d.property.get_property_value_mut();
            (d.id, v.get_type(), v.get_val_uint32_2())
        })
        .collect()
}

/// Text branch of `SerialRead` with properties: each of the `PropCount` entries is read through `InterpretEntry(id, variant)`, and each variant is copied into a new property.
/// An entry with ID `0x28` is skipped and the loop continues.
/// If an entry fails, reading stops and returns false, keeping the properties already added.
/// Fewer entries than `PropCount` is a failure.
#[test]
fn serial_read_text_properties() {
    ctx().set_rm(Some(sl::FnResourceManager::get_resource(rm_get)));
    COH.with(|c| *c.borrow_mut() = Some(Rc::new(Coh)));
    RES.with(|r| *r.borrow_mut() = Some(Rc::new(Res)));
    let head = "CQZT1###\r\nParentCohort=Key:{0x0,0x0,0x0}\r\n";
    let read = |f: &ResExemplarCohortFactory, body: &str| {
        let e = new_exemplar(EX);
        let r = Rec::new(format!("{head}{body}").into_bytes(), 0);
        let ok = f.serial_read(&e, &r);
        OUT.with(std::cell::RefCell::take);
        (ok, e)
    };
    let mut f = ResExemplarCohortFactory::new();
    let three = "PropCount=0x3\r\n\
        0x00000010:{\"a\"}=Uint32:0:{0x00000005}\r\n\
        0x20:{\"b\"}=Uint32:0:{7}\r\n\
        0x30:{\"c\"}=Uint32:0:{0x9}\r\n";

    let (ok, e) = read(&f, three);
    assert!(ok);
    assert_eq!(text_props(&e), [(0x10, 6, 5), (0x20, 6, 7), (0x30, 6, 9)]);
    let cached: Vec<u32> = e.cached.borrow().iter().map(|c| c.id).collect();
    assert_eq!(cached, [0x10, 0x20, 0x30], "GenerateCachedMap ran");
    assert!(e.parent.borrow().is_none());

    // An ID in `skipped_property_ids`: skipped, the next ones still read.
    f.skipped_property_ids.insert(0x20);
    let (ok, e) = read(&f, three);
    assert!(ok);
    assert_eq!(text_props(&e), [(0x10, 6, 5), (0x30, 6, 9)]);
    f.skipped_property_ids.clear();

    // An unknown type name on the second entry returns false, but the first property is kept, including in the cached map via `AddProperty`.
    let bad = "PropCount=3\r\n0x10:{\"a\"}=Uint32:0:{5}\r\n0x20:{\"b\"}=Uint33:0:{7}\r\n0x30:{\"c\"}=Uint32:0:{9}\r\n";
    let (ok, e) = read(&f, bad);
    assert!(!ok);
    assert_eq!(text_props(&e), [(0x10, 6, 5)]);
    let cached: Vec<u32> = e.cached.borrow().iter().map(|c| c.id).collect();
    assert_eq!(cached, [0x10]);

    // PropCount above the entries: the missing one fails the read.
    let (ok, e) = read(&f, "PropCount=2\r\n0x10:{\"a\"}=Uint32:0:{5}\r\n");
    assert!(!ok);
    assert_eq!(text_props(&e), [(0x10, 6, 5)]);

    // A string entry after a scalar: the shared variant takes the new type.
    let (ok, e) = read(&f, "PropCount=2\r\n0x10:{\"a\"}=Uint32:0:{5}\r\n0x40:{\"s\"}=String:3:{\"abc\"}\r\n");
    assert!(ok);
    let props = e.holder.properties();
    assert_eq!(props.len(), 2);
    assert_eq!(props[0].property.get_property_value_mut().get_val_uint32_2(), 5);
    let v = props[1].property.get_property_value_mut();
    let mut s = framework::EngineString::new();
    v.get_val_string(&mut s);
    assert_eq!((props[1].id, s.as_str()), (0x40, "abc"));
    drop(props);
    ctx().set_rm(None);
}
