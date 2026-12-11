// This file is generated.
// Fake of the NetworkToolInterface interface (av_iface::NetworkToolInterface) that records calls and returns canned values.
// Use: let f = FakeNetworkToolInterface::new("label");
crate::fakes::recording_fake! {
    mod fake_networktool; struct FakeNetworkToolInterface: dyn av_iface::NetworkToolInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "Reset", "GetUITool", "PlaceNetworkOccupants", "PlaceNetworkOccupantById", "OccupantExists", "UpdateOnZoneChange", "ForceReload", "SetTraceFinal", "ClearFailureReason", "GetFailureState", "GetFailureReasonString", "ClearCellPreviews", "ClearOccupantHighlights", "DrawNetworkLine", "PlaceAllSegments", "GetCostOfSolution", "EnablePreviewUpdate", "SetAnchorPoints", "GetDraggedCells", "SetValidStepCount", "GetValidStepCount", "GetStraightStepCount", "GetTotalStepCount", "IsRegularStep", "GetLastValidPoint", "GetPossibleBridges", "GetPreferredBridge", "SetPreferredBridge", "GetBridgeAltitudeOverride", "SetBridgeAltitudeOverride", "GetBridgeName", "GetMajorBridge", "GetMajorBridgeAltitude", "GetMajorBridgeReferenceAltitude", "IsMajorBridgeLandBridge", "GetBridgeBitmapKey", "GetPossibleNeighborConnection", "ViewInputControlId", "CursorId", "DirectionalCursorBase", "PenWidth", "StopPickAtWater", "GetToolViewId", "GetPlacementParams", "QueryUserForPotentialIntersections", "DestroyOccupantsAndResolve", "Dtor", "DeletingDtor", "DoMessage", "GetFailureReasonString_2", "DoNetworkSpecificPlacement", "CreateNetworkOccupant", "InsertOccupantsForSolvedCells", "CanTilesBeSupportedOnTerrain", "UpdateTerrainHeights", "AddCellPreview", "UpdateOccupantHighlights", "DestroyHilightedOccupants", "AllowBridges", "AllowTunnels", "IsStoppedByWater", "ShouldAutoConnect", "TestForAutoConnectOccupant", "IdentifyStartingConditions", "CheckForReservedTiles", "CheckForReservedTiles_2", "CheckForGoodTerrain", "StartPlacing", "CreateCellInfosForCurrentPlacementTiles", "InsertNetworkOccupant", "GetNetworkVertexHt", "GetNetworkHeightForTerrainHeight", "PropagateSolvedCellsForSmoothing", "InsertRangeConstraintsForCell", "ApplyPlaneConstraintToRegularCells", "InsertNetworkSpecificConstraintsForCell", "ReloadNetworkSpecificInfo", "SetQuadTrianglesToDraw"];
    iid Some(0x0a74ca15);
    impl av_iface::NetworkToolInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn reset() [];
        6 fn get_ui_tool() -> Option<Rc<dyn NetworkToolUIInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NetworkToolUIInterface>>::new(v)).value();
        7 fn place_network_occupants(p0: i32, p1: i32, p2: i32, p3: i32, p4: u32, p5: Option<&Rc<dyn NetworkToolInterface>>, p6: bool, p7: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Int(p3 as u64, 4), Arg::Int(u64::from(p4), 4), match p5 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Bool(p6), Arg::Int(p7 as u64, 4)] |v| v.int() as i32;
        8 fn place_network_occupant_by_id(p0: i32, p1: i32, p2: u32, p3: bool, p4: NetworkManager_eNetworkType) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(u64::from(p2), 4), Arg::Bool(p3), Arg::Int(u64::from(p4.0), 4)];
        9 fn occupant_exists(p0: i32, p1: i32, p2: u32, p3: &mut u32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(u64::from(p2), 4), Arg::Out(&mut *p3)] |v| v.int() as u8 != 0;
        10 fn update_on_zone_change(p0: GridRect<i32>, p1: u32) [Arg::Val(&p0), Arg::Int(u64::from(p1), 4)];
        11 fn force_reload() [];
        12 fn set_trace_final(p0: bool) [Arg::Bool(p0)];
        13 fn clear_failure_reason() [];
        14 fn get_failure_state() -> bool [] |v| v.int() as u8 != 0;
        15 fn get_failure_reason_string(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        16 fn clear_cell_previews() [];
        17 fn clear_occupant_highlights() [];
        18 fn draw_network_line(p0: &mut GridPoint<u32>, p1: &mut GridPoint<u32>, p2: bool, p3: NetworkManager_eNetworkType) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Bool(p2), Arg::Int(u64::from(p3.0), 4)] |v| v.int() as u8 != 0;
        19 fn place_all_segments(p0: bool, p1: bool, p2: bool, p3: NetworkManager_eNetworkType) [Arg::Bool(p0), Arg::Bool(p1), Arg::Bool(p2), Arg::Int(u64::from(p3.0), 4)];
        20 fn get_cost_of_solution() -> u32 [] |v| v.int() as u32;
        21 fn enable_preview_update(p0: bool) [Arg::Bool(p0)];
        22 fn set_anchor_points(p0: &[GridPoint<u32>]) [Arg::Ptr(p0.as_ptr() as usize)];
        23 fn get_dragged_cells(p0: &mut Vec<GridPoint<u32>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        24 fn set_valid_step_count(p0: i32) [Arg::Int(p0 as u64, 4)];
        25 fn get_valid_step_count() -> i32 [] |v| v.int() as i32;
        26 fn get_straight_step_count() -> i32 [] |v| v.int() as i32;
        27 fn get_total_step_count() -> i32 [] |v| v.int() as i32;
        28 fn is_regular_step(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        29 fn get_last_valid_point(p0: &mut GridPoint<u32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        30 fn get_possible_bridges(p0: &mut Vec<i32>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        31 fn get_preferred_bridge() -> i32 [] |v| v.int() as i32;
        32 fn set_preferred_bridge(p0: i32) [Arg::Int(p0 as u64, 4)];
        33 fn get_bridge_altitude_override() -> f32 [] |v| v.f32();
        34 fn set_bridge_altitude_override(p0: f32) [Arg::F32(p0)];
        35 fn get_bridge_name(p0: &mut EngineString, p1: i32) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(p1 as u64, 4)];
        36 fn get_major_bridge() -> i32 [] |v| v.int() as i32;
        37 fn get_major_bridge_altitude(p0: &mut f32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        38 fn get_major_bridge_reference_altitude(p0: &mut f32) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        39 fn is_major_bridge_land_bridge() -> bool [] |v| v.int() as u8 != 0;
        40 fn get_bridge_bitmap_key(p0: i32, p1: &mut u32, p2: &mut u32) -> bool [Arg::Int(p0 as u64, 4), Arg::Out(&mut *p1), Arg::Out(&mut *p2)] |v| v.int() as u8 != 0;
        41 fn get_possible_neighbor_connection(p0: &mut NetworkTool_NeighborConnectionInfo) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        42 fn view_input_control_id() -> i32 [] |v| v.int() as i32;
        43 fn cursor_id() -> i32 [] |v| v.int() as i32;
        44 fn directional_cursor_base() -> i32 [] |v| v.int() as i32;
        45 fn pen_width(p0: &mut i32, p1: &mut i32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        46 fn stop_pick_at_water() -> bool [] |v| v.int() as u8 != 0;
        47 fn get_tool_view_id() -> i32 [] |v| v.int() as i32;
        48 fn get_placement_params(p0: &mut NetworkToolPlacementParams) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        49 fn query_user_for_potential_intersections() [];
        50 fn destroy_occupants_and_resolve(p0: &[Rc<dyn NetworkOccupantInterface>]) [Arg::Ptr(p0.as_ptr() as usize)];
    }
}
