//! Binary mode: the record starts with the "EQZB1###" header, then a zero cohort key, the property count, and for each property its ID, a kind byte of 0, and its DB variant. Reading the record back yields the same properties. The record is a byte buffer, written by the helper below using `av_testkit::dat::BytesRecord`.
use super::*;
use av_iface::FakePersistDBSerialRecord;
use av_testkit::dat::BytesRecord;
use std::cell::RefCell;

/// The `SetField`* slots `SerialWrite` uses, little-endian like the game's records. The variant is
/// `SetFieldVariant`'s scalar form for a `VariantValue` uint32 (variant type 6 -> DB type 3).
#[derive(Default)]
struct Writer(RefCell<Vec<u8>>);
impl Writer {
    fn put(&self, v: u32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
}
impl Object for Writer {}
impl FakePersistDBSerialRecord for Writer {
    fn set_field_uint8_array(&self, src: &[u8]) -> bool {
        self.0.borrow_mut().extend_from_slice(src);
        true
    }
    fn set_field_uint8(&self, v: u8) -> bool {
        self.0.borrow_mut().push(v);
        true
    }
    fn set_field_uint32(&self, v: u32) -> bool {
        self.put(v)
    }
    fn set_field_res_key(&self, k: &PersistResourceKey) -> bool {
        [k.type_id, k.group_id, k.instance_id].iter().all(|&v| self.put(v))
    }
    fn set_field_variant(&self, v: &dyn VariantInterface) -> bool {
        assert_eq!(v.get_type(), 6, "only uint32 variants in this test");
        self.put(3) && self.put(v.get_val_uint32_2())
    }
}

const KEY: PersistResourceKey = PersistResourceKey { type_id: EXEMPLAR_RESOURCE_TYPE, group_id: 1, instance_id: 2 };

fn exemplar() -> Rc<ResExemplar> {
    let ex = ResExemplar::new();
    ex.key.set(KEY);
    ex
}

fn add_u32(ex: &ResExemplar, id: u32, value: u32) {
    let p = Property::new(id).into_rc();
    p.set_property_value(&*VariantCom::from_uint32(value).into_rc());
    let p: Rc<dyn PropertyInterface> = p;
    PropertyHolderInterface::add_property(ex, Some(&p), false);
}

#[test]
fn binary_serial_write_then_read_round_trips() {
    let src = exemplar();
    add_u32(&src, 0x10, 0xdead_beef);
    add_u32(&src, 0x20, 7);
    let w = Writer::default();
    let mut f = ResExemplarFactory::new();
    f.set_write_mode(false);
    assert!(f.serial_write(&src, &w));
    let bytes = w.0.into_inner();

    let mut want = HEADER_BINARY.to_vec();
    for v in [0u32, 0, 0, 2, 0x10] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    want.push(0);
    for v in [3u32, 0xdead_beef, 0x20] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    want.push(0);
    for v in [3u32, 7] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(bytes, want);

    let dst = exemplar();
    let rec = BytesRecord::with_variants(KEY, bytes, || VariantCom::new().into_rc());
    assert!(ResExemplarFactory::new().serial_read(&dst, &*rec));
    let mut v = 0u32;
    assert!(PropertyHolderInterface::get_property_u32(&*dst, 0x10, &mut v));
    assert_eq!(v, 0xdead_beef);
    assert!(PropertyHolderInterface::get_property_u32(&*dst, 0x20, &mut v));
    assert_eq!(v, 7);
    assert!(!PropertyHolderInterface::has_property(&*dst, 0x30));
}

/// The constructor starts in text mode, writing the "EQZT1###\r\n" header followed by `WriteEntry` lines. A property without a readable name is written as "unknown".
#[test]
fn serial_write_defaults_to_text() {
    let src = exemplar();
    add_u32(&src, 0x10, 0xdead_beef);
    let w = Writer::default();
    assert!(ResExemplarFactory::new().serial_write(&src, &w));
    let text = String::from_utf8(w.0.into_inner()).unwrap();
    assert!(text.starts_with("EQZT1###\r\nParentCohort="), "{text}");
    assert!(text.contains("PropCount=0x00000001\r\n"), "{text}");
    assert!(text.contains("0x00000010:{\"unknown\"}=Uint32:0:{0xdeadbeef}\r\n"), "{text}");
}

/// Both refuse a resource whose type is not the exemplar's (0x6534284a) before touching the record.
#[test]
fn serial_read_and_write_need_the_exemplar_type() {
    let ex = ResExemplar::new();
    let w = Writer::default();
    assert!(!ResExemplarFactory::new().serial_write(&ex, &w));
    assert!(w.0.borrow().is_empty());
    let rec = BytesRecord::new(KEY, HEADER_BINARY.to_vec());
    assert!(!ResExemplarFactory::new().serial_read(&ex, &*rec));
}

/// A header that is neither "EQZB" nor "EQZT" fails the read.
#[test]
fn serial_read_rejects_an_unknown_header() {
    let rec = BytesRecord::new(KEY, b"XXXX1###".to_vec());
    assert!(!ResExemplarFactory::new().serial_read(&exemplar(), &*rec));
}

/// A property count that the rest of the record cannot hold is rejected before anything is reserved.
#[test]
fn binary_read_rejects_impossible_property_count() {
    let mut bytes = HEADER_BINARY.to_vec();
    for v in [0u32, 0, 0, u32::MAX] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let rec = BytesRecord::with_variants(KEY, bytes, || VariantCom::new().into_rc());
    assert!(!ResExemplarFactory::new().serial_read(&exemplar(), &*rec));
}

/// The reservation is bounded whatever the stored count says.
#[test]
fn reserve_is_bounded() {
    let ex = exemplar();
    reserve(&ex, u32::MAX);
    assert!(ex.holder.properties_mut().capacity() <= 4096);
}
