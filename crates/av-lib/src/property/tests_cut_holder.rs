//! Reading a property holder from a record that ends before the properties it counts.
use super::*;

/// A stream over a record holding only the holder version and a property count; every later read fails and puts the
/// stream in error. It panics if the reader keeps asking long after that.
struct CutRecord {
    count: u32,
    count_read: Cell<bool>,
    reads_past_end: Cell<u32>,
}

impl CutRecord {
    fn past_end(&self) -> bool {
        let n = self.reads_past_end.get() + 1;
        assert!(n <= 16, "the reader goes on reading a cut record");
        self.reads_past_end.set(n);
        false
    }
}

impl framework::Object for CutRecord {}

impl IStream for CutRecord {
    fn skip(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_sint8(&self, _: &mut i8) -> bool {
        self.past_end()
    }
    fn get_uint8(&self, _: &mut u8) -> bool {
        self.past_end()
    }
    fn get_sint16(&self, _: &mut i16) -> bool {
        self.past_end()
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        *out = 2;
        true
    }
    fn get_sint32(&self, _: &mut i32) -> bool {
        self.past_end()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        // The first u32 is the property count; the record ends there.
        if !self.count_read.replace(true) {
            *out = self.count;
            return true;
        }
        self.past_end()
    }
    fn get_sint64(&self, _: &mut i64) -> bool {
        self.past_end()
    }
    fn get_uint64(&self, _: &mut u64) -> bool {
        self.past_end()
    }
    fn get_float32(&self, _: &mut f32) -> bool {
        self.past_end()
    }
    fn get_float64(&self, _: &mut f64) -> bool {
        self.past_end()
    }
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!()
    }
    fn get_gz_str(&self, _: &mut av_iface::EngineString) -> bool {
        unreachable!()
    }
    fn get_gz_serializable(&self, _: &dyn av_iface::Serializable) -> bool {
        unreachable!()
    }
    fn get_void(&self, _: &mut [u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        self.reads_past_end.get() != 0
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}

/// Behaviour: a holder record cut after a huge property count fails the read at the first property it cannot supply and
/// adds none. Why: the original writes the number of properties it holds; a count the record cannot supply is a broken
/// record.
#[test]
fn cut_holder_record_with_a_huge_count_fails_at_once() {
    let record = CutRecord { count: u32::MAX, count_read: Cell::new(false), reads_past_end: Cell::new(0) };
    let holder = PropertyHolder::new();
    assert!(!holder.read(&record));
    assert!(holder.properties.borrow().is_empty());
}
