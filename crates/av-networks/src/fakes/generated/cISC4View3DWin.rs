// Generated code; do not edit by hand.
// Test double for the `View3DWinInterface` interface (`av_iface`) that records calls to a log and returns preset values.
// Use: `let f = FakeView3DWinInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_view3dwin; struct FakeView3DWinInterface: dyn av_iface::View3DWinInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsIGZWin", "GetRenderer", "GetModelMaker", "GetViewManager", "ProcessCommand", "SetZoom", "ZoomIn", "ZoomOut", "SetZoomLimits", "CanZoomIn", "CanZoomOut", "SetRotation", "RotateLeft", "RotateRight", "SetZoomAndRotation", "GetCurrentViewFilterInfo", "SetCurrentViewFilterInfo", "GetCurrentViewLevelInfo", "SetCurrentViewLevelInfo", "GetCurrentViewLevel", "SetCurrentViewLevel", "GetCurrentViewInputControl", "SetCurrentViewInputControl", "RemoveCurrentViewInputControl", "RemoveAllViewInputControls", "AddPersistentViewInputControl", "RemovePersistentViewInputControl", "RemoveAllPersistentViewInputControls", "GetKeyAccelerator", "SetKeyAccelerator", "SetScrolling", "ScrollStop", "KillKeyboardScrolling", "PickTerrain", "PickOccupant", "DisplayTerrainPickDebugString", "GetTerrainQueryEnabled", "SetCursorText", "ClearCursorText", "SetCostIndicator", "SetCostIndicator_2", "ClearCostIndicator", "SetErrorReportString", "GetGlobalEffectTriggerState", "AssertGlobalEffectTrigger", "RetractGlobalEffectTrigger", "GetCoverageHelper", "SetCursorTextPosition3D", "GetLastSelectedBuilding", "GetLastSelectedLot", "SetLastSelectedBuilding", "SetLastSelectedLot", "MinimizeUI", "ShowMissionStatusPanel", "HideMissionStatusPanel", "UpdateMissionStatusPanel", "CloseSecondaryMenu", "CloseTertiaryMenu"];
    iid Some(0xfa47b3f9);
    impl av_iface::View3DWinInterface {
        3 fn as_igz_win() -> Option<Rc<dyn WinInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn WinInterface>>::new(v)).value();
        4 fn get_renderer() -> Option<Rc<dyn Render3DInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn Render3DInterface>>::new(v)).value();
        5 fn get_model_maker() -> Option<Rc<ModelMaker>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<ModelMaker>>::new(v)).value();
        6 fn get_view_manager() -> Option<Rc<dyn ViewManager>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn ViewManager>>::new(v)).value();
        7 fn process_command(p0: u32, p1: &dyn CommandParameterSetInterface, p2: &dyn CommandParameterSetInterface) -> bool [Arg::Int(u64::from(p0), 4), Arg::Ptr(crate::fakes::addr(p1)), Arg::Ptr(crate::fakes::addr(p2))] |v| v.int() as u8 != 0;
        8 fn set_zoom(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        9 fn zoom_in() -> bool [] |v| v.int() as u8 != 0;
        10 fn zoom_out() -> bool [] |v| v.int() as u8 != 0;
        11 fn set_zoom_limits(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        12 fn can_zoom_in() -> bool [] |v| v.int() as u8 != 0;
        13 fn can_zoom_out() -> bool [] |v| v.int() as u8 != 0;
        14 fn set_rotation(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        15 fn rotate_left() -> bool [] |v| v.int() as u8 != 0;
        16 fn rotate_right() -> bool [] |v| v.int() as u8 != 0;
        17 fn set_zoom_and_rotation(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        18 fn get_current_view_filter_info() -> Option<Rc<ViewFilterInformation>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<ViewFilterInformation>>::new(v)).value();
        19 fn set_current_view_filter_info(p0: Option<&Rc<ViewFilterInformation>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        20 fn get_current_view_level_info(p0: &mut ViewLevelInfo) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        21 fn set_current_view_level_info(p0: &mut ViewLevelInfo) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        22 fn get_current_view_level() -> i32 [] |v| v.int() as i32;
        23 fn set_current_view_level(p0: u32) [Arg::Int(u64::from(p0), 4)];
        24 fn get_current_view_input_control() -> Option<Rc<dyn ViewInputControlInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn ViewInputControlInterface>>::new(v)).value();
        25 fn set_current_view_input_control(p0: Option<&Rc<dyn ViewInputControlInterface>>, p1: View3DWin_ViewInputControlStackOperation) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1.0), 4)] |v| v.int() as u8 != 0;
        26 fn remove_current_view_input_control(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        27 fn remove_all_view_input_controls(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        28 fn add_persistent_view_input_control(p0: Option<&Rc<dyn ViewInputControlInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        29 fn remove_persistent_view_input_control(p0: Option<&Rc<dyn ViewInputControlInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        30 fn remove_all_persistent_view_input_controls() -> bool [] |v| v.int() as u8 != 0;
        31 fn get_key_accelerator() -> Option<Rc<dyn WinKeyAcceleratorInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn WinKeyAcceleratorInterface>>::new(v)).value();
        32 fn set_key_accelerator(p0: Option<&Rc<dyn WinKeyAcceleratorInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        33 fn set_scrolling(p0: bool, p1: f32, p2: f32) [Arg::Bool(p0), Arg::F32(p1), Arg::F32(p2)];
        34 fn scroll_stop() -> bool [] |v| v.int() as u8 != 0;
        35 fn kill_keyboard_scrolling() [];
        36 fn pick_terrain(p0: i32, p1: i32, p2: &mut [f32; 3], p3: bool) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Ptr(p2.as_ptr() as usize), Arg::Bool(p3)] |v| v.int() as u8 != 0;
        37 fn pick_occupant(p0: i32, p1: i32) -> Option<Rc<dyn OccupantInterface>> [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        38 fn display_terrain_pick_debug_string(p0: i32, p1: i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)];
        39 fn get_terrain_query_enabled() -> bool [] |v| v.int() as u8 != 0;
        40 fn set_cursor_text(p0: u32, p1: u32, p2: Option<&EngineString>, p3: Option<&EngineString>, p4: View3DWin_CursorTextIcon) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }, match p3 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p4.0), 4)];
        41 fn clear_cursor_text(p0: u32) [Arg::Int(u64::from(p0), 4)];
        42 fn set_cost_indicator(p0: u32) [Arg::Int(u64::from(p0), 4)];
        43 fn set_cost_indicator_with_cost(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        44 fn clear_cost_indicator(p0: bool) [Arg::Bool(p0)];
        45 fn set_error_report_string(p0: &str) [Arg::Ptr(p0.as_ptr() as usize)];
        46 fn get_global_effect_trigger_state(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        47 fn assert_global_effect_trigger(p0: u32) [Arg::Int(u64::from(p0), 4)];
        48 fn retract_global_effect_trigger(p0: u32) [Arg::Int(u64::from(p0), 4)];
        49 fn get_coverage_helper() -> Option<Rc<CoverageRadiusEffectHelper>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<CoverageRadiusEffectHelper>>::new(v)).value();
        50 fn set_cursor_text_position3_d(p0: &Vector3) [Arg::Ref(crate::fakes::addr(p0), p0)];
        51 fn get_last_selected_building() -> i32 [] |v| v.int() as i32;
        52 fn get_last_selected_lot() -> i32 [] |v| v.int() as i32;
        53 fn set_last_selected_building(p0: u32) [Arg::Int(u64::from(p0), 4)];
        54 fn set_last_selected_lot(p0: u32) [Arg::Int(u64::from(p0), 4)];
        55 fn minimize_ui(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        56 fn show_mission_status_panel(p0: u32) [Arg::Int(u64::from(p0), 4)];
        57 fn hide_mission_status_panel() [];
        58 fn update_mission_status_panel() [];
        59 fn close_secondary_menu() [];
        60 fn close_tertiary_menu() [];
    }
}
