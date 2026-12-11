//! The fixture comes from a reference driver that builds the hour clock with the sound-system flag cleared and the tick source pinned to a fixed value. The Rust code prints the same text through the same steps.
use super::*;
use std::cell::Cell;

// In-memory byte streams (little-endian, like DBSegment*Stream) only for the tests.
macro_rules! bad {
    ($($name:ident($($a:ty),*) -> $r:ty;)*) => {
        $(fn $name(&self, $(_: $a),*) -> $r { unreachable!() })*
    };
}
macro_rules! unk {
    ($t:ty) => {
        impl Object for $t {}
    };
}
struct MemO(RefCell<Vec<u8>>);
unk!(MemO);
impl OStream for MemO {
    fn set_uint16(&self, v: u16) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_float32(&self, v: f32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn get_error(&self) -> bool {
        false
    }
    bad! {
        flush() -> ();
        set_sint8(i8) -> bool;
        set_uint8(u8) -> bool;
        set_sint16(i16) -> bool;
        set_sint64(i64) -> bool;
        set_uint64(u64) -> bool;
        set_float64(f64) -> bool;
        set_rz_char_str(&std::ffi::CStr) -> u32;
        set_gz_str(&framework::EngineString) -> bool;
        set_gz_serializable(&dyn Serializable) -> bool;
        set_void(&[u8]) -> bool;
        set_user_data(Option<&Rc<dyn av_iface::VariantInterface>>) -> ();
        get_user_data() -> Option<Rc<dyn av_iface::VariantInterface>>;
    }
}
struct MemI(Vec<u8>, Cell<usize>);
unk!(MemI);
impl MemI {
    fn take<const N: usize>(&self) -> [u8; N] {
        let p = self.1.get();
        self.1.set(p + N);
        self.0[p..p + N].try_into().unwrap()
    }
}
impl IStream for MemI {
    fn get_uint8(&self, v: &mut u8) -> bool {
        *v = self.take::<1>()[0];
        true
    }
    fn get_uint16(&self, v: &mut u16) -> bool {
        *v = u16::from_le_bytes(self.take());
        true
    }
    fn get_sint32(&self, v: &mut i32) -> bool {
        *v = i32::from_le_bytes(self.take());
        true
    }
    fn get_uint32(&self, v: &mut u32) -> bool {
        *v = u32::from_le_bytes(self.take());
        true
    }
    fn get_uint64(&self, v: &mut u64) -> bool {
        *v = u64::from_le_bytes(self.take());
        true
    }
    fn get_float32(&self, v: &mut f32) -> bool {
        *v = f32::from_le_bytes(self.take());
        true
    }
    fn get_error(&self) -> bool {
        self.1.get() != self.0.len()
    }
    bad! {
        skip(u32) -> bool;
        get_sint8(&mut i8) -> bool;
        get_sint16(&mut i16) -> bool;
        get_sint64(&mut i64) -> bool;
        get_float64(&mut f64) -> bool;
        get_rz_char_str(&mut [u8]) -> u32;
        get_gz_str(&mut framework::EngineString) -> bool;
        get_gz_serializable(&dyn Serializable) -> bool;
        get_void(&mut [u8]) -> bool;
        set_user_data(Option<&Rc<dyn av_iface::VariantInterface>>) -> ();
        get_user_data() -> Option<Rc<dyn av_iface::VariantInterface>>;
    }
}

/// Write and Read handle fields in the save-format order: version 2 is current. When `version <= 1`, a timer block of (u8, u64, u8) sits in the middle of the layout.
#[test]
fn write_read_order() {
    let c = TwentyFourHourClock::new();
    c.set_s_pause_count(3);
    c.set_s_magnification(250.0);
    c.set_s_magnification_max(1500.0);
    c.set_s_time_percentage(12345);
    c.set_s_event_hours([19, 6]);
    let s = MemO(RefCell::new(Vec::new()));
    assert!(Serializable::write(&*c, &s));
    let bytes = s.0.borrow().clone();
    let mut want = Vec::new();
    want.extend_from_slice(&2u16.to_le_bytes());
    want.extend_from_slice(&3i32.to_le_bytes());
    want.extend_from_slice(&250f32.to_le_bytes());
    want.extend_from_slice(&1500f32.to_le_bytes());
    for u in [12345u32, 19, 6] {
        want.extend_from_slice(&u.to_le_bytes());
    }
    assert_eq!(bytes, want);
    let d = TwentyFourHourClock::new();
    assert!(Serializable::read(&*d, &MemI(want.clone(), Cell::new(0))));
    assert_eq!((d.s_pause_count(), d.s_magnification(), d.s_magnification_max()), (3, 250.0, 1500.0));
    assert_eq!((d.s_time_percentage(), d.s_event_hours(), d.s_magnification_min()), (12345, [19, 6], 0.05));
    // Version 1: the timer field is read and discarded.
    let mut old_layout = want[..18].to_vec();
    old_layout[0] = 1;
    old_layout.push(4);
    old_layout.extend_from_slice(&777u64.to_le_bytes());
    old_layout.push(1);
    old_layout.extend_from_slice(&want[18..]);
    let e = TwentyFourHourClock::new();
    assert!(Serializable::read(&*e, &MemI(old_layout, Cell::new(0))));
    assert_eq!((e.s_time_percentage(), e.s_event_hours()), (12345, [19, 6]));
}
