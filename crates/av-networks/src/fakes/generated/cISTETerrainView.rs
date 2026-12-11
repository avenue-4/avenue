// Fake of `av_iface::TerrainViewInterface` that records calls and returns canned values.
// Use: let f = FakeTerrainViewInterface::new("label");
crate::fakes::recording_fake! {
    mod fake_cisteterrainview; struct FakeTerrainViewInterface: dyn av_iface::TerrainViewInterface;
    uses { use av_iface::*; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Pick", "MarkSelected", "MarkSelected_2", "MarkSelected_3", "MarkSelected_4", "MarkSelected_5", "ClearCurrentSelections", "SetAutomaticCellCursorUpdateStatus", "IsWaterGlareEnabled", "SetWaterGlareStatus", "SetLightingUpdateRect", "DrawTerrainQuad", "DrawTexturedTerrainQuad", "LevelCell", "RemoveCellLevelling", "GetOverlayManager", "HandleCheatCommand", "GetDisplayGridFlag", "SetDisplayGridFlag"];
    iid Some(0x6771477d);
    impl av_iface::TerrainViewInterface {
        3 fn pick(p0: &Vector3, p1: &Vector3, p2: Option<&DrawContext>, p3: Option<&mut [f32; 3]>, p4: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Ref(crate::fakes::addr(p1), p1), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }, match p3 { Some(x) => Arg::Ptr(x.as_ptr() as usize), None => Arg::Ptr(0) }, Arg::Bool(p4)] |v| v.int() as u8 != 0;
        4 fn mark_selected_points(p0: &mut Vec<GridPoint<i32>>, p1: TerrainHilightColorType, p2: bool) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(u64::from(p1.0), 4), Arg::Bool(p2)] |v| v.int() as u8 != 0;
        5 fn mark_selected_rect(p0: &mut GridRect<i32>, p1: TerrainHilightColorType, p2: bool) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(u64::from(p1.0), 4), Arg::Bool(p2)] |v| v.int() as u8 != 0;
        6 fn mark_selected_point(p0: &GridPoint<i32>, p1: TerrainHilightColorType, p2: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(u64::from(p1.0), 4), Arg::Bool(p2)] |v| v.int() as u8 != 0;
        7 fn mark_selected_textured_point(p0: &GridPoint<i32>, p1: &PersistResourceKey, p2: u8, p3: bool, p4: TerrainHilightColorType, p5: u8, p6: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Ref(crate::fakes::addr(p1), p1), Arg::Int(u64::from(p2), 1), Arg::Bool(p3), Arg::Int(u64::from(p4.0), 4), Arg::Int(u64::from(p5), 1), Arg::Bool(p6)] |v| v.int() as u8 != 0;
        8 fn mark_selected_textured_point_combiner(p0: &GridPoint<i32>, p1: &PersistResourceKey, p2: u8, p3: bool, p4: u32, p5: GDCombinerOp, p6: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Ref(crate::fakes::addr(p1), p1), Arg::Int(u64::from(p2), 1), Arg::Bool(p3), Arg::Int(u64::from(p4), 4), Arg::Int(u64::from(p5.0), 4), Arg::Bool(p6)] |v| v.int() as u8 != 0;
        9 fn clear_current_selections() [];
        10 fn set_automatic_cell_cursor_update_status(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        11 fn is_water_glare_enabled() -> bool [] |v| v.int() as u8 != 0;
        12 fn set_water_glare_status(p0: bool) [Arg::Bool(p0)];
        13 fn set_lighting_update_rect(p0: Option<&GridRect<i32>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }];
        14 fn draw_terrain_quad(p0: &DrawContext, p1: u32, p2: u32) [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4)];
        15 fn draw_textured_terrain_quad(p0: &DrawContext, p1: u32, p2: u32, p3: &[Vector2; 4], p4: f32, p5: bool) [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4), Arg::Ptr(p3.as_ptr() as usize), Arg::F32(p4), Arg::Bool(p5)];
        16 fn level_cell(p0: i32, p1: i32, p2: f32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::F32(p2)];
        17 fn remove_cell_levelling(p0: i32, p1: i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)];
        18 fn get_overlay_manager(p0: TerrainViewOverlayManagerType) -> Option<Rc<OverlayManager>> [Arg::Int(u64::from(p0.0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<OverlayManager>>::new(v)).value();
        19 fn handle_cheat_command(p0: &mut CmdLine) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        20 fn get_display_grid_flag() -> bool [] |v| v.int() as u8 != 0;
        21 fn set_display_grid_flag(p0: bool) [Arg::Bool(p0)];
    }
}
