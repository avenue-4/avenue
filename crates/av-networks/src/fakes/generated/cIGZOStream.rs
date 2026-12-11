// Generated fake of the OStream interface, produced by the fake generator script.
// Records calls and returns canned values.
// Use: `let f = FakeOStream::new("label");`
crate::fakes::recording_fake! {
    mod fake_cigzostream; struct FakeOStream: dyn av_iface::gz::OStream;
    uses { use av_iface::*; use av_iface::gz::*; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Flush", "SetSint8", "SetUint8", "SetSint16", "SetUint16", "SetSint32", "SetUint32", "SetSint64", "SetUint64", "SetFloat32", "SetFloat64", "SetRZCharStr", "SetGZStr", "SetGZSerializable", "SetVoid", "GetError", "SetUserData", "GetUserData", "Open", "Close", "IsOpen", "GetRecord", "GetSegment", "WriteGZSerializable", "WriteResKey", "WriteVariant"];
    iid Some(0xc51b11cb);
    impl av_iface::gz::OStream {
        3 fn flush() [];
        4 fn set_sint8(p0: i8) -> bool [Arg::Int(p0 as u64, 1)] |v| v.int() as u8 != 0;
        5 fn set_uint8(p0: u8) -> bool [Arg::Int(u64::from(p0), 1)] |v| v.int() as u8 != 0;
        6 fn set_sint16(p0: i16) -> bool [Arg::Int(p0 as u64, 2)] |v| v.int() as u8 != 0;
        7 fn set_uint16(p0: u16) -> bool [Arg::Int(u64::from(p0), 2)] |v| v.int() as u8 != 0;
        8 fn set_sint32(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        9 fn set_uint32(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        10 fn set_sint64(p0: i64) -> bool [Arg::Int(p0 as u64, 8)] |v| v.int() as u8 != 0;
        11 fn set_uint64(p0: u64) -> bool [Arg::Int(p0 as u64, 8)] |v| v.int() as u8 != 0;
        12 fn set_float32(p0: f32) -> bool [Arg::F32(p0)] |v| v.int() as u8 != 0;
        13 fn set_float64(p0: f64) -> bool [Arg::F64(p0)] |v| v.int() as u8 != 0;
        14 fn set_rz_char_str(p0: &std::ffi::CStr) -> u32 [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u32;
        15 fn set_gz_str(p0: &EngineString) -> bool [Arg::Ref(crate::fakes::addr(p0), p0)] |v| v.int() as u8 != 0;
        16 fn set_gz_serializable(p0: &dyn Serializable) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        17 fn set_void(p0: &[u8]) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(p0.len() as u64, 4)] |v| v.int() as u8 != 0;
        18 fn get_error() -> bool [] |v| v.int() as u8 != 0;
        19 fn set_user_data(p0: Option<&Rc<dyn VariantInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        20 fn get_user_data() -> Option<Rc<dyn VariantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn VariantInterface>>::new(v)).value();
        raw {
            fn as_db_segment_o_stream(&self) -> Option<Rc<dyn av_iface::DBSegmentOStreamInterface>> { ::framework::Object::by_id(self.me.upgrade()?, 0x6999a8fb)?.role::<dyn av_iface::DBSegmentOStreamInterface>() }
        }
    }
}
