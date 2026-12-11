//! The byte-vector reader of the trip-data record on broken records.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

/// A stream over a record holding one 32-bit count and then `bytes`; reading past it fails.
struct Record {
    count: u32,
    bytes: RefCell<VecDeque<u8>>,
}

impl Record {
    fn new(count: u32, bytes: &[u8]) -> Record {
        Record { count, bytes: RefCell::new(bytes.iter().copied().collect()) }
    }
}

impl Object for Record {}

macro_rules! unused {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&self, _: $t) -> bool {
            unreachable!()
        })*
    };
}

impl IStream for Record {
    fn get_uint32(&self, out: &mut u32) -> bool {
        *out = self.count;
        true
    }
    fn get_uint8(&self, out: &mut u8) -> bool {
        let next = self.bytes.borrow_mut().pop_front();
        if let Some(b) = next {
            *out = b;
        }
        next.is_some()
    }
    unused!(
        skip: u32,
        get_sint8: &mut i8,
        get_sint16: &mut i16,
        get_uint16: &mut u16,
        get_sint32: &mut i32,
        get_sint64: &mut i64,
        get_uint64: &mut u64,
        get_float32: &mut f32,
        get_float64: &mut f64,
        get_gz_str: &mut EngineString,
        get_gz_serializable: &dyn Serializable,
        get_void: &mut [u8]
    );
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        unreachable!()
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}

/// Behaviour: a byte vector the record cannot supply keeps the bytes read and fails, without sizing the vector from the count. Why: the original writes one byte per counted element, so such a count is a broken record.
#[test]
fn short_record_keeps_the_bytes_read() {
    let mut v = vec![9u8; 4];
    assert!(!read_vec_u8(&Record::new(500_000, &[1, 2]), &mut v));
    assert_eq!(v, [1, 2]);
    assert!(v.capacity() < 100);
}

/// Behaviour: a count above 999,999 is refused and the vector is left as it was. Why: the original's vector reader rejects such a count before reading any element.
#[test]
fn refused_count_leaves_the_vector() {
    let mut v = vec![9u8; 4];
    assert!(!read_vec_u8(&Record::new(1_000_000, &[1, 2]), &mut v));
    assert_eq!(v, [9; 4]);
}
