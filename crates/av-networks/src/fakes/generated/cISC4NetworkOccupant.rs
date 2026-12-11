// Generated fake of the `NetworkOccupantInterface` trait that records calls and returns preset values.
// Usage: `let f = FakeNetworkOccupantInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_networkoccupant; struct FakeNetworkOccupantInterface: dyn av_iface::NetworkOccupantInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "IsManagedGlobally", "CheckForRetrofit", "SetRetrofitFlag", "HasNetworkFlag", "HasAnyNetworkFlag", "SetNetworkFlag", "ClearNetworkFlag", "GetNetworkFlag", "GetConnectionNodeEdgeTypes", "SetConnectionNodeEdgeTypes", "GetConnectionPathIDOverride", "SetConnectionPathIDOverride", "IsImmovable", "SetImmovable", "IsUsable", "SetUsable", "IsPlaced", "IsOfType", "PieceId", "GetRotation", "GetFlip", "GetRotationAndFlip", "SetVariation", "GetVariation", "SetUnderTexture", "SetQuadDraw", "AddPart", "HasViewDependentModel", "GetModelInstances", "GetVertexHeights", "GetVertexHeight", "SetVertexHeights", "SetEdgeTypesFlag", "GetEdgeTypesFlag", "SetEdgeType", "GetActiveEdges", "GetActiveEdgesForType", "GetActiveEdgesForTypeNoGroup", "GetGroupedEdges", "SetEdgeStore", "GetEdgeStore", "MarkLightingUpdateNeeded", "ConnectsToNeighbor", "AsOccupant", "GetPathInfo", "ReleasePathInfo", "SetPathIDOverride", "GetPathIDOverride", "PathConnectionExists", "AddPathConnection", "IsIntersection", "GetAltitude", "GetNormal", "SetTranslucency", "GetOccupiedCell", "IsLit", "SetLit", "CanBeLit", "GetCostOfDemolition", "SetCostOfDemolition", "TransformNode", "IsPartOfTheSameStructure", "GetPassageCeiling", "SetPassageCeiling", "GetOneWayDirections", "SetOneWayDirections", "GetComplexPieceOrigin", "SetComplexPieceOrigin", "IsSupportPylonPresent"];
    iid Some(0x49c05b9f);
    impl av_iface::NetworkOccupantInterface {
        3 fn init(p0: &[[f32; 3]; 4]) -> bool [Arg::Ptr(p0.as_ptr() as usize)] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn is_managed_globally() -> bool [] |v| v.int() as u8 != 0;
        6 fn check_for_retrofit() -> bool [] |v| v.int() as u8 != 0;
        7 fn set_retrofit_flag(p0: bool) [Arg::Bool(p0)];
        8 fn has_network_flag(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        9 fn has_any_network_flag(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        10 fn set_network_flag(p0: u32) [Arg::Int(u64::from(p0), 4)];
        11 fn clear_network_flag(p0: u32) [Arg::Int(u64::from(p0), 4)];
        12 fn get_network_flag() -> u32 [] |v| v.int() as u32;
        13 fn get_connection_node_edge_types(p0: &mut u32, p1: &mut u32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        14 fn set_connection_node_edge_types(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        15 fn get_connection_path_id_override() -> i32 [] |v| v.int() as i32;
        16 fn set_connection_path_id_override(p0: u32) [Arg::Int(u64::from(p0), 4)];
        17 fn is_immovable() -> bool [] |v| v.int() as u8 != 0;
        18 fn set_immovable(p0: bool) [Arg::Bool(p0)];
        19 fn is_usable() -> bool [] |v| v.int() as u8 != 0;
        20 fn set_usable(p0: bool) [Arg::Bool(p0)];
        21 fn is_placed() -> bool [] |v| v.int() as u8 != 0;
        22 fn is_of_type(p0: NetworkManager_eNetworkType) -> bool [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as u8 != 0;
        23 fn piece_id() -> i32 [] |v| v.int() as i32;
        24 fn get_rotation() -> i32 [] |v| v.int() as i32;
        25 fn get_flip() -> bool [] |v| v.int() as u8 != 0;
        26 fn get_rotation_and_flip() -> i32 [] |v| v.int() as i32;
        27 fn set_variation(p0: u8) [Arg::Int(u64::from(p0), 1)];
        28 fn get_variation() -> i32 [] |v| v.int() as i32;
        29 fn set_under_texture(p0: u32) [Arg::Int(u64::from(p0), 4)];
        30 fn set_quad_draw(p0: u32, p1: u8) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 1)];
        31 fn add_part(p0: &[[f32; 3]], p1: &[[f32; 2]], p2: &[u32; 3], p3: u32) [Arg::Ptr(p0.as_ptr() as usize), Arg::Ptr(p1.as_ptr() as usize), Arg::Ptr(p2.as_ptr() as usize), Arg::Int(u64::from(p3), 4)];
        32 fn has_view_dependent_model() -> bool [] |v| v.int() as u8 != 0;
        33 fn get_model_instances(p0: i32, p1: i32, p2: &mut [Option<Rc<dyn ModelInstanceInterface>>], p3: i32, p4: &mut i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Ptr(p2.as_ptr() as usize), Arg::Int(p3 as u64, 4), Arg::Out(&mut *p4)] |v| v.int() as u8 != 0;
        34 fn get_vertex_heights(p0: &mut [f32; 4]) [Arg::Ptr(p0.as_ptr() as usize)];
        35 fn get_vertex_height(p0: i32) -> f32 [Arg::Int(p0 as u64, 4)] |v| v.f32();
        36 fn set_vertex_heights(p0: &[f32; 4]) [Arg::Ptr(p0.as_ptr() as usize)];
        37 fn set_edge_types_flag(p0: NetworkManager_eNetworkType, p1: u32) [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1), 4)];
        38 fn get_edge_types_flag(p0: NetworkManager_eNetworkType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        39 fn set_edge_type(p0: NetworkManager_eNetworkType, p1: i32, p2: u8) [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(u64::from(p2), 1)];
        40 fn get_active_edges() -> i32 [] |v| v.int() as i32;
        41 fn get_active_edges_for_type(p0: NetworkManager_eNetworkType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        42 fn get_active_edges_for_type_no_group(p0: NetworkManager_eNetworkType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        43 fn get_grouped_edges() -> i32 [] |v| v.int() as i32;
        44 fn set_edge_store(p0: &EdgeConnectionStore) [Arg::Ref(crate::fakes::addr(p0), p0)];
        45 fn get_edge_store() -> Rc<EdgeConnectionStore> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<EdgeConnectionStore>>::new(v, "cISC4NetworkOccupant::GetEdgeStore")).value();
        46 fn mark_lighting_update_needed() [];
        47 fn connects_to_neighbor(p0: i32, p1: NetworkManager_eNetworkType) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(u64::from(p1.0), 4)] |v| v.int() as u8 != 0;
        48 fn as_occupant() -> Option<Rc<dyn OccupantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        49 fn get_path_info() -> Option<Rc<dyn PathInfoInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PathInfoInterface>>::new(v)).value();
        50 fn release_path_info() [];
        51 fn set_path_id_override(p0: u32) [Arg::Int(u64::from(p0), 4)];
        52 fn get_path_id_override() -> i32 [] |v| v.int() as i32;
        53 fn path_connection_exists(p0: PathInfoPathType, p1: u8, p2: u8) -> i32 [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1), 1), Arg::Int(u64::from(p2), 1)] |v| v.int() as i32;
        54 fn add_path_connection(p0: PathInfoPathType, p1: u8, p2: u8) [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1), 1), Arg::Int(u64::from(p2), 1)];
        55 fn is_intersection() -> bool [] |v| v.int() as u8 != 0;
        56 fn get_altitude(p0: f32, p1: f32) -> f32 [Arg::F32(p0), Arg::F32(p1)] |v| v.f32();
        57 fn get_normal(p0: f32, p1: f32) -> Vector3 [Arg::F32(p0), Arg::F32(p1)] |v| (&&&&&crate::fakes::ret::Ret::<Vector3>::new(v, "cISC4NetworkOccupant::GetNormal")).value();
        58 fn set_translucency(p0: bool, p1: u8) [Arg::Bool(p0), Arg::Int(u64::from(p1), 1)];
        59 fn get_occupied_cell(p0: &mut u32, p1: &mut u32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        60 fn is_lit() -> bool [] |v| v.int() as u8 != 0;
        61 fn set_lit(p0: bool) [Arg::Bool(p0)];
        62 fn can_be_lit() -> bool [] |v| v.int() as u8 != 0;
        63 fn get_cost_of_demolition() -> i64 [] |v| v.int() as i64;
        64 fn set_cost_of_demolition(p0: i64) [Arg::Int(p0 as u64, 8)];
        65 fn transform_node(p0: &mut Vector3) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        66 fn is_part_of_the_same_structure(p0: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        67 fn get_passage_ceiling(p0: &mut f32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        68 fn set_passage_ceiling(p0: f32) [Arg::F32(p0)];
        69 fn get_one_way_directions() -> i32 [] |v| v.int() as i32;
        70 fn set_one_way_directions(p0: u8) [Arg::Int(u64::from(p0), 1)];
        71 fn get_complex_piece_origin(p0: &mut i32, p1: &mut i32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        72 fn set_complex_piece_origin(p0: i32, p1: i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)];
        73 fn is_support_pylon_present() -> bool [] |v| v.int() as u8 != 0;
        raw {
            av_iface::network_occupant_accessors_by_interface_id!(self, self.me.upgrade()?);
        }
    }
}
