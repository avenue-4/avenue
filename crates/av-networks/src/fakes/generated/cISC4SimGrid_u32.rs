// Generated code.
// Fake of `SimGridInterface<u32>` (av_iface::SimGridInterface<u32>). Its call log and return values match the reference fake for this interface.
// Use: `let f = FakeSimGrid_u32::new("label");`
crate::fakes::recording_fake! {
    mod fake_simgrid_u32; struct FakeSimGrid_u32: dyn av_iface::SimGridInterface<u32>;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetInstanceID", "SetInstanceID", "GetCellValue", "GetAverageValueInCellRect", "SetTractSize", "GetTractSize", "GetTractShift", "GetTractCountX", "GetTractCountZ", "GetTractWidthX", "GetTractWidthZ", "GetOneOverTractWidthX", "GetOneOverTractWidthZ", "TractIsInBounds", "PositionToTract", "TractCornerToPosition", "TractCenterToPosition", "GetTractValue", "GetAverageValueInTractRect", "GetGridData", "SetTractValue", "SetTractValues", "GetGridData_2", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID"];
    iid None;
    impl av_iface::SimGridInterface<u32> {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_instance_id() -> u32 [] |v| v.int() as u32;
        6 fn set_instance_id(p0: u32) [Arg::Int(u64::from(p0), 4)];
        7 fn get_cell_value(p0: i32, p1: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u32;
        8 fn get_average_value_in_cell_rect(p0: i32, p1: i32, p2: i32, p3: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Int(p3 as u64, 4)] |v| v.int() as u32;
        9 fn set_tract_size(p0: i32) [Arg::Int(p0 as u64, 4)];
        10 fn get_tract_size() -> i32 [] |v| v.int() as i32;
        11 fn get_tract_shift() -> i32 [] |v| v.int() as i32;
        12 fn get_tract_count_x() -> i32 [] |v| v.int() as i32;
        13 fn get_tract_count_z() -> i32 [] |v| v.int() as i32;
        14 fn get_tract_width_x() -> f32 [] |v| v.f32();
        15 fn get_tract_width_z() -> f32 [] |v| v.f32();
        16 fn get_one_over_tract_width_x() -> f32 [] |v| v.f32();
        17 fn get_one_over_tract_width_z() -> f32 [] |v| v.f32();
        18 fn tract_is_in_bounds(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        19 fn position_to_tract(p0: f32, p1: f32, p2: &mut i32, p3: &mut i32) [Arg::F32(p0), Arg::F32(p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        20 fn tract_corner_to_position(p0: i32, p1: i32, p2: &mut f32, p3: &mut f32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        21 fn tract_center_to_position(p0: i32, p1: i32, p2: &mut f32, p3: &mut f32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        22 fn get_tract_value(p0: i32, p1: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u32;
        23 fn get_average_value_in_tract_rect(p0: i32, p1: i32, p2: i32, p3: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Int(p3 as u64, 4)] |v| v.int() as u32;
        25 fn set_tract_value(p0: i32, p1: i32, p2: u32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Int(u64::from(p2), 4)];
        26 fn set_tract_values(p0: u32) [Arg::Int(u64::from(p0), 4)];
        raw {
            fn get_grid_data(&self) -> std::cell::Ref<'_, [Vec<std::cell::Cell<u32>>]> {
                unimplemented!("fake: the grid storage is not recorded")
            }
            fn assign_grid_data(&self, _: &dyn av_iface::SimGridInterface<u32>) {
                unimplemented!("fake: the grid storage is not recorded")
            }
        }
    }
}
