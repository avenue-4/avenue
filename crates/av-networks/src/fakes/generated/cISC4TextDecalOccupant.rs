// Fake of the `TextDecalOccupantInterface` interface that records calls and returns configured values.
// Use: `let f = FakeTextDecalOccupantInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_textdecaloccupant; struct FakeTextDecalOccupantInterface: dyn av_iface::TextDecalOccupantInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsOccupant", "SetText", "GetText", "SetTextHeight", "SetDynamic", "SetTextColor", "SetOrientation", "SetAlpha"];
    iid Some(0x2b3b7d86);
    impl av_iface::TextDecalOccupantInterface {
        3 fn as_occupant() -> Option<Rc<dyn OccupantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        4 fn set_text(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        5 fn get_text(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        6 fn set_text_height(p0: f32) [Arg::F32(p0)];
        7 fn set_dynamic(p0: bool) [Arg::Bool(p0)];
        8 fn set_text_color(p0: Vector3) [Arg::Val(&p0)];
        9 fn set_orientation(p0: TextDecalOccupant_TextDecalOrientation) [Arg::Int(u64::from(p0.0), 4)];
        10 fn set_alpha(p0: f32) [Arg::F32(p0)];
    }
}
