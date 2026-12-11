// Generated test double for the VisualEffectInterface interface. It records calls and returns canned values. Use: `let f = FakeVisualEffectInterface::new("label");`
// `set_vector_params` takes two arguments where the interface takes three; the third `int` argument is omitted, so the log it records differs.
// `set_float_params` takes two arguments where the interface takes three; the third `int` argument is omitted, so the log it records differs.
// `set_void_params` takes two arguments where the interface takes three; the third `int` argument is omitted, so the log it records differs.
crate::fakes::recording_fake! {
    mod fake_visualeffect; struct FakeVisualEffectInterface: dyn av_iface::VisualEffectInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Start", "Stop", "IsStarted", "IsStopping", "SetEffectTransform", "SetSourceTransform", "SetModelFromOccupant", "SetFinishNotifyMessage", "SetVectorParams", "SetFloatParams", "SetVoidParams", "GetEffectTransform", "GetSourceTransform", "AddComponentEffect", "CheckEffectFlag", "Dtor", "DeletingDtor", "SetTransforms", "ApplyEffect"];
    iid None;
    impl av_iface::VisualEffectInterface {
        3 fn start(p0: VisualEffectTransitionType) [Arg::Int(u64::from(p0.0), 4)];
        4 fn stop(p0: VisualEffectTransitionType) [Arg::Int(u64::from(p0.0), 4)];
        5 fn is_started() -> bool [] |v| v.int() as u8 != 0;
        6 fn is_stopping() -> bool [] |v| v.int() as u8 != 0;
        7 fn set_effect_transform(p0: &Transform) [Arg::Ref(crate::fakes::addr(p0), p0)];
        8 fn set_source_transform(p0: &Transform) [Arg::Ref(crate::fakes::addr(p0), p0)];
        9 fn set_model_from_occupant(p0: Option<&Rc<dyn OccupantInterface>>) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as i32;
        10 fn set_finish_notify_message(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        11 fn set_vector_params(p0: VisualEffectParamType, p1: &[Vector3]) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Ptr(p1.as_ptr() as usize)] |v| v.int() as u8 != 0;
        12 fn set_float_params(p0: VisualEffectParamType, p1: &[f32]) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Ptr(p1.as_ptr() as usize)] |v| v.int() as u8 != 0;
        13 fn set_void_params(p0: VisualEffectParamType, p1: &[*mut c_void]) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Ptr(p1.as_ptr() as usize)] |v| v.int() as u8 != 0;
        14 fn get_effect_transform(p0: &mut Transform) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        15 fn get_source_transform(p0: &mut Transform) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        16 fn add_component_effect(p0: Option<&Rc<dyn ComponentEffect>>, p1: Option<&Transform>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        17 fn check_effect_flag(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
    }
}
