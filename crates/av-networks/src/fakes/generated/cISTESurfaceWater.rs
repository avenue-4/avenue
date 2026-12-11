// Generated code: a test double for the `SurfaceWaterInterface` interface that records calls and returns canned values.
// Use: `let f = FakeSurfaceWaterInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_cistesurfacewater; struct FakeSurfaceWaterInterface: dyn av_iface::SurfaceWaterInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetWaterDepthAtVertex", "GetWaterDepthForCell", "IsNavigable", "IsNavigable_2", "GetBodyOfWaterMap", "AltitudeAtWhichFloodingWillOccur", "GetWaterVelocity", "GetWaterType", "HasDraftClearance", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0xab8da759);
    impl av_iface::SurfaceWaterInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_water_depth_at_vertex(p0: i32) -> f32 [Arg::Int(p0 as u64, 4)] |v| v.f32();
        6 fn get_water_depth_for_cell(p0: i32, p1: i32) -> f32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.f32();
        7 fn is_navigable(p0: i32, p1: i32, p2: i32, p3: Option<&Rc<dyn LotInterface>>) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), match p3 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        8 fn is_navigable_at(p0: Vector3, p1: i32, p2: Option<&Rc<dyn LotInterface>>) -> bool [Arg::Val(&p0), Arg::Int(p1 as u64, 4), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        9 fn get_body_of_water_map() -> Option<Rc<dyn SimGridInterface<u16>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u16>>>::new(v)).value();
        10 fn altitude_at_which_flooding_will_occur(p0: i32, p1: i32) -> f32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.f32();
        11 fn get_water_velocity(p0: i32, p1: i32) -> Vector3 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| (&&&&&crate::fakes::ret::Ret::<Vector3>::new(v, "cISTESurfaceWater::GetWaterVelocity")).value();
        12 fn get_water_type(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        13 fn has_draft_clearance(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
    }
}
