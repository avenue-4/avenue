//! Tests of the power line occupant (position, cells, connected poles, save record) and of the wire sag maths shared by the poles (control points and Bezier sampling), each derived from the original game's behaviour.
use super::*;
use crate::thread_state::THREAD_STATE;
use av_testkit::RamSegment;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn assert_point(got: [f32; 3], want: [f32; 3]) {
    assert!(close(got[0], want[0]) && close(got[1], want[1]) && close(got[2], want[2]), "got {got:?}, want {want:?}");
}

/// Sets the five wire tuning values and the minimum point count.
fn tune(h_percent: f32, h_max: f32, v_percent: f32, v_max: f32, distance: f32, min_points: u32) {
    HORIZONTAL_CONTROL_POINT_PERCENT.with(|c| c.set(h_percent));
    MAX_HORIZONTAL_CONTROL_POINT_DISTANCE.with(|c| c.set(h_max));
    VERTICAL_CONTROL_POINT_PERCENT.with(|c| c.set(v_percent));
    MAX_VERTICAL_CONTROL_POINT_DISTANCE.with(|c| c.set(v_max));
    CURVE_DISTANCE_BETWEEN_POINTS.with(|c| c.set(distance));
    THREAD_STATE.with(|tls| tls.s_min_num_bezier_points.set(min_points));
}

/// Runs `get_control_points` and returns both control points and the point count.
fn controls(a: [f32; 3], b: [f32; 3]) -> ([f32; 3], [f32; 3], i32) {
    let (mut c1, mut c2, mut n) = ([0.0; 3], [0.0; 3], 0);
    PowerPoleOccupant::get_control_points(a, b, &mut c1, &mut c2, &mut n);
    (c1, c2, n)
}

fn pole() -> Rc<dyn PowerPoleOccupantInterface> {
    PowerPoleOccupant::new()
}

fn same(a: &Rc<dyn PowerPoleOccupantInterface>, b: &Rc<dyn PowerPoleOccupantInterface>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

// ---------------------------------------------------------------- the power line occupant

/// Behaviour: a new power line occupant has the power line type. Why: the original constructor stores the type 160477930.
#[test]
fn line_has_its_type() {
    assert_eq!(OccupantInterface::get_type(&*PowerLineOccupant::new()), 160_477_930);
}

/// Behaviour: a new line sits at the origin, in cell (0, 0), not a preview, with no poles. Why: the original constructor zeroes position, cells, pole pointers, flag and preview byte.
#[test]
fn new_line_is_blank() {
    let l = PowerLineOccupant::new();
    let mut p = [1.0f32; 3];
    OccupantInterface::get_position(&*l, &mut p);
    assert_eq!(p, [0.0; 3]);
    let (mut x, mut z) = (9u32, 9u32);
    PowerLineOccupantInterface::get_cell(&*l, &mut x, &mut z);
    assert_eq!((x, z), (0, 0));
    assert!(!PowerLineOccupantInterface::is_preview(&*l));
    let (mut a, mut b, mut c) = (None, None, true);
    PowerLineOccupantInterface::get_connected_poles(&*l, &mut a, &mut b, &mut c);
    assert!(a.is_none() && b.is_none() && !c);
}

/// Behaviour: setting the position stores all three coordinates. Why: the original copies the three floats into its position fields.
#[test]
fn set_position_keeps_three_coordinates() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[12.5, 3.25, -7.75]);
    let mut p = [0.0f32; 3];
    OccupantInterface::get_position(&*l, &mut p);
    assert_eq!(p, [12.5, 3.25, -7.75]);
}

/// Behaviour: the cell is the position over 16 metres, one cell per tile. Why: the original multiplies x and z by 0.0625 and truncates.
#[test]
fn set_position_derives_cells() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[160.0, 5.0, 48.0]);
    let (mut x, mut z) = (0u32, 0u32);
    PowerLineOccupantInterface::get_cell(&*l, &mut x, &mut z);
    assert_eq!((x, z), (10, 3));
}

/// Behaviour: a position just short of a cell border stays in the lower cell. Why: the original truncates toward zero, so 15.9 metres is still cell 0 and 16.0 is cell 1.
#[test]
fn cell_borders() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[15.9, 0.0, 16.0]);
    let (mut x, mut z) = (0u32, 0u32);
    PowerLineOccupantInterface::get_cell(&*l, &mut x, &mut z);
    assert_eq!((x, z), (0, 1));
}

/// Behaviour: a position west or north of the map origin truncates toward zero, not down. Why: the original uses a float-to-integer truncation, so minus 8 metres is cell 0 and minus 24 metres is cell minus 1.
#[test]
fn negative_positions_truncate_toward_zero() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[-8.0, 0.0, -24.0]);
    assert_eq!((l.st.borrow().cell_x, l.st.borrow().cell_z), (0, -1));
}

/// Behaviour: the height does not influence the cell. Why: the original derives the cells from x and z only.
#[test]
fn height_does_not_change_cells() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[32.0, 9999.0, 32.0]);
    assert_eq!((l.st.borrow().cell_x, l.st.borrow().cell_z), (2, 2));
}

/// Behaviour: the bounding box of a line occupant is the single point of its position. Why: the original copies the position into both corners.
#[test]
fn bounding_box_is_the_point() {
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[1.0, 2.0, 3.0]);
    let (mut lo, mut hi) = ([0.0f32; 3], [9.0f32; 3]);
    OccupantInterface::get_bounding_box(&*l, &mut lo, &mut hi);
    assert_eq!((lo, hi), ([1.0, 2.0, 3.0], [1.0, 2.0, 3.0]));
}

/// Behaviour: the preview flag can be turned on and off. Why: the original stores the flag byte as given.
#[test]
fn preview_flag_round_trip() {
    let l = PowerLineOccupant::new();
    PowerLineOccupantInterface::set_preview(&*l, true);
    assert!(PowerLineOccupantInterface::is_preview(&*l));
    PowerLineOccupantInterface::set_preview(&*l, false);
    assert!(!PowerLineOccupantInterface::is_preview(&*l));
}

/// Behaviour: connected poles and the flag are stored and read back. Why: the original keeps both pole pointers and the flag byte and hands them out as given.
#[test]
fn connected_poles_read_back() {
    let l = PowerLineOccupant::new();
    let (p1, p2) = (pole(), pole());
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p1), Some(&p2), true);
    let (mut a, mut b, mut c) = (None, None, false);
    PowerLineOccupantInterface::get_connected_poles(&*l, &mut a, &mut b, &mut c);
    assert!(same(a.as_ref().unwrap(), &p1) && same(b.as_ref().unwrap(), &p2) && c);
}

/// Behaviour: the line holds a reference on each pole while connected. Why: the original adds a reference to each new pole and releases the old one when the poles are replaced.
#[test]
fn connected_poles_are_counted() {
    let l = PowerLineOccupant::new();
    let (p1, p2) = (pole(), pole());
    let (c1, c2) = (Rc::strong_count(&p1), Rc::strong_count(&p2));
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p1), Some(&p2), false);
    assert_eq!((Rc::strong_count(&p1), Rc::strong_count(&p2)), (c1 + 1, c2 + 1));
    PowerLineOccupantInterface::set_connected_poles(&*l, None, None, false);
    assert_eq!((Rc::strong_count(&p1), Rc::strong_count(&p2)), (c1, c2));
}

/// Behaviour: replacing a pole releases the old one and counts the new one. Why: the original adds a reference to the new pole before releasing the old.
#[test]
fn replacing_a_pole_swaps_the_references() {
    let l = PowerLineOccupant::new();
    let (old, new) = (pole(), pole());
    let (co, cn) = (Rc::strong_count(&old), Rc::strong_count(&new));
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&old), None, false);
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&new), None, false);
    assert_eq!((Rc::strong_count(&old), Rc::strong_count(&new)), (co, cn + 1));
}

/// Behaviour: setting the same pole again does not leak a reference. Why: the original adds one reference and releases the previous pointer, which is the same pole.
#[test]
fn setting_the_same_pole_twice_keeps_one_reference() {
    let l = PowerLineOccupant::new();
    let p = pole();
    let c = Rc::strong_count(&p);
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p), None, false);
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p), None, false);
    assert_eq!(Rc::strong_count(&p), c + 1);
}

/// Behaviour: the same pole may serve as both ends and is counted twice. Why: the original adds one reference per slot.
#[test]
fn same_pole_in_both_slots_counts_twice() {
    let l = PowerLineOccupant::new();
    let p = pole();
    let c = Rc::strong_count(&p);
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p), Some(&p), true);
    assert_eq!(Rc::strong_count(&p), c + 2);
}

/// Behaviour: clearing the poles also clears the flag. Why: the original stores whatever flag it is given, and shutdown passes false.
#[test]
fn clearing_poles_clears_flag() {
    let l = PowerLineOccupant::new();
    let p = pole();
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p), None, true);
    PowerLineOccupantInterface::set_connected_poles(&*l, None, None, false);
    let (mut a, mut b, mut c) = (None, None, true);
    PowerLineOccupantInterface::get_connected_poles(&*l, &mut a, &mut b, &mut c);
    assert!(a.is_none() && b.is_none() && !c);
}

/// Behaviour: the handles given out by the getter are extra references. Why: the original adds a reference to each pole it hands out.
#[test]
fn getter_hands_out_references() {
    let l = PowerLineOccupant::new();
    let p = pole();
    PowerLineOccupantInterface::set_connected_poles(&*l, Some(&p), None, false);
    let held = Rc::strong_count(&p);
    let (mut a, mut b, mut c) = (None, None, false);
    PowerLineOccupantInterface::get_connected_poles(&*l, &mut a, &mut b, &mut c);
    assert_eq!(Rc::strong_count(&p), held + 1);
}

/// Behaviour: a saved line starts with version 2. Why: the original writes the 16-bit version 2 before anything else.
#[test]
fn save_starts_with_version_two() {
    let seg = RamSegment::new();
    let l = PowerLineOccupant::new();
    assert!(seg.write(&*l, 1, 2, 3));
    assert_eq!(&seg.record(1, 2, 3).unwrap()[..2], &2u16.to_le_bytes());
}

/// Behaviour: position, cells, flag and type survive a save and load. Why: the original writes the occupant base, the three position floats, both cells and the flag byte, and reads them back in the same order.
#[test]
fn save_round_trip() {
    let seg = RamSegment::new();
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[100.5, 7.25, 250.0]);
    l.st.borrow_mut().connected_flag = true;
    assert!(seg.write(&*l, 1, 2, 3));
    let b = PowerLineOccupant::new();
    assert!(seg.read(&*b, 1, 2, 3));
    let mut p = [0.0f32; 3];
    OccupantInterface::get_position(&*b, &mut p);
    assert_eq!(p, [100.5, 7.25, 250.0]);
    assert_eq!((b.st.borrow().cell_x, b.st.borrow().cell_z), (6, 15));
    assert!(b.st.borrow().connected_flag);
    assert_eq!(OccupantInterface::get_type(&*b), 160_477_930);
}

/// Behaviour: the saved cells are the stored ones, not recomputed from the position on load. Why: the original writes and reads the two cell words as separate fields.
#[test]
fn save_keeps_cells_as_stored() {
    let seg = RamSegment::new();
    let l = PowerLineOccupant::new();
    OccupantInterface::set_position(&*l, &[16.0, 0.0, 16.0]);
    l.st.borrow_mut().cell_x = 40;
    l.st.borrow_mut().cell_z = -2;
    assert!(seg.write(&*l, 1, 2, 3));
    let b = PowerLineOccupant::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!((b.st.borrow().cell_x, b.st.borrow().cell_z), (40, -2));
}

/// Behaviour: a line saved without poles loads without poles. Why: the original writes each missing pole as an empty serializable and reads it back as none.
#[test]
fn save_without_poles_loads_without_poles() {
    let seg = RamSegment::new();
    let l = PowerLineOccupant::new();
    assert!(seg.write(&*l, 1, 2, 3));
    let b = PowerLineOccupant::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert!(b.poles.borrow().iter().all(Option::is_none));
}

/// Behaviour: a record of any version other than 2 is refused and nothing is read. Why: the original returns false right after the version word unless it equals 2.
#[test]
fn load_rejects_other_versions() {
    for ver in [0u16, 1, 3] {
        let seg = RamSegment::new();
        let mut bytes = ver.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0u8; 64]);
        seg.set_record(1, 2, 3, bytes);
        let b = PowerLineOccupant::new();
        OccupantInterface::set_position(&*b, &[5.0, 6.0, 7.0]);
        assert!(!seg.read(&*b, 1, 2, 3), "version {ver}");
        let mut p = [0.0f32; 3];
        OccupantInterface::get_position(&*b, &mut p);
        assert_eq!(p, [5.0, 6.0, 7.0]);
    }
}

/// Behaviour: a power pole starts out with no connections, in cell (0, 0), not a preview and not distressed. Why: the original constructor zeroes the connection list, the cell, the preview byte and the distress byte.
#[test]
fn new_pole_is_blank() {
    let p = PowerPoleOccupant::new();
    assert_eq!(PowerPoleOccupantInterface::get_number_of_connections(&*p), 0);
    let (mut x, mut z) = (9i32, 9i32);
    PowerPoleOccupantInterface::get_cell(&*p, &mut x, &mut z);
    assert_eq!((x, z), (0, 0));
    assert!(!PowerPoleOccupantInterface::is_preview(&*p));
    assert!(!PowerPoleOccupantInterface::get_distressed(&*p));
    assert_eq!(OccupantInterface::get_type(&*p), 680_580_318);
}

/// Behaviour: the pole's preview flag is stored as given. Why: the original keeps one byte for it.
#[test]
fn pole_preview_flag() {
    let p = PowerPoleOccupant::new();
    PowerPoleOccupantInterface::set_preview(&*p, true);
    assert!(PowerPoleOccupantInterface::is_preview(&*p));
    PowerPoleOccupantInterface::set_preview(&*p, false);
    assert!(!PowerPoleOccupantInterface::is_preview(&*p));
}

/// Behaviour: clearing the distress of a pole that never zapped just stores false. Why: the original clears the flag and returns when no effect exists.
#[test]
fn clearing_distress_without_effect() {
    let p = PowerPoleOccupant::new();
    PowerPoleOccupantInterface::set_distressed(&*p, false);
    assert!(!PowerPoleOccupantInterface::get_distressed(&*p));
}

// ---------------------------------------------------------------- the wire sag

/// Resource manager fake: answers the power line control exemplar key with the given exemplar (if any) and nothing else.
struct ControlRm(Option<Rc<dyn ResExemplarInterface>>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for ControlRm {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        let ex = self.0.clone()?;
        (*k == CONTROL_EXEMPLAR_KEY).then(|| framework::answer!(dyn ResExemplarInterface, ex))
    }
    fn db_segment_keys(&self, _s: u32) -> Option<Vec<PersistResourceKey>> {
        None
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// The six control cells as bit patterns: max horizontal distance, horizontal percent, max vertical distance, vertical percent, curve spacing, minimum Bezier points.
fn control_cells() -> [u32; 6] {
    [
        MAX_HORIZONTAL_CONTROL_POINT_DISTANCE.with(|c| c.get().to_bits()),
        HORIZONTAL_CONTROL_POINT_PERCENT.with(|c| c.get().to_bits()),
        MAX_VERTICAL_CONTROL_POINT_DISTANCE.with(|c| c.get().to_bits()),
        VERTICAL_CONTROL_POINT_PERCENT.with(|c| c.get().to_bits()),
        CURVE_DISTANCE_BETWEEN_POINTS.with(|c| c.get().to_bits()),
        THREAD_STATE.with(|tls| tls.s_min_num_bezier_points.get()),
    ]
}

/// Behaviour: without a control exemplar the tuning is 16 m, 10 percent, 10 m, 0.15, 8 m and 5 points. Why: `InitPowerLineControlVariables` stores exactly these bit patterns (1098907648, 1092616192, 1092616192, 1041865114, 1090519040, 5) before it reads the exemplar, and returns when the exemplar is missing.
#[test]
fn tuning_defaults() {
    for cell in [
        &MAX_HORIZONTAL_CONTROL_POINT_DISTANCE,
        &HORIZONTAL_CONTROL_POINT_PERCENT,
        &MAX_VERTICAL_CONTROL_POINT_DISTANCE,
        &VERTICAL_CONTROL_POINT_PERCENT,
        &CURVE_DISTANCE_BETWEEN_POINTS,
    ] {
        cell.with(|c| c.set(-1.0));
    }
    THREAD_STATE.with(|tls| tls.s_min_num_bezier_points.set(99));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(ControlRm(None))))));
    init_power_line_control_variables();
    ctx().set_rm(None);
    assert_eq!(control_cells(), [1_098_907_648, 1_092_616_192, 1_092_616_192, 1_041_865_114, 1_090_519_040, 5]);
}

/// Behaviour: each property present in the control exemplar replaces its default, and absent ones keep it. Why: the original reads the six properties 0xe9a18d3f, 0x49a1e8c4, 0x89a18fc4, 0xe9a1e8d4, 0x49a195c0 and 0x89a1e8fb with the default as fallback.
#[test]
fn tuning_exemplar_overrides() {
    use ::av_lib::property::PropertyHelp;
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let h = ex.as_isc_property_holder().unwrap();
    PropertyHelp::set_property_value_float32(&*h, 0xe9a1_8d3f, 20.0);
    PropertyHelp::set_property_value_float32(&*h, 0x89a1_8fc4, 3.0);
    PropertyHelp::set_property_value_float32(&*h, 0x49a1_95c0, 2.0);
    PropertyHelp::set_property_value_uint32(&*h, 0x89a1_e8fb, 9);
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(ControlRm(Some(ex)))))));
    init_power_line_control_variables();
    ctx().set_rm(None);
    assert_eq!(
        control_cells(),
        [20.0f32.to_bits(), 1_092_616_192, 3.0f32.to_bits(), 1_041_865_114, 2.0f32.to_bits(), 9]
    );
}

/// Behaviour: the horizontal control offset is capped by the maximum distance. Why: the original takes the smaller of the maximum and the percent of the span; here 25 percent of 100 m is 25 m, capped at 20 m, so the control points sit 20 m either side of the middle.
#[test]
fn horizontal_offset_is_capped() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([0.0; 3], [100.0, 0.0, 0.0]);
    assert!(close(c1[0], 30.0) && close(c2[0], 70.0), "{c1:?} {c2:?}");
}

/// Behaviour: below the cap the horizontal offset is the percent of the span. Why: the original uses the percent value when it is smaller than the maximum.
#[test]
fn horizontal_offset_below_cap() {
    tune(25.0, 40.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([0.0; 3], [100.0, 0.0, 0.0]);
    assert!(close(c1[0], 25.0) && close(c2[0], 75.0), "{c1:?} {c2:?}");
}

/// Behaviour: the wire sags by a vertical amount that grows with the square of the span. Why: the original computes percent over 100 times span squared; 0.04 percent of 100 squared is 4 m.
#[test]
fn sag_grows_with_span_squared() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([0.0; 3], [100.0, 0.0, 0.0]);
    assert_point(c1, [30.0, -4.0, 0.0]);
    assert_point(c2, [70.0, -4.0, 0.0]);
    let (c1, _, _) = controls([0.0; 3], [50.0, 0.0, 0.0]);
    assert!(close(c1[1], -1.0), "{c1:?}");
}

/// Behaviour: the sag is capped by the maximum vertical distance. Why: the original takes the smaller of the maximum and the computed sag.
#[test]
fn sag_is_capped() {
    tune(25.0, 20.0, 0.04, 3.0, 10.0, 4);
    let (c1, c2, _) = controls([0.0; 3], [100.0, 0.0, 0.0]);
    assert!(close(c1[1], -3.0) && close(c2[1], -3.0), "{c1:?} {c2:?}");
}

/// Behaviour: the control points follow the wire along the z axis. Why: the original scales the unit direction vector, so a wire along z moves the z coordinate.
#[test]
fn control_points_along_z() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([0.0; 3], [0.0, 0.0, 100.0]);
    assert_point(c1, [0.0, -4.0, 30.0]);
    assert_point(c2, [0.0, -4.0, 70.0]);
}

/// Behaviour: control points are measured from the first end, not from the origin. Why: the original adds the first pole's coordinates to the scaled direction.
#[test]
fn control_points_start_at_first_pole() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([10.0, 5.0, 20.0], [110.0, 5.0, 20.0]);
    assert_point(c1, [40.0, 1.0, 20.0]);
    assert_point(c2, [80.0, 1.0, 20.0]);
}

/// Behaviour: a wire running the other way gets mirrored control points. Why: the original uses the unit direction from the first to the second pole, so the first control point is always nearer the first pole.
#[test]
fn reversed_wire_mirrors_control_points() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, c2, _) = controls([100.0, 0.0, 0.0], [0.0; 3]);
    assert_point(c1, [70.0, -4.0, 0.0]);
    assert_point(c2, [30.0, -4.0, 0.0]);
}

/// Behaviour: a sloped wire puts the control points along the 3D line before the sag. Why: the original normalises the full 3D difference; here a 30-40-50 triangle with no sag gives control points 15 m and 35 m along the wire.
#[test]
fn sloped_wire_follows_three_dimensional_direction() {
    tune(20.0, 100.0, 0.0, 100.0, 10.0, 4);
    let (c1, c2, n) = controls([0.0; 3], [30.0, 40.0, 0.0]);
    assert_point(c1, [9.0, 12.0, 0.0]);
    assert_point(c2, [21.0, 28.0, 0.0]);
    assert_eq!(n, 5);
}

/// Behaviour: the point count is the span over the point spacing. Why: the original divides the span by the curve distance and truncates.
#[test]
fn point_count_follows_span() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    assert_eq!(controls([0.0; 3], [100.0, 0.0, 0.0]).2, 10);
    assert_eq!(controls([0.0; 3], [99.0, 0.0, 0.0]).2, 9);
}

/// Behaviour: short wires still get the minimum number of points. Why: the original takes the larger of the minimum and the span-based count.
#[test]
fn point_count_has_a_floor() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    assert_eq!(controls([0.0; 3], [8.0, 0.0, 0.0]).2, 4);
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 12);
    assert_eq!(controls([0.0; 3], [100.0, 0.0, 0.0]).2, 12);
}

/// Behaviour: two poles on the same spot give the minimum point count and no usable control points. Why: the original divides by a zero length, so the direction becomes not-a-number while the count falls back to the minimum.
#[test]
fn coincident_poles() {
    tune(25.0, 20.0, 0.04, 100.0, 10.0, 4);
    let (c1, _, n) = controls([5.0, 5.0, 5.0], [5.0, 5.0, 5.0]);
    assert_eq!(n, 4);
    assert!(c1[0].is_nan());
}

/// Behaviour: sampling a straight, evenly spaced curve gives evenly spaced points ending on the last control point. Why: the original evaluates the cubic at t = 1/n, 2/n and so on, up to 1, and a cubic with equally spaced collinear controls is a straight line.
#[test]
fn bezier_straight_line() {
    let mut out = [[0.0f32; 3]; 4];
    PowerPoleOccupant::bezier_3d_4_controls_array(
        &[0.0, 0.0, 0.0],
        &[10.0, 0.0, 0.0],
        &[20.0, 0.0, 0.0],
        &[30.0, 0.0, 0.0],
        &mut out,
        4,
    );
    for (got, want) in out.iter().zip([7.5, 15.0, 22.5, 30.0]) {
        assert_point(*got, [want, 0.0, 0.0]);
    }
}

/// Behaviour: the last sample is exactly the last control point. Why: the original reaches t = 1, where only the fourth weight is non-zero.
#[test]
fn bezier_ends_on_last_control() {
    let mut out = [[0.0f32; 3]; 7];
    let end = [11.0, -2.0, 33.0];
    PowerPoleOccupant::bezier_3d_4_controls_array(
        &[1.0, 2.0, 3.0],
        &[5.0, 9.0, 1.0],
        &[8.0, -4.0, 7.0],
        &end,
        &mut out,
        7,
    );
    assert_point(out[6], end);
}

/// Behaviour: a sagging curve dips in the middle. Why: the original's cubic weights give the middle sample at t = 0.5 the value 0.375 times each inner control; with inner controls 10 m high and ends at 0, the middle is 7.5 m.
#[test]
fn bezier_middle_weights() {
    let mut out = [[0.0f32; 3]; 2];
    PowerPoleOccupant::bezier_3d_4_controls_array(
        &[0.0, 0.0, 0.0],
        &[0.0, 10.0, 0.0],
        &[0.0, 10.0, 0.0],
        &[0.0, 0.0, 0.0],
        &mut out,
        2,
    );
    assert_point(out[0], [0.0, 7.5, 0.0]);
    assert_point(out[1], [0.0; 3]);
}

/// Behaviour: a count of zero or less writes nothing. Why: the original's loop runs while the counter is positive.
#[test]
fn bezier_non_positive_count_writes_nothing() {
    for n in [0, -3] {
        let mut out = [[9.0f32; 3]; 2];
        PowerPoleOccupant::bezier_3d_4_controls_array(&[0.0; 3], &[1.0; 3], &[2.0; 3], &[3.0; 3], &mut out, n);
        assert_eq!(out, [[9.0; 3]; 2]);
    }
}

/// Behaviour: only as many samples as asked for are written. Why: the original fills exactly the requested count and leaves the rest of the buffer alone.
#[test]
fn bezier_writes_only_requested_samples() {
    let mut out = [[9.0f32; 3]; 5];
    PowerPoleOccupant::bezier_3d_4_controls_array(&[0.0; 3], &[1.0; 3], &[2.0; 3], &[3.0; 3], &mut out, 3);
    assert_eq!(out[3], [9.0; 3]);
    assert_eq!(out[4], [9.0; 3]);
    assert_ne!(out[2], [9.0; 3]);
}

/// Behaviour: a pole record whose connection count is beyond any real save is refused without allocating. Why: the count comes straight from the save.
#[test]
fn corrupt_pole_connection_count_is_refused() {
    let seg = RamSegment::new();
    let p = PowerPoleOccupant::new();
    p.st.borrow_mut().connection_points = Some(CONNECTION_POINT_TABLES[0]);
    INITED.with(|c| c.set(true));
    p.st.borrow_mut().position = [1.25, 2.5, 3.75];
    assert!(seg.write(&*p, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    let mut needle = Vec::new();
    for f in [1.25f32, 2.5, 3.75] {
        needle.extend_from_slice(&f.to_le_bytes());
    }
    let at = rec.windows(12).position(|w| w == needle.as_slice()).expect("position in record") + 12;
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    seg.set_record(1, 2, 3, rec);
    let b = PowerPoleOccupant::new();
    assert!(!seg.read(&*b, 1, 2, 3));
}
