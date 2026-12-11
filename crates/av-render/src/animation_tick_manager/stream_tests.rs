//! Exercises the write and read paths over an in-memory stream pair. One test double answers the interface lookup for the segment output and input stream interfaces, so the gzip serialization helpers reach it the same way they reach real segment streams.
use super::*;
use av_iface::{
    DBSegmentIStreamInterface, DBSegmentInterface, DBSegmentOStreamInterface, EngineString, PersistDBSerialRecord,
    PersistResourceKey, VariantInterface,
};
use std::collections::VecDeque;

struct Pipe {
    me: Weak<Pipe>,
    q: RefCell<VecDeque<u32>>,
    objs: RefCell<VecDeque<Option<Rc<dyn Serializable>>>>,
}
impl Object for Pipe {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        let me = std::rc::Rc::clone(&self);
        match iid {
            0x6999_a8fb => Some(framework::answer!(dyn DBSegmentOStreamInterface, me)),
            0x4999_a8f5 => Some(framework::answer!(dyn DBSegmentIStreamInterface, me)),
            _ => None,
        }
    }
}
impl Serializable for Pipe {
    fn write(&self, _: &dyn OStream) -> bool {
        unreachable!()
    }
    fn read(&self, _: &dyn IStream) -> bool {
        unreachable!()
    }
    fn get_gzclsid(&self) -> u32 {
        unreachable!()
    }
}
impl OStream for Pipe {
    /// The pipe itself, viewed as a segment output stream through its self handle.
    fn as_db_segment_o_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentOStreamInterface>> {
        Some(self.me.upgrade()? as Rc<dyn DBSegmentOStreamInterface>)
    }
    fn flush(&self) {
        unreachable!("IGZOStream::flush")
    }
    fn set_sint8(&self, _a0: i8) -> bool {
        true
    }
    fn set_uint8(&self, _a0: u8) -> bool {
        true
    }
    fn set_sint16(&self, _a0: i16) -> bool {
        unreachable!("IGZOStream::set_sint16")
    }
    fn set_uint16(&self, uint16_value: u16) -> bool {
        self.q.borrow_mut().push_back(u32::from(uint16_value));
        true
    }
    fn set_sint32(&self, _a0: i32) -> bool {
        true
    }
    fn set_uint32(&self, uint32_value: u32) -> bool {
        self.q.borrow_mut().push_back(uint32_value);
        true
    }
    fn set_sint64(&self, _a0: i64) -> bool {
        unreachable!("IGZOStream::set_sint64")
    }
    fn set_uint64(&self, _a0: u64) -> bool {
        true
    }
    fn set_float32(&self, _a0: f32) -> bool {
        true
    }
    fn set_float64(&self, _a0: f64) -> bool {
        unreachable!("IGZOStream::set_float64")
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        unreachable!("IGZOStream::set_rz_char_str")
    }
    fn set_gz_str(&self, _a0: &EngineString) -> bool {
        unreachable!("IGZOStream::set_gz_str")
    }
    fn set_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("IGZOStream::set_gz_serializable")
    }
    fn set_void(&self, _: &[u8]) -> bool {
        unreachable!("IGZOStream::set_void")
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("IGZOStream::set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("IGZOStream::get_user_data")
    }
}

impl IStream for Pipe {
    /// The pipe itself, viewed as a segment input stream through its self handle.
    fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
        Some(self.me.upgrade()? as Rc<dyn DBSegmentIStreamInterface>)
    }
    fn skip(&self, _a0: u32) -> bool {
        unreachable!("IGZIStream::skip")
    }
    fn get_sint8(&self, _a0: &mut i8) -> bool {
        unreachable!()
    }
    fn get_uint8(&self, _a0: &mut u8) -> bool {
        unreachable!()
    }
    fn get_sint16(&self, _a0: &mut i16) -> bool {
        unreachable!("IGZIStream::get_sint16")
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        *out = self.q.borrow_mut().pop_front().unwrap().trunc::<u16>();
        true
    }
    fn get_sint32(&self, _a0: &mut i32) -> bool {
        unreachable!()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        *out = self.q.borrow_mut().pop_front().unwrap();
        true
    }
    fn get_sint64(&self, _a0: &mut i64) -> bool {
        unreachable!("IGZIStream::get_sint64")
    }
    fn get_uint64(&self, _a0: &mut u64) -> bool {
        unreachable!()
    }
    fn get_float32(&self, _a0: &mut f32) -> bool {
        unreachable!()
    }
    fn get_float64(&self, _a0: &mut f64) -> bool {
        unreachable!("IGZIStream::get_float64")
    }
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!("IGZIStream::get_rz_char_str")
    }
    fn get_gz_str(&self, _a0: &mut EngineString) -> bool {
        unreachable!("IGZIStream::get_gz_str")
    }
    fn get_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("IGZIStream::get_gz_serializable")
    }
    fn get_void(&self, _: &mut [u8]) -> bool {
        unreachable!("IGZIStream::get_void")
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("IGZIStream::set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("IGZIStream::get_user_data")
    }
}

impl DBSegmentOStreamInterface for Pipe {
    fn flush(&self) {
        unreachable!("ISC4DBSegmentOStream::flush")
    }
    fn set_sint8(&self, _a0: i8) -> bool {
        true
    }
    fn set_uint8(&self, _a0: u8) -> bool {
        true
    }
    fn set_sint16(&self, _a0: i16) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_sint16")
    }
    fn set_uint16(&self, uint16_value: u16) -> bool {
        self.q.borrow_mut().push_back(u32::from(uint16_value));
        true
    }
    fn set_sint32(&self, _a0: i32) -> bool {
        true
    }
    fn set_uint32(&self, uint32_value: u32) -> bool {
        self.q.borrow_mut().push_back(uint32_value);
        true
    }
    fn set_sint64(&self, _a0: i64) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_sint64")
    }
    fn set_uint64(&self, _a0: u64) -> bool {
        true
    }
    fn set_float32(&self, _a0: f32) -> bool {
        true
    }
    fn set_float64(&self, _a0: f64) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_float64")
    }
    fn set_rz_char_str(&self, _a0: &str) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_rz_char_str")
    }
    fn set_gz_str(&self, _a0: &EngineString) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_gz_str")
    }
    fn set_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_gz_serializable")
    }
    fn set_void(&self, _a0: &[u8]) -> bool {
        unreachable!("ISC4DBSegmentOStream::set_void")
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("ISC4DBSegmentOStream::set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("ISC4DBSegmentOStream::get_user_data")
    }
    fn open(&self, _a0: Option<&Rc<dyn DBSegmentInterface>>, _a1: &PersistResourceKey, _a2: bool) -> bool {
        unreachable!("ISC4DBSegmentOStream::open")
    }
    fn close(&self) -> bool {
        unreachable!("ISC4DBSegmentOStream::close")
    }
    fn is_open(&self) -> bool {
        unreachable!("ISC4DBSegmentOStream::is_open")
    }
    fn get_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        unreachable!("ISC4DBSegmentOStream::get_record")
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        unreachable!("ISC4DBSegmentOStream::get_segment")
    }
    fn write_gz_serializable(&self, serializable_obj: Option<&Rc<dyn Serializable>>) -> bool {
        self.objs.borrow_mut().push_back(serializable_obj.cloned());
        true
    }
    fn write_res_key(&self, _a0: &PersistResourceKey) -> bool {
        unreachable!("ISC4DBSegmentOStream::write_res_key")
    }
    fn write_variant(&self, _a0: &dyn VariantInterface) -> bool {
        unreachable!("ISC4DBSegmentOStream::write_variant")
    }
}

impl DBSegmentIStreamInterface for Pipe {
    fn skip(&self, _a0: u32) -> bool {
        unreachable!("ISC4DBSegmentIStream::skip")
    }
    fn get_sint8(&self, _a0: &mut i8) -> bool {
        unreachable!()
    }
    fn get_uint8(&self, _a0: &mut u8) -> bool {
        unreachable!()
    }
    fn get_sint16(&self, _a0: &mut i16) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_sint16")
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        *out = self.q.borrow_mut().pop_front().unwrap().trunc::<u16>();
        true
    }
    fn get_sint32(&self, _a0: &mut i32) -> bool {
        unreachable!()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        *out = self.q.borrow_mut().pop_front().unwrap();
        true
    }
    fn get_sint64(&self, _a0: &mut i64) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_sint64")
    }
    fn get_uint64(&self, _a0: &mut u64) -> bool {
        unreachable!()
    }
    fn get_float32(&self, _a0: &mut f32) -> bool {
        unreachable!()
    }
    fn get_float64(&self, _a0: &mut f64) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_float64")
    }
    fn get_rz_char_str(&self, _a0: &mut [u8]) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_rz_char_str")
    }
    fn get_gz_str(&self, _a0: &mut EngineString) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_gz_str")
    }
    fn get_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_gz_serializable")
    }
    fn get_void(&self, _a0: &mut [u8]) -> bool {
        unreachable!("ISC4DBSegmentIStream::get_void")
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("ISC4DBSegmentIStream::set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("ISC4DBSegmentIStream::get_user_data")
    }
    fn open(&self, _a0: Option<&Rc<dyn DBSegmentInterface>>, _a1: &PersistResourceKey) -> bool {
        unreachable!("ISC4DBSegmentIStream::open")
    }
    fn close(&self) -> bool {
        unreachable!("ISC4DBSegmentIStream::close")
    }
    fn is_open(&self) -> bool {
        unreachable!("ISC4DBSegmentIStream::is_open")
    }
    fn get_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        unreachable!("ISC4DBSegmentIStream::get_record")
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        unreachable!("ISC4DBSegmentIStream::get_segment")
    }
    fn read_gz_serializable(&self, out_serializable: &mut Option<Rc<dyn Serializable>>, _a1: bool) -> bool {
        *out_serializable = self.objs.borrow_mut().pop_front().unwrap();
        true
    }
    fn read_res_key(&self, _a0: &mut PersistResourceKey) -> bool {
        unreachable!("ISC4DBSegmentIStream::read_res_key")
    }
    fn read_variant(&self, _a0: &dyn VariantInterface) -> bool {
        unreachable!("ISC4DBSegmentIStream::read_variant")
    }
}

/// A COM target that is a Serializable.
struct SerTarget {
    me: Weak<SerTarget>,
    clsid: u32,
}
impl Object for SerTarget {
    framework::interfaces! { SerTarget { dyn Serializable, dyn MessageTarget2Interface } }
}
impl Serializable for SerTarget {
    fn write(&self, _: &dyn OStream) -> bool {
        true
    }
    fn read(&self, _: &dyn IStream) -> bool {
        true
    }
    fn get_gzclsid(&self) -> u32 {
        self.clsid
    }
}
impl MessageTarget2Interface for SerTarget {
    fn do_message(&self, _: &MessageRef) -> bool {
        true
    }
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn Object>)
    }
}
/// A COM object that is NOT serializable: `IsSerializable` is false, a null object goes out.
struct PlainCom;
impl Object for PlainCom {}
impl MessageTarget2Interface for PlainCom {
    fn do_message(&self, _: &MessageRef) -> bool {
        true
    }
    // as_unknown: the default (no self handle to hand out the Object's `Rc` from `&self`)
}
/// Not a COM object (default `as_unknown)`: also a null object.
struct NoCom;
impl MessageTarget2Interface for NoCom {
    fn do_message(&self, _: &MessageRef) -> bool {
        true
    }
}

fn pipe() -> Rc<Pipe> {
    Rc::new_cyclic(|me| Pipe { me: me.clone(), q: RefCell::new(VecDeque::new()), objs: RefCell::new(VecDeque::new()) })
}
fn ser(clsid: u32) -> Rc<SerTarget> {
    Rc::new_cyclic(|me| SerTarget { me: me.clone(), clsid })
}

#[test]
fn write_emits_serializable_targets_and_nulls_for_the_rest() {
    let m = AnimationTickManager::new();
    let a: TargetRef = ser(0xa1);
    let plain: TargetRef = Rc::new(PlainCom);
    let nocom: TargetRef = Rc::new(NoCom);
    {
        let mut st = m.st.borrow_mut();
        st.add_to_band(0, a);
        st.add_to_band(2, plain);
        st.add_to_band(2, nocom);
    }
    let p = pipe();
    assert!(m.write_stream(&*p as &dyn OStream));
    assert_eq!(p.q.borrow().iter().copied().collect::<Vec<_>>(), vec![1, 1, 0, 2, 0]);
    let objs = p.objs.borrow();
    assert_eq!(objs.len(), 3);
    assert_eq!(objs[0].as_ref().map(|o| o.get_gzclsid()), Some(0xa1));
    assert!(objs[1].is_none() && objs[2].is_none());
}

#[test]
fn written_targets_round_trip_through_read() {
    let m = AnimationTickManager::new();
    let a = ser(0xa1);
    let a_ref: TargetRef = a.clone();
    m.st.borrow_mut().add_to_band(1, a_ref);
    let p = pipe();
    assert!(m.write_stream(&*p as &dyn OStream));
    let m2 = AnimationTickManager::new();
    assert!(m2.read_stream(&*p as &dyn IStream));
    // The original puts the j-th object of each bucket in bucket j: object 0 lands in bucket 0.
    let st = m2.st.borrow();
    assert_eq!(st.buckets[0].len(), 1);
    let t = st.buckets[0].iter().next().unwrap();
    assert_eq!(Rc::as_ptr(t).cast::<()>(), Rc::as_ptr(&a).cast::<()>());
    assert!(st.buckets[1].is_empty());
}
