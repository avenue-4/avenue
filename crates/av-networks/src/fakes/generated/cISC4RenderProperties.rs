// Test fake for the `RenderPropertiesInterface` interface. It records each call to a log and returns configured values.
// Use: `let f = FakeRenderPropertiesInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_renderproperties; struct FakeRenderPropertiesInterface: dyn av_iface::RenderPropertiesInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "NumBoolProperties", "NumIntProperties", "NumFloatProperties", "BoolValue", "IntValue", "FloatValue", "SetBoolValue", "SetIntValue", "SetFloatValue", "BoolPropertyIDFromName", "IntPropertyIDFromName", "FloatPropertyIDFromName", "NameFromBoolPropertyID", "NameFromIntPropertyID", "NameFromFloatPropertyID"];
    iid None;
    impl av_iface::RenderPropertiesInterface {
        3 fn num_bool_properties() -> usize [] |v| v.int() as usize;
        4 fn num_int_properties() -> i32 [] |v| v.int() as i32;
        5 fn num_float_properties() -> i32 [] |v| v.int() as i32;
        6 fn bool_value(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        7 fn int_value(p0: u32) -> i32 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i32;
        8 fn float_value(p0: u32) -> f32 [Arg::Int(u64::from(p0), 4)] |v| v.f32();
        9 fn set_bool_value(p0: u32, p1: bool) [Arg::Int(u64::from(p0), 4), Arg::Bool(p1)];
        10 fn set_int_value(p0: u32, p1: i32) [Arg::Int(u64::from(p0), 4), Arg::Int(p1 as u64, 4)];
        11 fn set_float_value(p0: u32, p1: f32) [Arg::Int(u64::from(p0), 4), Arg::F32(p1)];
        12 fn bool_property_id_from_name(p0: &str) -> i32 [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as i32;
        13 fn int_property_id_from_name(p0: &str) -> i32 [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as i32;
        14 fn float_property_id_from_name(p0: &str) -> i32 [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as i32;
        15 fn name_from_bool_property_id(p0: u32) -> String [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<String>::new(v, "cISC4RenderProperties::NameFromBoolPropertyID")).value();
        16 fn name_from_int_property_id(p0: u32) -> String [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<String>::new(v, "cISC4RenderProperties::NameFromIntPropertyID")).value();
        17 fn name_from_float_property_id(p0: u32) -> String [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<String>::new(v, "cISC4RenderProperties::NameFromFloatPropertyID")).value();
    }
}
