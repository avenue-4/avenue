//! Checks the stream operators: each record is read with `>>` and written back with `<<` into a stream that logs every call. The output must match the recorded expected-output fixture, which `ORACLE_BLESS=1` regenerates.
use super::*;

/// OStream that prints each call as the driver's fake does.
struct Log(RefCell<String>);
impl Object for Log {
    fn by_id(self: std::rc::Rc<Self>, _iid: u32) -> Option<framework::DynObj> {
        None
    }
}
impl Log {
    fn put(&self, s: &str) -> bool {
        self.0.borrow_mut().push_str(s);
        true
    }
}
impl OStream for Log {
    fn flush(&self) {
        unreachable!()
    }
    fn set_sint8(&self, _: i8) -> bool {
        unreachable!()
    }
    fn set_uint8(&self, v: u8) -> bool {
        self.put(&format!(" u8 {v:02x}\n"))
    }
    fn set_sint16(&self, _: i16) -> bool {
        unreachable!()
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&format!(" u16 {v:04x}\n"))
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.put(&format!(" s32 {:08x}\n", v.cast_unsigned()))
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&format!(" u32 {v:08x}\n"))
    }
    fn set_sint64(&self, _: i64) -> bool {
        unreachable!()
    }
    fn set_uint64(&self, _: u64) -> bool {
        unreachable!()
    }
    fn set_float32(&self, v: f32) -> bool {
        self.put(&format!(" f32 {:08x}\n", v.to_bits()))
    }
    fn set_float64(&self, _: f64) -> bool {
        unreachable!()
    }
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let t = value.to_str().unwrap().to_owned();
        u32::from(self.put(&format!(" str \"{t}\"\n")))
    }
    fn set_gz_str(&self, _: &framework::string::EngineString) -> bool {
        unreachable!()
    }
    fn set_gz_serializable(&self, _: &dyn Serializable) -> bool {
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

/// Covers `Name`/`SetName` and `GetCLSID`.
#[test]
fn resource_identity() {
    let r = EffectsResource::new();
    EffectsResourceInterface::set_name(&*r, "effects");
    assert_eq!(EffectsResourceInterface::name(&*r), "effects");
    assert_eq!(r.get_gzclsid(), 0x2a51_18ad);
}

/// Checks `Write` on an empty resource holding one decal, one effect index entry and one binding. It should emit version 4, sub-versions 2/1/0/0, the six component counts, sub-versions 1/2, the index terminated by ("end", -1), the camera flag (0: no params), then the binding and sub-version 0 of the triggers. Reached via the slot-8 call in `SerialWrite`.
#[test]
fn write_sections_in_original_order() {
    let r = EffectsResource::new();
    {
        let mut st = r.collection.s.borrow_mut();
        st.decals.push(DecalDescription::default());
        st.effect_index.insert("smoke".to_string(), 7);
        st.bindings.push(("bind".to_string(), crate::effects_collection::EffectKey { low: 0x11, high: 0x22 }));
    }
    let decal = Log(RefCell::new(String::new()));
    write_decal_description(&decal, &DecalDescription::default());
    let log = Log(RefCell::new(String::new()));
    assert!(r.write(&log));
    let mut want = String::from(" u16 0004\n u16 0002\n u32 00000000\n u16 0001\n u32 00000001\n");
    want += &decal.0.borrow();
    want += " u16 0000\n u32 00000000\n u16 0000\n u32 00000000\n";
    for _ in 0..6 {
        want += " u32 00000000\n";
    }
    want += " u16 0001\n u32 00000000\n u16 0002\n u32 00000000\n";
    want += " str \"smoke\"\n u32 00000007\n str \"end\"\n u32 ffffffff\n u8 00\n";
    want += " u32 00000001\n str \"bind\"\n u32 00000011\n u32 00000022\n u16 0000\n u32 00000000\n";
    assert_eq!(*log.0.borrow(), want);
}

/// Write's camera branch: with the flag set the params follow the `SetUint8` 1.
#[test]
fn write_camera_params_when_flag_set() {
    let r = EffectsResource::new();
    r.collection.s.borrow_mut().camera_set = 1;
    let cam = Log(RefCell::new(String::new()));
    write_camera_params(&cam, &CameraParams::new());
    let log = Log(RefCell::new(String::new()));
    assert!(r.write(&log));
    let out = log.0.borrow();
    let tail = format!(" u8 01\n{} u32 00000000\n u16 0000\n u32 00000000\n", cam.0.borrow());
    assert!(out.ends_with(&tail), "{out}");
}
