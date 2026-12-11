//! Tests of what the pollution simulator shows the player through its grids: air, water, garbage and radiation values, their thresholds, the update flags, the landfill bit and the share a prop requester gets.
use super::*;
use ::av_lib::sim_grid::SimGridCity;

/// A 16x16-cell city of 16 m cells: a grid of tract size 2 has 8x8 tracts and a grid of tract size 1 has 16x16.
struct TestCity;
impl SimGridCity for TestCity {
    fn cell_count_x(&self) -> i32 {
        16
    }
    fn cell_count_z(&self) -> i32 {
        16
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn grid_i16(size: i32, instance: u32) -> Rc<dyn SimGridInterface<i16>> {
    let g = SimGrid::<i16>::new();
    g.set_tract_size_on(size, &TestCity);
    let g: Rc<dyn SimGridInterface<i16>> = g;
    g.set_instance_id(instance);
    g
}

/// A simulator with the eight grids in place, as `Init` leaves them: the radiation grid is the fourth auxiliary one, and the garbage grid has tract size 1.
fn sim_with_grids() -> Rc<PollutionSimulator> {
    let s = PollutionSimulator::new();
    for i in 0..4usize {
        let id = i.trunc::<u32>();
        *s.aux_grids[i].borrow_mut() = Some(grid_i16(2, 0x100 + id));
        *s.pollution_grids[i].borrow_mut() = Some(grid_i16(if i == 2 { 1 } else { 2 }, 0x200 + id));
    }
    s
}

fn air(s: &PollutionSimulator, x: u32, z: u32) -> i32 {
    let mut v = i32::MIN;
    s.get_air_value(x, z, &mut v);
    v
}

fn water(s: &PollutionSimulator, x: u32, z: u32) -> i32 {
    let mut v = i32::MIN;
    s.get_water_value(x, z, &mut v);
    v
}

fn garbage(s: &PollutionSimulator, x: u32, z: u32) -> i32 {
    let mut v = i32::MIN;
    s.get_garbage_value(x, z, &mut v);
    v
}

fn flags(s: &PollutionSimulator) -> [u8; 4] {
    s.st.borrow().flags
}

/// Behaviour: the value shown for a pollution type is never negative. Why: the original clamps a negative cell to 0 before returning it, so a tract that went below zero shows as clean.
#[test]
fn pollution_value_clamps_negative_cells_to_zero() {
    let s = sim_with_grids();
    s.aux_grids[0].borrow().as_ref().unwrap().set_tract_value(1, 1, -7);
    assert_eq!(s.get_pollution_value(PollutionSimulator_PollutionType(0), 2, 2), 0);
    s.aux_grids[0].borrow().as_ref().unwrap().set_tract_value(1, 1, 300);
    assert_eq!(s.get_pollution_value(PollutionSimulator_PollutionType(0), 2, 2), 300);
}

/// Behaviour: each pollution type reads its own grid at the cell's tract. Why: the original indexes the first group of four grids by the type, and a cell is looked up through the tract shift of its grid.
#[test]
fn pollution_value_reads_the_grid_of_its_type() {
    let s = sim_with_grids();
    for (i, v) in [(1usize, 11i16), (2, 22), (3, 33)] {
        s.aux_grids[i].borrow().as_ref().unwrap().set_tract_value(0, 0, v);
    }
    let get = |t| s.get_pollution_value(PollutionSimulator_PollutionType(t), 1, 1);
    assert_eq!((get(0), get(1), get(2), get(3)), (0, 11, 22, 33));
}

/// Behaviour: the grid handed out for radiation is the fourth auxiliary grid; the other types give the second group. Why: the original returns a fixed offset into the grid table for type 3 and a
/// type-scaled offset into a second table otherwise.
#[test]
fn pollution_grid_of_type_three_is_the_radiation_grid() {
    let s = sim_with_grids();
    let id = |t| s.get_pollution_grid(PollutionSimulator_PollutionType(t)).unwrap().get_instance_id();
    assert_eq!(id(0), 0x200);
    assert_eq!(id(1), 0x201);
    assert_eq!(id(2), 0x202);
    assert_eq!(id(3), 0x103);
}

/// Behaviour: the air value of a cell is the value of its tract (tract size 2: a 2x2 block of cells), sign-extended. Why: `GetAirValue` calls the grid's cell lookup, which shifts the cell by the tract shift, and widens the 16-bit result.
#[test]
fn air_value_is_read_per_tract_and_sign_extended() {
    let s = sim_with_grids();
    let g = s.pollution_grids[0].borrow().clone().unwrap();
    g.set_tract_value(2, 1, 40);
    assert_eq!(air(&s, 5, 3), 40);
    assert_eq!(air(&s, 4, 2), 40);
    assert_eq!(air(&s, 6, 2), 0);
    g.set_tract_value(2, 1, -3);
    assert_eq!(air(&s, 5, 3), -3);
}

/// Behaviour: the water value of a cell is the value of its tract in the water grid. Why: same lookup as the air value, on the second grid of the group.
#[test]
fn water_value_is_read_from_the_water_grid() {
    let s = sim_with_grids();
    s.pollution_grids[1].borrow().as_ref().unwrap().set_tract_value(3, 3, 123);
    s.pollution_grids[0].borrow().as_ref().unwrap().set_tract_value(3, 3, 5);
    assert_eq!(water(&s, 6, 7), 123);
    assert_eq!(air(&s, 6, 7), 5);
}

/// Behaviour: the garbage value of a plain cell is its stored value (the garbage grid has one cell per tract). Why: the garbage grid has tract size 1 and the read only masks out the landfill bit.
#[test]
fn garbage_value_of_a_plain_cell_is_its_stored_value() {
    let s = sim_with_grids();
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(3, 4, 5);
    assert_eq!(garbage(&s, 3, 4), 5);
    assert_eq!(garbage(&s, 4, 3), 0);
}

/// Behaviour: the landfill bit (bit 15 of the garbage cell) is never part of the garbage value read back. Why: the original masks the cell with `0xffff7fff`, so the flag that marks an active landfill does not look like 32768 units of garbage.
#[test]
fn garbage_value_never_carries_the_landfill_bit() {
    let s = sim_with_grids();
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(3, 4, 0x8005u16.cast_signed());
    let v = garbage(&s, 3, 4);
    assert_eq!(v & 0x8000, 0, "bit 15 is cleared");
    assert_eq!(v & 0x7fff, 5, "the amount stays");
}

/// Behaviour: setting the air value writes the tract that holds the cell and raises only the air flag. Why: the original shifts the cell by the tract shift and sets the byte that `EndOfCycle` turns into the air-changed message.
#[test]
fn set_air_value_writes_the_tract_and_raises_the_air_flag() {
    let s = sim_with_grids();
    s.set_air_value(5, 3, 40);
    assert_eq!(s.pollution_grids[0].borrow().as_ref().unwrap().get_tract_value(2, 1), 40);
    assert_eq!(air(&s, 4, 2), 40);
    assert_eq!(flags(&s), [0, 1, 0, 0]);
}

/// Behaviour: the value stored for air is cut to 16 bits. Why: the original passes `(short)value` to the grid.
#[test]
fn set_air_value_keeps_only_the_low_sixteen_bits() {
    let s = sim_with_grids();
    s.set_air_value(0, 0, 0x1_2345);
    assert_eq!(air(&s, 0, 0), 0x2345);
    s.set_air_value(0, 0, -1);
    assert_eq!(air(&s, 0, 0), -1);
}

/// Behaviour: setting the water value writes the water grid and raises only the water flag. Why: same as for air, with the third flag.
#[test]
fn set_water_value_writes_the_water_grid_and_raises_the_water_flag() {
    let s = sim_with_grids();
    s.set_water_value(7, 9, 77);
    assert_eq!(water(&s, 6, 8), 77);
    assert_eq!(air(&s, 6, 8), 0);
    assert_eq!(flags(&s), [0, 0, 1, 0]);
}

/// Behaviour: setting the garbage value replaces the amount and keeps the landfill bit of the cell, and raises the garbage flag. Why: the original ORs the new value into the old cell with its low 15 bits cleared.
#[test]
fn set_garbage_value_keeps_the_landfill_bit() {
    let s = sim_with_grids();
    let g = s.pollution_grids[2].borrow().clone().unwrap();
    g.set_tract_value(2, 2, i16::MIN | 3);
    s.set_garbage_value(2, 2, 100);
    assert_eq!(g.get_tract_value(2, 2).cast_unsigned(), 0x8000 | 0x64);
    assert_eq!(flags(&s), [0, 0, 0, 1]);
    g.set_tract_value(6, 6, 7);
    s.set_garbage_value(6, 6, 100);
    assert_eq!(g.get_tract_value(6, 6), 100, "a cell without the bit gets just the new amount");
}

/// Behaviour: marking a spot radioactive fills its whole tract with 1 and raises the radiation flag; clearing it writes 0. Why: the original writes the boolean into the radiation grid at the shifted tract and sets the first flag.
#[test]
fn radioactive_flag_is_stored_per_tract() {
    let s = sim_with_grids();
    s.set_is_radioactive(5, 3, true);
    assert!(s.is_radioactive(5, 3));
    assert!(s.is_radioactive(4, 2), "same tract");
    assert!(!s.is_radioactive(6, 2), "next tract");
    assert_eq!(flags(&s), [1, 0, 0, 0]);
    s.set_is_radioactive(5, 3, false);
    assert!(!s.is_radioactive(5, 3));
}

/// Behaviour: any non-zero radiation value counts as radioactive, including a negative one. Why: the original only tests the 16-bit cell against 0.
#[test]
fn any_nonzero_radiation_cell_is_radioactive() {
    let s = sim_with_grids();
    let g = s.aux_grids[3].borrow().clone().unwrap();
    g.set_tract_value(1, 1, 25);
    g.set_tract_value(2, 2, -1);
    assert!(s.is_radioactive(2, 2));
    assert!(s.is_radioactive(4, 4));
    assert!(!s.is_radioactive(6, 6));
}

/// Behaviour: a tract is air polluted from the threshold up, not below it. Why: the original compares the unsigned air value with `>=` the tuned threshold (16000 by default).
#[test]
fn air_pollution_starts_at_the_threshold() {
    let s = sim_with_grids();
    statics().air_polluted_threshold = 16000;
    let g = s.pollution_grids[0].borrow().clone().unwrap();
    g.set_tract_value(1, 1, 15999);
    assert!(!s.is_air_polluted(2, 2));
    g.set_tract_value(1, 1, 16000);
    assert!(s.is_air_polluted(2, 2));
}

/// Behaviour: a tract is water polluted from the threshold up. Why: same comparison as for air with the water threshold.
#[test]
fn water_pollution_starts_at_the_threshold() {
    let s = sim_with_grids();
    statics().water_polluted_threshold = 16000;
    let g = s.pollution_grids[1].borrow().clone().unwrap();
    g.set_tract_value(1, 1, 15999);
    assert!(!s.is_water_polluted(2, 2));
    g.set_tract_value(1, 1, 16000);
    assert!(s.is_water_polluted(2, 2));
}

/// Behaviour: garbage counts as accumulated from the threshold up. Why: same comparison as for air with the garbage threshold, on the value without the landfill bit.
#[test]
fn garbage_accumulates_at_the_threshold() {
    let s = sim_with_grids();
    statics().garbage_polluted_threshold = 16000;
    let g = s.pollution_grids[2].borrow().clone().unwrap();
    g.set_tract_value(3, 3, 15999);
    assert!(!s.is_garbage_accumulated(3, 3));
    g.set_tract_value(3, 3, 16000);
    assert!(s.is_garbage_accumulated(3, 3));
}

/// Behaviour: each pollution kind has its own threshold. Why: the original keeps three separate tuned values and each check reads only its own.
#[test]
fn thresholds_are_independent_per_kind() {
    let s = sim_with_grids();
    {
        let mut st = statics();
        st.air_polluted_threshold = 100;
        st.water_polluted_threshold = 200;
        st.garbage_polluted_threshold = 300;
    }
    s.pollution_grids[0].borrow().as_ref().unwrap().set_tract_value(0, 0, 150);
    s.pollution_grids[1].borrow().as_ref().unwrap().set_tract_value(0, 0, 150);
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(0, 0, 150);
    assert!(s.is_air_polluted(0, 0));
    assert!(!s.is_water_polluted(0, 0));
    assert!(!s.is_garbage_accumulated(0, 0));
}

/// Behaviour: a cell is an active landfill when bit 15 of its garbage cell is set. Why: the original returns `(cell & 0x8000) >> 15`.
#[test]
fn active_landfill_is_bit_fifteen_of_the_garbage_cell() {
    let s = sim_with_grids();
    let g = s.pollution_grids[2].borrow().clone().unwrap();
    g.set_tract_value(1, 1, i16::MIN);
    g.set_tract_value(2, 2, 0x7fff);
    assert!(s.is_active_landfill(1, 1));
    assert!(!s.is_active_landfill(2, 2));
    assert!(!s.is_active_landfill(3, 3));
}

/// Builds a request curve that maps the 0..1 garbage fraction to 0..100.
fn set_request_curve_percent() {
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&[GridPoint { x: 0.0, y: 0.0 }, GridPoint { x: 1.0, y: 100.0 }]);
    statics().prop_request_curve = Some(Box::new(c));
}

/// Behaviour: a rectangle with no garbage asks for nothing, and a full one for everything the curve gives at 1.0. Why: the share is the average garbage value over the rectangle divided by 32767, passed through the request curve.
#[test]
fn requested_share_follows_the_garbage_fraction() {
    set_request_curve_percent();
    let s = sim_with_grids();
    let r = GridRect { x1: 3, y1: 3, x2: 3, y2: 3 };
    assert_eq!(s.get_requested_share(&r), 0);
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(3, 3, 32767);
    assert_eq!(s.get_requested_share(&r), 100);
}

/// Behaviour: the rectangle's corners are inclusive and the average is over all of its cells. Why: the original loops `x1..=x2` and `y1..=y2` and divides by `(x2+1-x1)*(y2+1-y1)`.
#[test]
fn requested_share_averages_an_inclusive_rectangle() {
    set_request_curve_percent();
    let s = sim_with_grids();
    let g = s.pollution_grids[2].borrow().clone().unwrap();
    for (x, z) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        g.set_tract_value(x, z, 16384);
    }
    // 16384 / 32767 = 0.50001526: the curve gives 50.0015, which rounds to 50.
    assert_eq!(s.get_requested_share(&GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }), 50);
    // The cells outside the rectangle are not read.
    g.set_tract_value(2, 2, 32767);
    assert_eq!(s.get_requested_share(&GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }), 50);
}

/// Behaviour: the average is an integer division of the sum by the cell count before the fraction is taken. Why: the original divides the sum as unsigned integers: (32767 / 4) = 8191, and 8191 / 32767 gives 24.997, which rounds to 25.
#[test]
fn requested_share_divides_the_sum_as_integers() {
    set_request_curve_percent();
    let s = sim_with_grids();
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(0, 0, 32767);
    assert_eq!(s.get_requested_share(&GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }), 25);
}

/// Behaviour: without a tuned curve (the single point at 0, 0) a prop requester gets no share. Why: the tunable defaults give the request curve one point at zero, so every fraction maps to 0.
#[test]
fn requested_share_with_the_default_curve_is_zero() {
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&[GridPoint { x: 0.0, y: 0.0 }]);
    statics().prop_request_curve = Some(Box::new(c));
    let s = sim_with_grids();
    s.pollution_grids[2].borrow().as_ref().unwrap().set_tract_value(0, 0, 32767);
    assert_eq!(s.get_requested_share(&GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }), 0);
}

/// Behaviour: the requester identifies itself with a fixed satisfaction id and never selects props itself. Why: the original returns `0xe9a4300b` and 0 for the custom-selector question.
#[test]
fn prop_requester_identity_is_fixed() {
    let s = PollutionSimulator::new();
    assert_eq!(s.get_requester_satisfaction_id(), 0xe9a4_300bu32.cast_signed());
    assert!(!s.uses_custom_prop_selector());
}

/// Behaviour: the three worst tracts report their x, z and value, each from its own slot. Why: the original unpacks one 64-bit word per kind: x in the low 16 bits, z in the next 16, the value in the high 32.
#[test]
fn worst_tracts_are_reported_per_kind() {
    let s = PollutionSimulator::new();
    s.st.borrow_mut().worst_tracts[0] = WorstTract { x: 5, z: 7, value: 900 };
    s.st.borrow_mut().worst_tracts[1] = WorstTract { x: 65535, z: 1, value: 2 };
    s.st.borrow_mut().worst_tracts[2] = WorstTract { x: 0, z: 40000, value: 31000 };
    let (mut x, mut z, mut v) = (0, 0, 0);
    s.get_worst_air_tract(&mut x, &mut z, &mut v);
    assert_eq!((x, z, v), (5, 7, 900));
    s.get_worst_water_tract(&mut x, &mut z, &mut v);
    assert_eq!((x, z, v), (65535, 1, 2), "16-bit coordinates are not sign-extended");
    s.get_worst_garbage_tract(&mut x, &mut z, &mut v);
    assert_eq!((x, z, v), (0, 40000, 31000));
}

/// Behaviour: the averages the UI reads are the ones the last cycle stored. Why: the original getters return the stored fields; the garbage average is a 16-bit value.
#[test]
fn average_getters_return_the_stored_values() {
    let s = PollutionSimulator::new();
    s.set_average_air_value(1234);
    s.set_average_water_value(-5);
    s.set_average_garbage_value(65000);
    assert_eq!(s.get_average_air_value(), 1234);
    assert_eq!(s.get_average_water_value(), -5);
    assert_eq!(s.get_average_garbage_value(), 65000);
}
