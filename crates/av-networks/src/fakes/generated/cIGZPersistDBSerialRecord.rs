// Test fake of the `PersistDBSerialRecord` interface: it records each call to a log and returns preconfigured values.
// Usage: `let f = FakePersistDBSerialRecord::new("label");`
// `get_field_void` takes two arguments here but none in the reference interface, so its log differs from the reference.
// Every typed array setter (`set_field_uint8_array` through `set_field_float64_array`) takes one argument here, while the reference takes a data pointer plus an element count, so their logs differ.
// `set_field_void` takes one argument here but none in the reference interface, so its log differs.
// `set_size` takes one argument here but none in the reference interface, so its log differs.
crate::fakes::recording_fake! {
    mod fake_cigzpersistdbserialrecord; struct FakePersistDBSerialRecord: dyn av_iface::gz::PersistDBSerialRecord;
    uses { use av_iface::*; use av_iface::gz::*; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsIGZPersistDBRecord", "GetFieldUint8", "GetFieldUint8_2", "GetFieldSint8", "GetFieldSint8_2", "GetFieldUint16", "GetFieldUint16_2", "GetFieldSint16", "GetFieldSint16_2", "GetFieldUint32", "GetFieldUint32_2", "GetFieldSint32", "GetFieldSint32_2", "GetFieldUint64", "GetFieldUint64_2", "GetFieldSint64", "GetFieldSint64_2", "GetFieldFloat32", "GetFieldFloat32_2", "GetFieldFloat64", "GetFieldFloat64_2", "GetFieldString", "GetFieldResKey", "GetFieldVariant", "pure27", "SetFieldUint8", "SetFieldUint8_2", "SetFieldSint8", "SetFieldSint8_2", "SetFieldUint16", "SetFieldUint16_2", "SetFieldSint16", "SetFieldSint16_2", "SetFieldUint32", "SetFieldUint32_2", "SetFieldSint32", "SetFieldSint32_2", "SetFieldUint64", "SetFieldUint64_2", "SetFieldSint64", "SetFieldSint64_2", "SetFieldFloat32", "SetFieldFloat32_2", "SetFieldFloat64", "SetFieldFloat64_2", "SetFieldString", "SetFieldResKey", "SetFieldVariant", "pure51", "pure52", "pure53", "pure54", "SeekAbsolute", "SeekRelative"];
    iid Some(0xc56b8f08);
    impl av_iface::gz::PersistDBSerialRecord {
        3 fn as_igz_persist_db_record() -> Option<Rc<dyn PersistDBRecord>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PersistDBRecord>>::new(v)).value();
        4 fn get_field_uint8_ref(p0: &mut u8) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        5 fn get_field_uint8(p0: &mut [u8], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        6 fn get_field_sint8(p0: &mut i8) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        7 fn get_field_sint8_array(p0: &mut [i8], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        8 fn get_field_uint16(p0: &mut u16) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        9 fn get_field_uint16_array(p0: &mut [u16], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        10 fn get_field_sint16(p0: &mut i16) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        11 fn get_field_sint16_array(p0: &mut [i16], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        12 fn get_field_uint32(p0: &mut u32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        13 fn get_field_uint32_array(p0: &mut [u32], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        14 fn get_field_sint32(p0: &mut i32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        15 fn get_field_sint32_array(p0: &mut [i32], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        16 fn get_field_uint64(p0: &mut u64) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        17 fn get_field_uint64_array(p0: &mut [u64], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        18 fn get_field_sint64(p0: &mut i64) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        19 fn get_field_sint64_array(p0: &mut [i64], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        20 fn get_field_float32(p0: &mut f32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        21 fn get_field_float32_array(p0: &mut [f32], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        22 fn get_field_float64(p0: &mut f64) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        23 fn get_field_float64_array(p0: &mut [f64], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        24 fn get_field_string(p0: &mut EngineString) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        25 fn get_field_res_key(p0: &mut PersistResourceKey) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        26 fn get_field_variant(p0: &mut Option<Rc<dyn VariantInterface>>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        27 fn get_field_void(p0: &mut [u8], p1: u32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        28 fn set_field_uint8(p0: u8) -> bool [Arg::Int(u64::from(p0), 1)] |v| v.int() as u8 != 0;
        29 fn set_field_uint8_array(p0: &[u8]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        30 fn set_field_sint8(p0: i8) -> bool [Arg::Int(p0 as u64, 1)] |v| v.int() as u8 != 0;
        31 fn set_field_sint8_array(p0: &[i8]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        32 fn set_field_uint16(p0: u16) -> bool [Arg::Int(u64::from(p0), 2)] |v| v.int() as u8 != 0;
        33 fn set_field_uint16_array(p0: &[u16]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        34 fn set_field_sint16(p0: i16) -> bool [Arg::Int(p0 as u64, 2)] |v| v.int() as u8 != 0;
        35 fn set_field_sint16_array(p0: &[i16]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        36 fn set_field_uint32(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        37 fn set_field_uint32_array(p0: &[u32]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        38 fn set_field_sint32(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        39 fn set_field_sint32_array(p0: &[i32]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        40 fn set_field_uint64(p0: u64) -> bool [Arg::Int(p0 as u64, 8)] |v| v.int() as u8 != 0;
        41 fn set_field_uint64_array(p0: &[u64]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        42 fn set_field_sint64(p0: i64) -> bool [Arg::Int(p0 as u64, 8)] |v| v.int() as u8 != 0;
        43 fn set_field_sint64_array(p0: &[i64]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        44 fn set_field_float32(p0: f32) -> bool [Arg::F32(p0)] |v| v.int() as u8 != 0;
        45 fn set_field_float32_array(p0: &[f32]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        46 fn set_field_float64(p0: f64) -> bool [Arg::F64(p0)] |v| v.int() as u8 != 0;
        47 fn set_field_float64_array(p0: &[f64]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        48 fn set_field_string(p0: &EngineString) -> bool [Arg::Ref(crate::fakes::addr(p0), p0)] |v| v.int() as u8 != 0;
        49 fn set_field_res_key(p0: &PersistResourceKey) -> bool [Arg::Ref(crate::fakes::addr(p0), p0)] |v| v.int() as u8 != 0;
        50 fn set_field_variant(p0: &dyn VariantInterface) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        51 fn set_field_void(p0: &[u8]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        52 fn get_size() -> u32 [] |v| v.int() as u32;
        53 fn set_size(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        54 fn get_position() -> u32 [] |v| v.int() as u32;
        55 fn seek_absolute(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        56 fn seek_relative(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
    }
}
