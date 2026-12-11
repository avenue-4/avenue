// Generated fake of the `FloraSimulatorInterface` interface (av_iface::FloraSimulatorInterface) that logs calls and returns configured values.
// Use: `let f = FakeFloraSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_florasimulator; struct FakeFloraSimulatorInterface: dyn av_iface::FloraSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use framework::libcxx::UnorderedSet; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "AddStaticFloraData", "AddStaticFloraData_2", "GetStaticFloraData", "GetAllFloraTypes", "GetAllFloraTypes_2", "GetAllFloraFamilyTypes", "IsFloraTypeValid", "IsFloraFamilyTypeValid", "GetFloraTypesByFilter", "GetFloraTypesByFamily", "LocationIsOKForNewFlora", "GetBestFloraTypeForLocation", "AddNewFloraOccupant", "AddNewFloraOccupant_2", "DemolishFloraOccupant", "DemolishFloraInCellArea", "DemolishFloraInBoundingBox", "GetCostOfOccupantDemolition", "KillFloraOccupant", "SaveObliterated", "Dtor", "DeletingDtor", "DoMessage", "Write", "Read", "GetGZCLSID"];
    iid Some(0x06c66177);
    impl av_iface::FloraSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn add_static_flora_data(p0: Option<&Rc<StaticFloraData>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        6 fn add_static_flora_data_from_exemplar(p0: &PersistResourceKey, p1: Option<&Rc<dyn ResExemplarInterface>>) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        7 fn get_static_flora_data(p0: u32) -> Option<Rc<StaticFloraData>> [Arg::Int(u64::from(p0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<StaticFloraData>>::new(v)).value();
        8 fn get_all_flora_types(p0: Option<&mut [u32]>, p1: &mut u32) -> u32 [match p0 { Some(x) => Arg::Ptr(x.as_ptr() as usize), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)] |v| v.int() as u32;
        9 fn get_all_flora_types_vec(p0: &mut Vec<u32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        10 fn get_all_flora_family_types(p0: &mut Vec<u32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        11 fn is_flora_type_valid(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        12 fn is_flora_family_type_valid(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        13 fn get_flora_types_by_filter(p0: &mut UnorderedSet<u32>, p1: Option<&Rc<dyn FloraTypeFilter>>) -> u32 [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u32;
        14 fn get_flora_types_by_family(p0: &mut UnorderedSet<u32>, p1: u32) -> u32 [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(u64::from(p1), 4)] |v| v.int() as u32;
        15 fn location_is_ok_for_new_flora(p0: u32, p1: f32, p2: f32, p3: Option<&Rc<dyn OccupantInterface>>) -> bool [Arg::Int(u64::from(p0), 4), Arg::F32(p1), Arg::F32(p2), match p3 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        16 fn get_best_flora_type_for_location(p0: f32, p1: f32, p2: &mut f32) -> i32 [Arg::F32(p0), Arg::F32(p1), Arg::Out(&mut *p2)] |v| v.int() as i32;
        17 fn add_new_flora_occupant(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        18 fn add_new_flora_occupant_at(p0: u32, p1: &mut [f32; 3], p2: bool) -> Option<Rc<dyn OccupantInterface>> [Arg::Int(u64::from(p0), 4), Arg::Ptr(p1.as_ptr() as usize), Arg::Bool(p2)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        19 fn demolish_flora_occupant(p0: Option<&Rc<dyn OccupantInterface>>, p1: i32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        20 fn demolish_flora_in_cell_area(p0: &GridRect<i32>, p1: i32) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        21 fn demolish_flora_in_bounding_box(p0: &[f32; 3], p1: &[f32; 3], p2: i32) -> bool [Arg::Ptr(p0.as_ptr() as usize), Arg::Ptr(p1.as_ptr() as usize), Arg::Int(p2 as u64, 4)] |v| v.int() as u8 != 0;
        22 fn get_cost_of_occupant_demolition(p0: Option<&Rc<dyn OccupantInterface>>, p1: i32) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        23 fn kill_flora_occupant(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        24 fn save_obliterated(p0: Option<&Rc<dyn PersistDBSegment>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
    }
}
