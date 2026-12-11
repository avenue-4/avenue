// Fake of the [`OccupantInterface`] interface that records calls to a log and returns configured values.
// Use: `let f = FakeOccupantInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_occupant; struct FakeOccupantInterface: dyn av_iface::OccupantInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::collections::BTreeSet; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "IsInitialized", "AsPropertyHolder", "GetType", "GetPosition", "SetPosition", "GetBoundingBox", "GetBoundingCityCells", "SetRemovalFlags", "UnsetRemovalFlags", "CanRemove", "PostOccupantMessage", "GetHighlight", "SetHighlight", "SetVisibility", "GetPlaceableObject", "GetOrCreatePlaceableObject", "SetPlaceableObject", "IsOccupantGroup", "AddOccupantGroup", "GetOccupantGroups", "GetOccupantManagerBBox", "SetOccupantManagerBBox", "GetLotTag", "SetLotTag", "SetFlag", "SetAllFlags", "ClearFlag", "IsFlagSet", "GetFlags"];
    iid Some(0x26bb767e);
    impl av_iface::OccupantInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn is_initialized() -> bool [] |v| v.int() as u8 != 0;
        6 fn as_property_holder() -> Option<Rc<dyn PropertyHolderInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PropertyHolderInterface>>::new(v)).value();
        7 fn get_type() -> u32 [] |v| v.int() as u32;
        8 fn get_position(p0: &mut [f32; 3]) [Arg::Ptr(p0.as_ptr() as usize)];
        9 fn set_position(p0: &[f32; 3]) [Arg::Ptr(p0.as_ptr() as usize)];
        10 fn get_bounding_box(p0: &mut [f32; 3], p1: &mut [f32; 3]) [Arg::Ptr(p0.as_ptr() as usize), Arg::Ptr(p1.as_ptr() as usize)];
        11 fn get_bounding_city_cells(p0: &mut GridRect<i32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        12 fn set_removal_flags(p0: i32) [Arg::Int(p0 as u64, 4)];
        13 fn unset_removal_flags(p0: i32) [Arg::Int(p0 as u64, 4)];
        14 fn can_remove(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        15 fn post_occupant_message(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        16 fn get_highlight() -> i32 [] |v| v.int() as i32;
        17 fn set_highlight(p0: i32, p1: bool) [Arg::Int(p0 as u64, 4), Arg::Bool(p1)];
        18 fn set_visibility(p0: bool, p1: bool) [Arg::Bool(p0), Arg::Bool(p1)];
        19 fn get_placeable_object() -> Option<Rc<dyn PlaceableObject3DInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PlaceableObject3DInterface>>::new(v)).value();
        20 fn get_or_create_placeable_object() -> Option<Rc<dyn PlaceableObject3DInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PlaceableObject3DInterface>>::new(v)).value();
        21 fn set_placeable_object(p0: Option<&Rc<dyn PlaceableObject3DInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        22 fn is_occupant_group(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        23 fn add_occupant_group(p0: u32) [Arg::Int(u64::from(p0), 4)];
        24 fn get_occupant_groups(p0: &mut BTreeSet<u32>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        25 fn get_occupant_manager_b_box(p0: &mut [u8; 4]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        26 fn set_occupant_manager_b_box(p0: &[u8; 4]) [Arg::Ptr(p0.as_ptr() as usize)];
        27 fn get_lot_tag(p0: &mut u32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        28 fn set_lot_tag(p0: u32) [Arg::Int(u64::from(p0), 4)];
        29 fn set_flag(p0: u32) [Arg::Int(u64::from(p0), 4)];
        30 fn set_all_flags(p0: u32) [Arg::Int(u64::from(p0), 4)];
        31 fn clear_flag(p0: u32) [Arg::Int(u64::from(p0), 4)];
        32 fn is_flag_set(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        33 fn get_flags() -> u32 [] |v| v.int() as u32;
        raw {
            av_iface::occupant_accessors_by_interface_id!(self, self.me.upgrade()?);
            fn as_pipe_occupant(&self) -> Option<Rc<dyn av_iface::NetworkOccupantInterface>> { ::framework::Object::by_id(self.me.upgrade()?, 0x49c05b9f)?.role::<dyn av_iface::NetworkOccupantInterface>() }
            fn as_pipe_connection_occupant(&self) -> Option<Rc<dyn av_iface::OccupantInterface>> { ::framework::Object::by_id(self.me.upgrade()?, 0xea0a5acf)?.role::<dyn av_iface::OccupantInterface>() }
        }
    }
}
