//! The plain-data part of the variant, the typed holder read and the safe array copies.
use super::*;

fn assert_send_sync<T: Send + Sync>() {}

/// A segment output stream over a byte buffer. It writes scalars little-endian and a u32 variant as the zero mark
/// followed by its value, which is all the holder test needs from the real segment stream.
struct VarOut {
    me: std::rc::Weak<VarOut>,
    buf: RefCell<Vec<u8>>,
}

impl VarOut {
    fn new() -> Rc<VarOut> {
        Rc::new_cyclic(|me| VarOut { me: me.clone(), buf: RefCell::default() })
    }
    fn put(&self, b: &[u8]) -> bool {
        self.buf.borrow_mut().extend_from_slice(b);
        true
    }
}

impl framework::Object for VarOut {
    framework::interfaces! { VarOut { dyn DBSegmentOStreamInterface, dyn OStream, dyn framework::Object } }
}

impl FakeDBSegmentOStreamInterface for VarOut {
    fn as_ostream(self: Rc<Self>) -> Option<Rc<dyn OStream>> {
        Some(self)
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn get_error(&self) -> bool {
        false
    }
    fn write_variant(&self, variant: &dyn VariantInterface) -> bool {
        self.put(&0u32.to_le_bytes()) && self.put(&variant.get_val_uint32_2().to_le_bytes())
    }
}

impl FakeOStream for VarOut {
    fn as_db_segment_o_stream(&self) -> Option<Rc<dyn DBSegmentOStreamInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DBSegmentOStreamInterface>)
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn get_error(&self) -> bool {
        false
    }
}

/// The matching segment input stream: it reads what [`VarOut`] wrote, and a stream error on any short read.
struct VarIn {
    me: std::rc::Weak<VarIn>,
    buf: Vec<u8>,
    pos: Cell<usize>,
    error: Cell<bool>,
}

impl VarIn {
    fn new(buf: Vec<u8>) -> Rc<VarIn> {
        Rc::new_cyclic(|me| VarIn { me: me.clone(), buf, pos: Cell::new(0), error: Cell::new(false) })
    }
    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get();
        match self.buf.get(p..p + N) {
            Some(b) if !self.error.get() => {
                self.pos.set(p + N);
                Some(b.try_into().expect("N bytes"))
            }
            _ => {
                self.error.set(true);
                None
            }
        }
    }
}

impl framework::Object for VarIn {
    framework::interfaces! { VarIn { dyn DBSegmentIStreamInterface, dyn IStream, dyn framework::Object } }
}

impl FakeDBSegmentIStreamInterface for VarIn {
    fn get_uint32(&self, v: &mut u32) -> bool {
        self.take::<4>().map(|b| *v = u32::from_le_bytes(b)).is_some()
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
    fn read_variant(&self, variant: &dyn VariantInterface) -> bool {
        let mut mark = 0u32;
        let mut value = 0u32;
        let ok = self.take::<4>().map(|b| mark = u32::from_le_bytes(b)).is_some()
            && self.take::<4>().map(|b| value = u32::from_le_bytes(b)).is_some();
        if ok {
            assert_eq!(mark, 0, "only plain variants are written");
            variant.set_val_uint32(value);
        }
        ok
    }
}

impl FakeIStream for VarIn {
    fn as_db_segment_i_stream(&self) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DBSegmentIStreamInterface>)
    }
    fn get_uint16(&self, v: &mut u16) -> bool {
        self.take::<2>().map(|b| *v = u16::from_le_bytes(b)).is_some()
    }
    fn get_uint32(&self, v: &mut u32) -> bool {
        self.take::<4>().map(|b| *v = u32::from_le_bytes(b)).is_some()
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
}

fn save(h: &PropertyHolder) -> Vec<u8> {
    let o = VarOut::new();
    assert!(h.write(&*o));
    let bytes = o.buf.borrow().clone();
    bytes
}

fn load(h: &PropertyHolder, bytes: &[u8]) -> Result<(), crate::load_save_help::LoadError> {
    h.read_checked(&*VarIn::new(bytes.to_vec()))
}

#[test]
fn variant_data_is_send_and_sync_plain_data() {
    assert_send_sync::<VariantData>();
    assert_eq!(VariantData::default(), VariantData { vtype: 0, count: 0, arr: Vec::new() });
}

/// Behaviour: a stored array reads back element for element, and the void getter returns the raw bytes clamped to the count.
#[test]
fn array_setters_and_getters_round_trip_without_raw_copies() {
    let v = VariantCom::new();
    let src = [1.5f32, -2.0, 3.25];
    v.ref_float32_2(src.as_ptr(), 3);
    assert_eq!(v.arr_vec::<f32>(), src.to_vec());
    // Same type and count again: copied in place.
    let src2 = [9.0f32, 8.0, 7.0];
    v.ref_float32_2(src2.as_ptr(), 3);
    assert_eq!(v.arr_vec::<f32>(), src2.to_vec());
    // A void array of 11 bytes (not a multiple of 8): the tail of the last word stays zero.
    let bytes: Vec<u8> = (1..=11).collect();
    v.set_val_void(bytes.as_ptr().cast(), 11);
    let mut out = [0u8; 16];
    let mut n = 16u32;
    assert!(v.get_val_void(out.as_mut_ptr().cast(), &mut n));
    assert_eq!(n, 11);
    assert_eq!(&out[..11], &bytes[..]);
    assert_eq!(&out[11..], &[0; 5]);
}

#[test]
fn holder_save_load_save_is_byte_identical() {
    let h = PropertyHolder::new();
    h.add_property_u32(30, 300, false);
    h.add_property_u32(10, 100, false);
    let first = save(&h);
    // Version 2, count 2, then (id, id, mark, value) per property, ordered by id.
    assert_eq!(first.len(), 2 + 4 + 2 * 16);
    let h2 = PropertyHolder::new();
    assert_eq!(load(&h2, &first), Ok(()));
    let mut v = 0;
    assert!(h2.get_property_u32(30, &mut v) && v == 300);
    assert!(h2.get_property_u32(10, &mut v) && v == 100);
    assert_eq!(save(&h2), first);
}

#[test]
fn holder_read_reports_the_load_error() {
    use crate::load_save_help::LoadError;
    let h = PropertyHolder::new();
    // Wrong version.
    assert_eq!(load(&h, &3u16.to_le_bytes()), Err(LoadError::UnsupportedVersion { expected: 2, got: 3 }));
    // Oversized count.
    let mut b = 2u16.to_le_bytes().to_vec();
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(load(&h, &b), Err(LoadError::CountExceedsLimit { count: u32::MAX, .. })));
    // Truncated: one property announced, none supplied.
    let mut b = 2u16.to_le_bytes().to_vec();
    b.extend_from_slice(&1u32.to_le_bytes());
    assert_eq!(load(&h, &b), Err(LoadError::StreamError));
    assert!(h.properties.borrow().is_empty());
    // The bool boundary collapses to false without panicking.
    assert!(!h.read(&*VarIn::new(b)));
}
