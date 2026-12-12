//! Readers for shipped records of the World's `SL::spRM` ([`WorldBuilder::dat_readers`]): the binary exemplar (type 0x6534284a) and the FSH texture (type 0x7ab50e44).
//! The real exemplar and cohort factories live above this crate (av_testkit may only depend on crates below av_lib), so the exemplar here is a small reader by interface: an exemplar whose property holder answers with a variant over `framework::variant::VariantValue`.
//! It reads the binary layout (`EQZB1###`, cohort key, count, then per property: ID u32, type u16, key type u16, a byte, the count when the key type has 0x80, the values).
//! Test fake: no cohort (every exemplar the terrain reads has a zero cohort key in the shipped data), no text exemplars (`EQZT`: None), and the Ref* accessors hand out the raw values without a type check.
//! The FSH texture is av_scene3d's own `FSHTextureRes` resource, read from the record's bytes.

use std::cell::RefCell;
use std::ffi::c_char;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::Object;
use framework::cast::*;
use framework::variant::{VariantTypeId, VariantValue};

/// The exemplar resource type.
pub const EXEMPLAR_TYPE: u32 = 0x6534_284a;
/// The FSH texture resource type.
pub const FSH_TYPE: u32 = 0x7ab5_0e44;

/// One property value: the typed variant and its raw values (8-byte aligned, for the Ref*
/// accessors).
pub struct DatVariant {
    v: VariantValue,
    count: u32,
    raw: RefCell<Vec<u64>>,
}

impl Object for DatVariant {
    framework::interfaces! { DatVariant { dyn VariantInterface, dyn Object } }
}

fn ok(b: bool) -> u32 {
    u32::from(b)
}

impl FakeVariantInterface for DatVariant {
    fn get_type(&self) -> u32 {
        u32::from(self.v.type_id())
    }
    fn get_count(&self) -> u32 {
        self.count
    }
    fn get_val_bool(&self, out: &mut bool) -> u32 {
        match self.v.get_bool() {
            Some(b) => {
                *out = b;
                1
            }
            None => 0,
        }
    }
    fn get_val_uint8(&self, out: &mut u8) -> u32 {
        u32::from(self.v.get_u8().map(|x| *out = x).is_some())
    }
    fn get_val_uint32(&self, out: &mut u32) -> u32 {
        ok(self.v.get_u32().map(|x| *out = x).is_some())
    }
    fn get_val_sint32(&self, out: &mut i32) -> u32 {
        ok(self.v.get_i32().map(|x| *out = x).is_some())
    }
    fn get_val_float32(&self, out: &mut f32) -> u32 {
        ok(self.v.get_f32().map(|x| *out = x).is_some())
    }
    fn get_val_float32_2(&self) -> f32 {
        self.v.get_f32().unwrap_or(0.0)
    }
    fn get_val_uint32_2(&self) -> u32 {
        self.v.get_u32().unwrap_or(0)
    }
    fn ref_float32(&self) -> *mut f32 {
        self.raw.borrow_mut().as_mut_ptr().cast::<f32>()
    }
    fn ref_uint32(&self) -> *mut u32 {
        self.raw.borrow_mut().as_mut_ptr().cast::<u32>()
    }
    fn ref_uint8(&self) -> *mut u8 {
        self.raw.borrow_mut().as_mut_ptr().cast::<u8>()
    }
    fn get_val_sint64(&self, out: &mut i64) -> u32 {
        ok(self.v.get_i64().map(|x| *out = x).is_some())
    }
    fn ref_sint64(&self) -> *mut i64 {
        self.raw.borrow_mut().as_mut_ptr().cast::<i64>()
    }
    fn get_val_string(&self, out: &mut framework::string::EngineString) {
        if let VariantValue::String(v) = &self.v {
            *out = framework::string::EngineString::from_str(v);
        }
    }
}

/// One exemplar property: its ID and value.
pub struct DatProperty {
    id: u32,
    value: Rc<DatVariant>,
}

impl Object for DatProperty {
    framework::interfaces! { DatProperty { dyn PropertyInterface, dyn Object } }
}

impl FakePropertyInterface for DatProperty {
    fn get_property_id(&self) -> u32 {
        self.id
    }
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
}

/// A binary exemplar read from a shipped record.
pub struct DatExemplar {
    key: PersistResourceKey,
    props: Vec<Rc<DatProperty>>,
    me: Weak<DatExemplar>,
}

impl Object for DatExemplar {
    framework::interfaces! { DatExemplar { dyn ResExemplarInterface, dyn PropertyHolderInterface, dyn Object } }
}

impl FakeResExemplarInterface for DatExemplar {
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.me.upgrade().map(|e| e as Rc<dyn PropertyHolderInterface>)
    }
    fn as_isc_property_holder_const(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        FakeResExemplarInterface::as_isc_property_holder(self)
    }
    fn get_key(&self, out: &mut PersistResourceKey) -> bool {
        *out = self.key;
        true
    }
}

impl FakePropertyHolderInterface for DatExemplar {
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.props.iter().find(|p| p.id == id).map(|p| p.clone() as Rc<dyn PropertyInterface>)
    }
    fn has_property(&self, id: u32) -> bool {
        self.props.iter().any(|p| p.id == id)
    }
    /// As the property holder does: the property's value read as a u32; false when absent or not readable.
    fn get_property_u32(&self, id: u32, out: &mut u32) -> bool {
        FakePropertyHolderInterface::get_property(self, id)
            .is_some_and(|p| p.get_property_value_mut().get_val_uint32(out) != 0)
    }
}

struct Cursor<'a> {
    d: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.d.get(self.i..self.i + n)?;
        self.i += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// The value of one binary property: its variant, count and raw values.
fn read_value(c: &mut Cursor, vt: u16, array: bool) -> Option<(VariantValue, u32, Vec<u8>)> {
    let n = if array { c.u32()? } else { 1 };
    let w = match vt {
        0x100 | 0xb00 | 0xc00 => 1,
        0x200 => 2,
        0x300 | 0x700 | 0x900 => 4,
        0x800 => 8,
        _ => return None,
    };
    let raw = c.take(n as usize * w)?.to_vec();
    let u32s = || raw.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
    let v = match (vt, array) {
        (0xc00, _) => VariantValue::String(raw.iter().map(|&b| b as char).collect()),
        (0x100, false) => VariantValue::Uint8(raw[0]),
        (0x100, true) => VariantValue::ArrayUint8(raw.clone()),
        (0xb00, false) => VariantValue::Bool(raw[0] != 0),
        (0xb00, true) => VariantValue::ArrayBool(raw.iter().map(|&b| b != 0).collect()),
        (0x200, false) => VariantValue::Uint16(u16::from_le_bytes([raw[0], raw[1]])),
        (0x200, true) => VariantValue::ArrayUint16(raw.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()),
        (0x300, false) => VariantValue::Uint32(u32s()[0]),
        (0x300, true) => VariantValue::ArrayUint32(u32s()),
        (0x700, false) => VariantValue::Sint32(u32s()[0].cast_signed()),
        (0x700, true) => VariantValue::ArraySint32(u32s().into_iter().map(u32::cast_signed).collect()),
        (0x900, false) => VariantValue::Float32(f32::from_bits(u32s()[0])),
        (0x900, true) => VariantValue::ArrayFloat32(u32s().into_iter().map(f32::from_bits).collect()),
        (0x800, false) => VariantValue::Sint64(i64::from_le_bytes(raw[..8].try_into().unwrap())),
        (0x800, true) => {
            VariantValue::ArraySint64(raw.chunks(8).map(|b| i64::from_le_bytes(b.try_into().unwrap())).collect())
        }
        _ => return None,
    };
    let _ = VariantTypeId::None;
    Some((v, n, raw))
}

/// The exemplar of a shipped binary record (`EQZB1###`), as cISCResExemplar; None for any other
/// layout.
pub fn exemplar(key: &PersistResourceKey, bytes: &[u8]) -> Option<Rc<dyn Object>> {
    if bytes.get(..4) != Some(b"EQZB") {
        return None;
    }
    let mut c = Cursor { d: bytes, i: 8 + 12 };
    let n = c.u32()?;
    let mut props = Vec::new();
    for _ in 0..n {
        let id = c.u32()?;
        let vt = c.u16()?;
        let kt = c.u16()?;
        c.u8()?;
        let (v, count, raw) = read_value(&mut c, vt, kt & 0x80 != 0)?;
        let mut words = vec![0u64; raw.len().div_ceil(8).max(1)];
        // SAFETY: `words` has at least `raw.len()` bytes.
        unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), words.as_mut_ptr().cast::<u8>(), raw.len()) };
        let value = Rc::new(DatVariant { v, count, raw: RefCell::new(words) });
        let prop = Rc::new(DatProperty { id, value });
        framework::concrete_slot::publish_role(&(prop.clone() as Rc<dyn PropertyInterface>));
        props.push(prop);
    }
    let e = Rc::new_cyclic(|me| DatExemplar { key: *key, props, me: me.clone() });
    Some(e)
}

/// A shipped record opened for reading over its bytes: what the FSH texture reader and the resource-as-file helper read.
pub struct BytesRecord {
    key: PersistResourceKey,
    data: Vec<u8>,
    pos: std::cell::Cell<u32>,
    me: Weak<BytesRecord>,
    /// The `new VariantValue` of `GetFieldVariant` ([`BytesRecord::with_variants`]); None: the slot
    /// is a test-fake `unreachable!`.
    variant: Option<fn() -> Rc<dyn VariantInterface>>,
}

impl BytesRecord {
    pub fn new(key: PersistResourceKey, payload: Vec<u8>) -> Rc<BytesRecord> {
        let rc = Rc::new_cyclic(|me| BytesRecord {
            key,
            data: payload,
            pos: std::cell::Cell::new(0),
            me: me.clone(),
            variant: None,
        });
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn IStream>));
        rc
    }

    /// A record whose `GetFieldVariant` fills the variants `make` creates (the game's variant type is `av_lib::property::VariantCom`, above this crate): what the exemplar and cohort readers read a binary property with.
    pub fn with_variants(
        key: PersistResourceKey,
        payload: Vec<u8>,
        make: fn() -> Rc<dyn VariantInterface>,
    ) -> Rc<BytesRecord> {
        let rc = Rc::new_cyclic(|me| BytesRecord {
            key,
            data: payload,
            pos: std::cell::Cell::new(0),
            me: me.clone(),
            variant: Some(make),
        });
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn IStream>));
        rc
    }

    /// `count` elements of `N` bytes each into `dst`, advancing; false (and no move) past the end.
    fn take_array<const N: usize>(&self, count: u32, mut put: impl FnMut(usize, [u8; N])) -> bool {
        let (p, n) = (self.pos.get() as usize, count as usize * N);
        let Some(src) = self.data.get(p..p + n) else { return false };
        for (i, c) in src.as_chunks::<N>().0.iter().enumerate() {
            put(i, *c);
        }
        self.pos.set((p + n).trunc::<u32>());
        true
    }
}

impl Object for BytesRecord {
    // The record also answers the stream interface, the face the resource readers ask for.
    framework::interfaces! { BytesRecord { dyn PersistDBSerialRecord, dyn IStream, dyn Object } }
}

impl BytesRecord {
    /// The next `N` bytes, advancing; None (and no move) past the end.
    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get() as usize;
        let b: [u8; N] = self.data.get(p..p + N)?.try_into().ok()?;
        self.pos.set((p + N).trunc::<u32>());
        Some(b)
    }
}

macro_rules! bytes_get {
    ($($name:ident: $t:ty;)*) => {
        $(fn $name(&self, v: &mut $t) -> bool {
            self.take().map(|b| *v = <$t>::from_le_bytes(b)).is_some()
        })*
    };
}

/// PersistDBSerialRecord's IStream slots over the bytes (little-endian fields, the
/// `GetField`* forms); `GetStr` is `GetFieldString` (`persist::record::SerialRecord::get_string`).
impl FakeIStream for BytesRecord {
    bytes_get! {
        get_sint8: i8; get_uint8: u8; get_sint16: i16; get_uint16: u16; get_sint32: i32; get_uint32: u32;
        get_sint64: i64; get_uint64: u64; get_float32: f32; get_float64: f64;
    }
    fn get_gz_str(&self, out: &mut framework::string::EngineString) -> bool {
        let p = self.pos.get() as usize;
        let mut r = persist::record::SerialRecord::from_data(self.data.get(p..).unwrap_or_default().to_vec());
        match r.get_string() {
            Ok(text) => {
                *out = framework::string::EngineString::from_str(&text);
                self.pos.set((p + r.position()).trunc::<u32>());
                true
            }
            Err(_) => false,
        }
    }
    fn get_error(&self) -> bool {
        false
    }
}

impl persist::iface::PersistDBRecord for BytesRecord {
    fn as_serial_record(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn persist::iface::PersistDBSerialRecord>> {
        Some(self as std::rc::Rc<dyn persist::iface::PersistDBSerialRecord>)
    }
    fn get_key(&self) -> PersistResourceKey {
        self.key
    }
    fn close(&self) -> bool {
        true
    }
}

macro_rules! field_get {
    ($($name:ident, $arr:ident: $t:ty, $n:literal;)*) => {
        $(fn $name(&self, v: &mut $t) -> bool {
            self.take::<$n>().map(|b| *v = <$t>::from_le_bytes(b)).is_some()
        }
        fn $arr(&self, dst: &mut [$t], count: u32) -> bool {
            if count as usize > dst.len() {
                return false;
            }
            self.take_array::<$n>(count, |i, b| dst[i] = <$t>::from_le_bytes(b))
        })*
    };
}

/// The `GetField`* slots read the bytes little-endian, as x86 stores them, with no byte swapping.
/// `GetFieldString` is the length-prefixed form (`persist::record::SerialRecord::get_string`); `GetFieldResKey` is three `GetFieldUint32` (type, group, instance).
/// `GetFieldVariant` reads a u32 type, then a scalar or (0x8000 | type) a count and the elements, handed to the variant's `SetVal`* / Ref*; 0 is an empty variant, an unknown type false.
impl FakePersistDBSerialRecord for BytesRecord {
    field_get! {
        get_field_uint16, get_field_uint16_array: u16, 2;
        get_field_sint16, get_field_sint16_array: i16, 2;
        get_field_uint32, get_field_uint32_array: u32, 4;
        get_field_sint32, get_field_sint32_array: i32, 4;
        get_field_uint64, get_field_uint64_array: u64, 8;
        get_field_sint64, get_field_sint64_array: i64, 8;
        get_field_float32, get_field_float32_array: f32, 4;
        get_field_float64, get_field_float64_array: f64, 8;
    }
    fn get_field_uint8_ref(&self, v: &mut u8) -> bool {
        self.take::<1>().map(|b| *v = b[0]).is_some()
    }
    fn get_field_uint8(&self, dst: &mut [u8], count: u32) -> bool {
        FakePersistDBSerialRecord::get_field_void(self, dst, count)
    }
    fn get_field_sint8(&self, v: &mut i8) -> bool {
        self.take::<1>().map(|b| *v = b[0].cast_signed()).is_some()
    }
    fn get_field_sint8_array(&self, dst: &mut [i8], count: u32) -> bool {
        if count as usize > dst.len() {
            return false;
        }
        self.take_array::<1>(count, |i, b| dst[i] = b[0].cast_signed())
    }
    fn get_field_string(&self, v: &mut framework::string::EngineString) -> bool {
        FakeIStream::get_gz_str(self, v)
    }
    fn get_field_res_key(&self, v: &mut PersistResourceKey) -> bool {
        let s = FakePersistDBSerialRecord::get_field_uint32;
        s(self, &mut v.type_id) && s(self, &mut v.group_id) && s(self, &mut v.instance_id)
    }
    fn get_field_variant(&self, v: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        let make = self.variant.expect("BytesRecord::new: GetFieldVariant needs BytesRecord::with_variants");
        let mut ty = 0u32;
        if !FakePersistDBSerialRecord::get_field_uint32(self, &mut ty) {
            return false;
        }
        let var = make();
        let mut n = 0u32;
        let ok = if ty == 0x800c {
            // GetFieldString, then RefChar of its bytes.
            let mut st = framework::string::EngineString::default();
            let ok = FakePersistDBSerialRecord::get_field_string(self, &mut st);
            let bytes = st.to_char().as_bytes().to_vec();
            var.ref_rz_char_2(bytes.as_ptr().cast::<c_char>(), bytes.len().trunc::<u32>());
            ok
        } else if ty & 0x8000 != 0 {
            // The count, then the elements into a buffer and the Ref* (called even when the
            // elements failed to read).
            if !FakePersistDBSerialRecord::get_field_uint32(self, &mut n) {
                return false;
            }
            macro_rules! arr {
                ($t:ty, $get:ident, $set:ident) => {{
                    let mut buf: Vec<$t> = vec![Default::default(); n as usize];
                    let ok = FakePersistDBSerialRecord::$get(self, &mut buf, n);
                    var.$set(buf.as_ptr(), n);
                    ok
                }};
            }
            match ty {
                0x8000 => {
                    let mut buf = vec![0u8; n as usize];
                    let ok = FakePersistDBSerialRecord::get_field_void(self, &mut buf, n);
                    var.ref_void_2(buf.as_mut_ptr().cast::<std::ffi::c_void>(), n);
                    ok
                }
                0x8001 => arr!(u8, get_field_uint8, ref_uint8_2),
                0x8002 => arr!(u16, get_field_uint16_array, ref_uint16_2),
                0x8003 => arr!(u32, get_field_uint32_array, ref_uint32_2),
                0x8004 => arr!(u64, get_field_uint64_array, ref_uint64_2),
                0x8005 => arr!(i8, get_field_sint8_array, ref_sint8_2),
                0x8006 => arr!(i16, get_field_sint16_array, ref_sint16_2),
                0x8007 => arr!(i32, get_field_sint32_array, ref_sint32_2),
                0x8008 => arr!(i64, get_field_sint64_array, ref_sint64_2),
                0x8009 => arr!(f32, get_field_float32_array, ref_float32_2),
                0x800a => arr!(f64, get_field_float64_array, ref_float64_2),
                0x800b => {
                    let mut buf = vec![0u8; n as usize];
                    let ok = FakePersistDBSerialRecord::get_field_uint8(self, &mut buf, n);
                    // In Avenue, a `bool` holds only 0 or 1, while the game hands the bool
                    // reference the raw bytes.
                    // Unlike the original game, each byte is converted to a `bool` by checking
                    // whether it is nonzero.
                    let b: Vec<bool> = buf.iter().map(|&x| x != 0).collect();
                    var.set_bool_values(&b);
                    ok
                }
                0x8010 => arr!(u16, get_field_uint16_array, ref_rz_unicode_char_2),
                0x8011 => {
                    let mut buf = vec![0u8; n as usize];
                    let ok = FakePersistDBSerialRecord::get_field_uint8(self, &mut buf, n);
                    var.ref_char_2(buf.as_ptr().cast::<c_char>(), n);
                    ok
                }
                _ => false,
            }
        } else {
            macro_rules! one {
                ($t:ty, $get:ident, $set:ident) => {{
                    let mut x: $t = Default::default();
                    let ok = FakePersistDBSerialRecord::$get(self, &mut x);
                    if ok {
                        var.$set(x);
                    }
                    ok
                }};
            }
            match ty {
                0 => true,
                1 => one!(u8, get_field_uint8_ref, set_val_uint8),
                2 => one!(u16, get_field_uint16, set_val_uint16),
                3 => one!(u32, get_field_uint32, set_val_uint32),
                4 => one!(u64, get_field_uint64, set_val_uint64),
                5 => one!(i8, get_field_sint8, set_val_sint8),
                6 => one!(i16, get_field_sint16, set_val_sint16),
                7 => one!(i32, get_field_sint32, set_val_sint32),
                8 => one!(i64, get_field_sint64, set_val_sint64),
                9 => one!(f32, get_field_float32, set_val_float32),
                10 => one!(f64, get_field_float64, set_val_float64),
                11 => {
                    let mut b = 0u8;
                    let ok = FakePersistDBSerialRecord::get_field_uint8_ref(self, &mut b);
                    if ok {
                        var.set_val_bool(b != 0);
                    }
                    ok
                }
                12 => {
                    let mut b = 0u8;
                    let ok = FakePersistDBSerialRecord::get_field_uint8_ref(self, &mut b);
                    if ok {
                        var.set_val_rz_char(b.cast_signed());
                    }
                    ok
                }
                _ => false,
            }
        };
        if ok {
            *v = Some(var);
        }
        ok
    }
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn persist::iface::PersistDBRecord>> {
        self.me.upgrade().map(|r| r as Rc<dyn persist::iface::PersistDBRecord>)
    }
    fn get_size(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }
    fn get_position(&self) -> u32 {
        self.pos.get()
    }
    fn seek_absolute(&self, pos: u32) -> bool {
        if pos as usize > self.data.len() {
            return false;
        }
        self.pos.set(pos);
        true
    }
    fn seek_relative(&self, delta: i32) -> bool {
        FakePersistDBSerialRecord::seek_absolute(
            self,
            (i64::from(self.pos.get()) + i64::from(delta)).max(0).trunc::<u32>(),
        )
    }
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool {
        let (p, n) = (self.pos.get() as usize, count as usize);
        if p + n > self.data.len() || n > dst.len() {
            return false;
        }
        dst[..n].copy_from_slice(&self.data[p..p + n]);
        self.pos.set((p + n).trunc::<u32>());
        true
    }
}

/// The FSH texture of a shipped record, as ResTexture (av_scene3d's FSHTexture resource).
pub fn fsh_texture(key: &PersistResourceKey, bytes: &[u8]) -> Option<Rc<dyn Object>> {
    let r =
        ::av_scene3d::res_com::FSHTextureRes::create(key.type_id, ::av_scene3d::texture_binding::IID_IS3D_RES_TEXTURE)?;
    PersistResourceInterface::set_key(&*r, key);
    if !r.serial_read(&*BytesRecord::new(*key, bytes.to_vec())) {
        return None;
    }
    Some(r)
}
