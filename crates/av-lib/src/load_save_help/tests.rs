//! Each case runs on fake streams where every call is logged and reads are served from a queue, then prints the resulting objects. This port runs the same cases against the same fakes and must print exactly the expected text.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

#[derive(Default)]
struct Fake {
    q: RefCell<VecDeque<u64>>,
    log: RefCell<String>,
    /// The queue is a whole record: reading past it fails and puts the stream in error.
    ends: bool,
}

impl Fake {
    fn feed(&self, v: &[u64]) {
        *self.q.borrow_mut() = v.iter().copied().collect();
    }
    fn pop(&self) -> u64 {
        self.q.borrow_mut().pop_front().unwrap_or(0)
    }
    fn past_end(&self) -> bool {
        self.ends && self.q.borrow().is_empty()
    }
    /// A stream over a record holding exactly `v`.
    fn record(v: &[u64]) -> Fake {
        let f = Fake { ends: true, ..Fake::default() };
        f.feed(v);
        f
    }
    fn line(&self, l: &str) {
        let mut log = self.log.borrow_mut();
        log.push_str(l);
        log.push('\n');
    }
}

impl framework::Object for Fake {}

macro_rules! get {
    ($name:ident, $t:ty, $fmt:literal) => {
        // The macro is instantiated for every integer width: the queue holds u64 and the cast narrows it
        // to the field type on purpose.
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)]
        fn $name(&self, p: &mut $t) -> bool {
            if self.past_end() {
                return false;
            }
            *p = self.pop() as $t;
            self.line(&format!($fmt, p));
            true
        }
    };
}
macro_rules! set {
    ($name:ident, $t:ty) => {
        fn $name(&self, v: $t) -> bool {
            self.line(&format!("{} {}", stringify!($name), v));
            true
        }
    };
}

impl IStream for Fake {
    fn skip(&self, count: u32) -> bool {
        self.line(&format!("skip {count}"));
        true
    }
    get!(get_sint8, i8, "get_sint8 {}");
    get!(get_uint8, u8, "get_uint8 {}");
    get!(get_sint16, i16, "get_sint16 {}");
    get!(get_uint16, u16, "get_uint16 {}");
    get!(get_sint32, i32, "get_sint32 {}");
    get!(get_uint32, u32, "get_uint32 {}");
    get!(get_sint64, i64, "get_sint64 {}");
    get!(get_uint64, u64, "get_uint64 {}");
    fn get_float32(&self, p: &mut f32) -> bool {
        if self.past_end() {
            return false;
        }
        let b = self.pop().trunc::<u32>();
        *p = f32::from_bits(b);
        self.line(&format!("get_float32 {b:08x}"));
        true
    }
    fn get_float64(&self, p: &mut f64) -> bool {
        let b = self.pop();
        *p = f64::from_bits(b);
        self.line(&format!("get_float64 {b:016x}"));
        true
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
        assert!(self.ends, "only a record stream is asked for its error state");
        self.past_end()
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}

impl OStream for Fake {
    fn flush(&self) {
        self.line("flush");
    }
    set!(set_sint8, i8);
    set!(set_uint8, u8);
    set!(set_sint16, i16);
    set!(set_uint16, u16);
    set!(set_sint32, i32);
    set!(set_uint32, u32);
    set!(set_sint64, i64);
    set!(set_uint64, u64);
    fn set_float32(&self, v: f32) -> bool {
        self.line(&format!("set_float32 {:08x}", v.to_bits()));
        true
    }
    fn set_float64(&self, v: f64) -> bool {
        self.line(&format!("set_float64 {:016x}", v.to_bits()));
        true
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        unreachable!()
    }
    fn set_gz_str(&self, _: &av_iface::EngineString) -> bool {
        unreachable!()
    }
    fn set_gz_serializable(&self, _: &dyn av_iface::Serializable) -> bool {
        unreachable!()
    }
    fn set_void(&self, _: &[u8]) -> bool {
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

/// Behaviour: a random iterator whose count exceeds what the record holds keeps only the values read and fails. Why: the original reads the cells in order after the count; a corrupt count must not size the vector.
#[test]
fn random_iterator_count_past_the_record_fails_without_allocating() {
    let f = Fake::record(&[1, 1, 1, 0, 0, 3, 3, 16, 100_000, 7, 8]);
    let mut it = RandomIterator::default();
    assert!(!read_random_iterator(&f, &mut it));
    assert_eq!(it.cells, vec![7, 8]);
    assert!(it.cells.capacity() < 100);
}

/// Behaviour: a whole random iterator record loads and saves back value for value. Why: the original writes the fields in the order it reads them.
#[test]
fn random_iterator_valid_record_round_trips() {
    let f = Fake::record(&[1, 0, 1, 0, 0, 1, 1, 4, 3, 7, 8, 9, 10, 11, 12]);
    let mut it = RandomIterator { cells: vec![1, 2, 3, 4, 5], ..RandomIterator::default() };
    assert!(read_random_iterator(&f, &mut it));
    assert_eq!(it.cells, vec![7, 8, 9]);
    assert_eq!((it.counter_30, it.current, it.step), (10, 11, 12));
    f.log.borrow_mut().clear();
    write_random_iterator(&f, &it);
    let written: Vec<String> =
        f.log.borrow().lines().map(|l| l.rsplit(' ').next().unwrap_or_default().to_owned()).collect();
    assert_eq!(written, ["1", "0", "1", "0", "0", "1", "1", "4", "3", "7", "8", "9", "10", "11", "12"]);
}

/// Behaviour: a vector whose count exceeds what the record holds ends at the last value read and fails. Why: the original reads one value per counted element; a corrupt count must not size the vector.
#[test]
fn vector_count_past_the_record_fails_without_allocating() {
    let mut bytes = vec![9u8];
    assert!(!read_vec_u8(&Fake::record(&[500_000, 5]), &mut bytes));
    assert_eq!(bytes, vec![5]);
    assert!(bytes.capacity() < 100);
    let mut words = Vec::new();
    assert!(!read_vec_u32(&Fake::record(&[500_000, 5, 6]), &mut words));
    assert_eq!(words, vec![5, 6]);
    let mut floats = Vec::new();
    assert!(!read_vec_f32(&Fake::record(&[500_000]), &mut floats));
    assert!(floats.is_empty());
}

/// Behaviour: an occupant list whose count exceeds what the record holds stops when the stream is in error. Why: no occupant can be read past the end of the record.
#[test]
fn occupant_list_count_past_the_record_stops_on_stream_error() {
    let mut list: Vec<Option<Rc<dyn OccupantInterface>>> = Vec::new();
    assert!(!read_occupant_list(&Fake::record(&[500_000]), &mut list));
    assert!(list.is_empty());
}

/// For occupant lists on the paths that do not yet use the serializable read/write (still pending), a count of 0 or a count above 9999999 reads only the count and leaves the list cleared.
/// The writer stores the list size as a uint32.
#[test]
fn occupant_list_count_paths() {
    for count in [0u64, 10_000_000, u64::from(u32::MAX)] {
        let f = Fake::default();
        f.feed(&[count]);
        let mut list: Vec<Option<Rc<dyn OccupantInterface>>> = vec![None, None];
        read_occupant_list(&f, &mut list);
        assert!(list.is_empty());
        assert_eq!(*f.log.borrow(), format!("get_uint32 {count}\n"));
    }
    assert_eq!(MAX_OCCUPANT_LIST_COUNT, 0x98967f);
    let f = Fake::default();
    write_occupant_list(&f, &[]);
    assert_eq!(*f.log.borrow(), "set_uint32 0\n");
}

/// Walks the iterator the way the simulators do (`current = (current + step) % n`) and returns how often each cell is hit.
fn walk_counts(side: i32) -> (RandomIterator, Vec<u8>) {
    let mut it = RandomIterator {
        flags: 1,
        rect: IntRect { left: 0, top: 0, right: side - 1, bottom: side - 1 },
        ..Default::default()
    };
    it.reset(false);
    let n = (side * side) as usize;
    let mut seen = vec![0u8; n];
    let mut cur = it.current;
    for _ in 0..n {
        seen[cur as usize] += 1;
        cur = (cur + it.step) % it.modulus;
    }
    (it, seen)
}

#[test]
fn random_iterator_256_keeps_table_stride_and_visits_all() {
    let (it, seen) = walk_counts(256);
    assert_eq!(it.modulus, 65_536);
    assert_eq!(it.step, 17_431, "vanilla 256x256 keeps the original prime table step");
    assert!(seen.iter().all(|&c| c == 1));
}

#[test]
fn random_iterator_512_does_not_panic_and_visits_every_cell_once() {
    let (it, seen) = walk_counts(512);
    assert_eq!(it.modulus, 262_144);
    assert!(it.step > 0);
    assert!(seen.iter().all(|&c| c == 1));
}

#[test]
fn random_iterator_257_vertex_grid_keeps_the_vanilla_table_stride() {
    let (it, seen) = walk_counts(257);
    assert_eq!(it.modulus, 66_049);
    assert_eq!(it.step, 17_431, "n between 65537 and 130443 still uses the original prime table");
    assert!(seen.iter().all(|&c| c == 1));
}

#[test]
fn random_iterator_512_uses_the_coprime_stride() {
    let (it, _) = walk_counts(512);
    assert_eq!(it.modulus, 262_144);
    assert_eq!(it.step, 65_537, "first value >= n/4 coprime with n");
}
