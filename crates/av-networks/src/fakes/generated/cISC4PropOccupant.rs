// Generated test fake of the `PropOccupantInterface` interface, recording calls and returning canned values.
// Use: `let f = FakePropOccupantInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_propoccupant; struct FakePropOccupantInterface: dyn av_iface::PropOccupantInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsOccupant", "SetBoundingBox", "GetPropPlacementProperties", "SetPropPlacementProperties", "GetPropType", "SetPropType", "GetOrientation", "SetOrientation", "SetState", "GetState", "SetTimeOfDayRange", "GetTimeOfDayRange", "SetSimulatorDateRange", "TickSimulatorDate", "SetRandomChance", "GetRandomChance", "GetPropTimerBitfield", "GetPropTimerState", "SetPropTimerState", "GetPropUsage", "SetPropUsage"];
    iid Some(0x2977aa47);
    impl av_iface::PropOccupantInterface {
        3 fn as_occupant() -> Option<Rc<dyn OccupantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        4 fn set_bounding_box(p0: &[f32; 3], p1: &[f32; 3]) [Arg::Ptr(p0.as_ptr() as usize), Arg::Ptr(p1.as_ptr() as usize)];
        5 fn get_prop_placement_properties() -> Option<Rc<PropPlacementProperties>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<PropPlacementProperties>>::new(v)).value();
        6 fn set_prop_placement_properties(p0: Option<&Rc<PropPlacementProperties>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        7 fn get_prop_type() -> u32 [] |v| v.int() as u32;
        8 fn set_prop_type(p0: u32) [Arg::Int(u64::from(p0), 4)];
        9 fn get_orientation() -> u32 [] |v| v.int() as u32;
        10 fn set_orientation(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        11 fn set_state(p0: u32) [Arg::Int(u64::from(p0), 4)];
        12 fn get_state() -> u32 [] |v| v.int() as u32;
        13 fn set_time_of_day_range(p0: f32, p1: f32) [Arg::F32(p0), Arg::F32(p1)];
        14 fn get_time_of_day_range(p0: &mut f32, p1: &mut f32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        15 fn set_simulator_date_range(p0: u32, p1: u32, p2: u8, p3: u8) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 1), Arg::Int(u64::from(p3), 1)];
        16 fn tick_simulator_date(p0: &dyn DateInterface) [Arg::Ptr(crate::fakes::addr(p0))];
        17 fn set_random_chance(p0: u8) [Arg::Int(u64::from(p0), 1)];
        18 fn get_random_chance() -> u32 [] |v| v.int() as u32;
        19 fn get_prop_timer_bitfield() -> u32 [] |v| v.int() as u32;
        20 fn get_prop_timer_state(p0: PropOccupantPropTimerMask) -> bool [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as u8 != 0;
        21 fn set_prop_timer_state(p0: PropOccupantPropTimerMask, p1: bool) [Arg::Int(u64::from(p0.0), 4), Arg::Bool(p1)];
        22 fn get_prop_usage() -> u32 [] |v| v.int() as u32;
        23 fn set_prop_usage(p0: u8) [Arg::Int(u64::from(p0), 1)];
    }
}
