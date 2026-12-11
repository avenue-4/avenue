//! The water pipe tool: its identity, how it builds the underground occupant of a solved cell
//! (corners, flags, terrain heights, edge types, demolition cost, tuning), its water occupant
//! filter, and, on the installed game's data, how a pipe drag is laid out cell by cell.
use std::rc::Rc;

use super::*;
use crate::test_doubles::{
    Ground, Net, Occ, Recorder, RestoreTuning, build_occupant, drag, dyn_occ, hand_out, new_recorder, rules_world,
    set_bool, set_u32, solved_cell,
};
use crate::underground_occupant_com::UndergroundOccupantCom;

/// Installs a test occupant constructor and cast for the pipe tool; removes them when dropped.
struct HookGuard;
impl HookGuard {
    fn install(as_tool: AsToolFn) -> HookGuard {
        set_pipe_occupant_hooks(Some(UndergroundOccupantHooks { new: new_recorder, as_tool }));
        HookGuard
    }
}
impl Drop for HookGuard {
    fn drop(&mut self) {
        set_pipe_occupant_hooks(None);
    }
}

fn no_tool(_: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>> {
    None
}

fn cell(x: u32, z: u32, types: u32) -> NetworkCellInfo {
    solved_cell(x, z, types)
}

/// Builds the pipe occupant of `c` with the recorder, returning it and the corners.
fn build(tool: &PipeTool, ground: &Ground, c: &mut NetworkCellInfo) -> (Rc<Recorder>, [[f32; 3]; 4]) {
    let b = build_occupant(&tool.base, ground, c);
    (b.rec, b.corners)
}

// ---- identity ----

/// The pipe tool is the underground tool for network type 4 (water pipes), identified by the
/// pipe occupant's class, with its extra byte cleared; `Default` is the same tool.
#[test]
fn pipe_tool_identity() {
    let t = PipeTool::new();
    assert_eq!(t.base.base.network_type(), PIPE_TOOL_NETWORK_TYPE);
    assert_eq!(PIPE_TOOL_NETWORK_TYPE, 4);
    assert_eq!(t.byte_690.get(), 0);
    assert_eq!(t.network_gziid(), PIPE_TOOL_NETWORK_GZIID);
    assert_eq!(UndergroundNetworkToolVirtuals::network_gziid(&t), PIPE_TOOL_NETWORK_GZIID);
    assert_eq!(PipeTool::default().base.base.network_type(), 4);
    assert_eq!(IID_FIND_PIPE_OCCUPANT, PIPE_TOOL_NETWORK_GZIID);
}

/// The reference-counted tool knows itself: its network-tool face is the tool itself.
#[test]
fn new_rc_tool_is_its_own_network_tool() {
    let t = PipeTool::new_rc();
    let me = t.self_tool().expect("its own face");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&me), Rc::as_ptr(&t)));
}

// ---- create_underground_tool_occupant ----

/// The occupant spans the cell: corners at (x*s, z*s) .. (x*s+s, z*s+s) in the order
/// near-left, far-left, far-right, near-right, each with the cell's stored height. It gets the
/// cell's network flags, is initialised with those corners, takes the terrain altitude of the
/// cell's four vertices, its pipe edge types and a demolition cost, and replaces the cell's
/// occupant.
#[test]
fn the_occupant_spans_the_cell_and_takes_its_data() {
    let tool = PipeTool::new();
    tool.base.base.placement_params.borrow_mut().mida8[36..40].copy_from_slice(&250u32.to_le_bytes());
    let ground = Ground::new(16.0, 500.0);
    let mut c = cell(3, 5, 0x10);
    let (rec, corners) = build(&tool, &ground, &mut c);
    let want = [[48.0, 1.0, 80.0], [48.0, 2.0, 96.0], [64.0, 3.0, 96.0], [64.0, 4.0, 80.0]];
    assert_eq!(corners, want);
    assert_eq!(*rec.init_corners.borrow(), Some(want));
    assert_eq!(rec.network_flag.get(), 0x10);
    assert_eq!(rec.terrain_heights.get(), [600.0, 601.0, 602.0, 603.0]);
    assert_eq!(*ground.asked.borrow(), vec![100, 101, 102, 103]);
    assert_eq!(*rec.edge_types.borrow(), vec![(4, 0x104)]);
    assert_eq!(rec.demolition_cost.get(), Some(250));
    let held = c.occupant.as_ref().expect("the cell holds it");
    assert!(std::ptr::addr_eq(Rc::as_ptr(held), Rc::as_ptr(&rec)));
}

/// A cell that already holds another occupant has it replaced, and its reference released.
#[test]
fn an_older_occupant_is_replaced_and_released() {
    let tool = PipeTool::new();
    let old = Net::with_flags(0);
    let mut c = cell(0, 0, 1);
    c.occupant = Some(old.clone());
    assert_eq!(Rc::strong_count(&old), 2);
    let (rec, _) = build(&tool, &Ground::new(16.0, 0.0), &mut c);
    assert_eq!(Rc::strong_count(&old), 1, "the cell let go of the old occupant");
    assert!(std::ptr::addr_eq(Rc::as_ptr(c.occupant.as_ref().expect("held")), Rc::as_ptr(&rec)));
}

/// When the constructor hands back the occupant the cell already holds, the cell keeps it and it
/// is set up again.
#[test]
fn the_same_occupant_is_kept_and_set_up_again() {
    let _keep = RestoreTuning::capture();
    let tool = PipeTool::new();
    let rec = Rc::new(Recorder::default());
    hand_out(&rec);
    let mut c = cell(2, 2, 0x30);
    c.occupant = Some(rec.clone());
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    create_underground_tool_occupant(
        &tool.base,
        &*Ground::new(16.0, 0.0),
        &mut c,
        &mut out,
        &mut corners,
        new_recorder,
    );
    assert!(std::ptr::addr_eq(Rc::as_ptr(c.occupant.as_ref().expect("held")), Rc::as_ptr(&rec)));
    assert_eq!(rec.network_flag.get(), 0x30);
    assert!(rec.init_corners.borrow().is_some());
}

/// The corners scale with the terrain's cell width, and cells at the far edge of a giant city
/// convert to world coordinates exactly.
#[test]
fn corners_follow_the_cell_width_and_giant_coordinates() {
    let tool = PipeTool::new();
    let (_, corners) = build(&tool, &Ground::new(8.0, 0.0), &mut cell(10, 1, 1));
    assert_eq!([corners[0][0], corners[0][2], corners[2][0], corners[2][2]], [80.0, 8.0, 88.0, 16.0]);
    let (_, corners) = build(&tool, &Ground::new(16.0, 0.0), &mut cell(4095, 4095, 1));
    assert_eq!([corners[0][0], corners[0][2], corners[2][0], corners[2][2]], [65520.0, 65520.0, 65536.0, 65536.0]);
}

/// The demolition cost is read as an unsigned word: the top value is a large positive cost, not -1.
#[test]
fn the_demolition_cost_is_unsigned() {
    let tool = PipeTool::new();
    tool.base.base.placement_params.borrow_mut().mida8[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
    let (rec, _) = build(&tool, &Ground::new(16.0, 0.0), &mut cell(0, 0, 1));
    assert_eq!(rec.demolition_cost.get(), Some(i64::from(u32::MAX)));
}

/// The tool's depth, depth switch and intersection height become the shared underground tuning.
#[test]
fn the_tool_tuning_becomes_the_shared_tuning() {
    let tool = PipeTool::new();
    tool.base.clearance_640.set(7.5);
    tool.base.flag_644.set(false);
    tool.base.clearance_648.set(2.25);
    let before = crate::test_doubles::tuning();
    let built = build_occupant(&tool.base, &Ground::new(16.0, 0.0), &mut cell(0, 0, 1));
    assert_eq!(built.tuning, (7.5, false, 2.25));
    assert_eq!(crate::test_doubles::tuning(), before, "the helper put the shared tuning back");
}

// ---- create_network_occupant / tool_occupant_of ----

/// The tool's own entry point builds the occupant with its terrain and its installed constructor.
#[test]
fn the_tool_builds_with_its_terrain_and_constructor() {
    let _keep = RestoreTuning::capture();
    let _g = HookGuard::install(no_tool);
    let tool = PipeTool::new();
    let ground = Ground::new(16.0, 10.0);
    *tool.base.base.terrain.borrow_mut() = Some(ground.clone());
    let rec = Rc::new(Recorder::default());
    hand_out(&rec);
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    let mut c = cell(1, 2, 0x40);
    UndergroundNetworkToolVirtuals::create_underground_occupant(&tool, &mut c, &mut out, &mut corners, 0xffff);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&out.expect("built")), Rc::as_ptr(&rec)));
    assert_eq!(rec.network_flag.get(), 0x40);
    assert_eq!(rec.terrain_heights.get(), [110.0, 111.0, 112.0, 113.0]);
    assert_eq!(corners[0], [16.0, 1.0, 32.0]);
}

/// Building an occupant needs the terrain the tool's init stores.
#[test]
#[should_panic(expected = "terreno")]
fn building_without_a_terrain_panics() {
    let tool = PipeTool::new();
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    tool.create_network_occupant(&mut cell(0, 0, 1), &mut out, &mut corners, 0);
}

/// The tool sees an underground occupant through the installed cast: by default the pipe object
/// itself, and nothing when the cast refuses.
#[test]
fn the_tool_casts_underground_occupants_through_its_hook() {
    let tool = PipeTool::new();
    let pipe = UndergroundOccupantCom::new_pipe();
    let view: Rc<dyn UndergroundOccupantVirtuals> = pipe.clone();
    let got = tool.tool_occupant_of(&view).expect("the default cast finds the pipe");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&pipe)));
    let _g = HookGuard::install(no_tool);
    assert!(tool.tool_occupant_of(&view).is_none());
}

// ---- WaterOccupantFilter ----

fn water_includes(o: &Rc<Occ>) -> bool {
    WaterOccupantFilter::new().is_occupant_included(Some(&dyn_occ(o)))
}

/// A network piece is kept exactly when one of its flags is in the shared network mask; a flag
/// outside the mask falls through to the property checks (which an empty holder fails).
#[test]
fn water_filter_keeps_network_pieces_by_flag_mask() {
    for bit in 0..32 {
        let flags = 1u32 << bit;
        let o = Rc::new(Occ { network: Some(Net::with_flags(flags)), ..Occ::default() });
        assert_eq!(water_includes(&o), FILTER_NETWORK_FLAGS & flags != 0, "bit {bit}");
    }
    assert_eq!(FILTER_NETWORK_FLAGS, 0x1f4f);
}

/// A pipe connection to a neighbouring city is kept.
#[test]
fn water_filter_keeps_pipe_connections() {
    let o = Rc::new(Occ { pipe_connection: Some(dyn_occ(&Rc::new(Occ::default()))), ..Occ::default() });
    assert!(water_includes(&o));
}

/// Either water property keeps an occupant whatever its value; otherwise the water bool decides,
/// and its absence means no.
#[test]
fn water_filter_properties() {
    for id in [PROP_WATER_FILTER_1, PROP_WATER_FILTER_2] {
        let o = Rc::new(Occ::default());
        set_u32(o.props(), id, 0);
        assert!(water_includes(&o), "{id:#x}");
    }
    let o = Rc::new(Occ::default());
    assert!(!water_includes(&o));
    set_bool(o.props(), PROP_WATER_FILTER_BOOL, false);
    assert!(!water_includes(&o));
    set_bool(o.props(), PROP_WATER_FILTER_BOOL, true);
    assert!(water_includes(&o));
}

/// A network piece whose flags miss the mask is still kept when its properties say so.
#[test]
fn water_filter_falls_through_to_the_properties() {
    let o = Rc::new(Occ { network: Some(Net::with_flags(0x10)), ..Occ::default() });
    assert!(!water_includes(&o));
    set_bool(o.props(), PROP_WATER_FILTER_BOOL, true);
    assert!(water_includes(&o));
}

/// Every occupant type passes the type check.
#[test]
fn water_filter_type_check_accepts_everything() {
    let f = WaterOccupantFilter::new();
    assert!(f.is_occupant_type_included(0));
    assert!(f.is_occupant_type_included(u32::MAX));
}

/// A missing occupant is a caller error.
#[test]
#[should_panic(expected = "null cISC4Occupant")]
fn water_filter_without_an_occupant_panics() {
    let _ = WaterOccupantFilter::new().is_occupant_included(None);
}

/// An occupant without a property holder is a caller error once the flag checks fail.
#[test]
#[should_panic(expected = "null cISCPropertyHolder")]
fn water_filter_without_a_property_holder_panics() {
    let _ = water_includes(&Rc::new(Occ { holder: None, ..Occ::default() }));
}

// ---- drags on the game's data ----

fn pipe_tool() -> Rc<dyn NetworkToolInterface> {
    PipeTool::new_rc()
}

fn line(cells: &[(u32, u32)]) -> Vec<GridPoint<u32>> {
    cells.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

/// Init and shutdown are idempotent; before anything is solved the tool costs nothing, a pipe has
/// a one-cell pen, picking does not stop at water, and no bridge is offered.
#[test]
fn pipe_tool_lifecycle_and_idle_state() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init() && t.init());
    assert_eq!(t.get_cost_of_solution(), 0);
    let (mut w, mut h) = (0, 0);
    t.pen_width(&mut w, &mut h);
    assert_eq!((w, h), (1, 1));
    assert!(!t.stop_pick_at_water());
    let mut bridges = vec![9];
    assert!(!t.get_possible_bridges(&mut bridges));
    assert_eq!(t.get_major_bridge(), -1);
    assert!(!t.is_major_bridge_land_bridge());
    assert!(t.shutdown() && t.shutdown());
}

/// A straight pipe drag lays every cell from start to end, both included, along either axis and
/// in either direction, and every step is a straight one.
#[test]
fn a_straight_pipe_drag_lays_every_cell() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (8, 20), (12, 20), 4);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 12, y: 20 });
    assert_eq!(cells, line(&[(8, 20), (9, 20), (10, 20), (11, 20), (12, 20)]));
    assert_eq!((t.get_straight_step_count(), t.get_total_step_count()), (5, 5));
    assert!(t.is_regular_step(0));
    let (_, _, cells) = drag(&t, (8, 24), (8, 20), 4);
    assert_eq!(cells, line(&[(8, 24), (8, 23), (8, 22), (8, 21), (8, 20)]));
    t.shutdown();
}

/// A 45-degree pipe drag is laid as a staircase of orthogonal cells (pipes have no diagonal
/// pieces): five diagonal steps cover nine cells, none of them straight.
#[test]
fn a_diagonal_pipe_drag_is_a_staircase() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (10, 10), (14, 14), 4);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 14, y: 14 });
    let want = [(10, 10), (10, 11), (11, 11), (11, 12), (12, 12), (12, 13), (13, 13), (13, 14), (14, 14)];
    assert_eq!(cells, line(&want));
    assert_eq!((t.get_straight_step_count(), t.get_total_step_count()), (0, 5));
    for w in cells.windows(2) {
        assert_eq!(w[0].x.abs_diff(w[1].x) + w[0].y.abs_diff(w[1].y), 1, "each cell touches the next");
    }
    t.shutdown();
}

/// A drag only one cell off straight over four snaps onto the start's column.
#[test]
fn a_nearly_straight_pipe_drag_snaps_to_the_axis() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (10, 10), (11, 14), 4);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 10, y: 14 });
    assert_eq!(cells, line(&[(10, 10), (10, 11), (10, 12), (10, 13), (10, 14)]));
    t.shutdown();
}

/// A click without a drag lays the one cell; reset forgets the drag.
#[test]
fn a_single_cell_pipe_and_reset() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    let (ok, _, cells) = drag(&t, (30, 30), (30, 30), 4);
    assert!(ok);
    assert_eq!(cells, line(&[(30, 30)]));
    assert_eq!(t.get_total_step_count(), 1);
    t.reset();
    let mut after = vec![GridPoint::default()];
    t.get_dragged_cells(&mut after);
    assert!(after.is_empty());
    t.shutdown();
}

/// A drag the length of a giant city's side lays all 4096 cells: the dragger has no length cap of
/// its own.
#[test]
fn a_large_city_length_pipe_drag() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (0, 7), (4095, 7), 4);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 4095, y: 7 });
    assert_eq!(cells.len(), 4096);
    assert_eq!((cells[0], cells[4095]), (GridPoint { x: 0, y: 7 }, GridPoint { x: 4095, y: 7 }));
    assert_eq!(t.get_straight_step_count(), 4096);
    t.shutdown();
}

/// The bridge settings a player picks are kept as given.
#[test]
fn pipe_tool_keeps_bridge_settings() {
    let Some(_w) = rules_world() else { return };
    let t = pipe_tool();
    assert!(t.init());
    t.set_preferred_bridge(3);
    assert_eq!(t.get_preferred_bridge(), 3);
    t.set_bridge_altitude_override(12.5);
    assert_eq!(t.get_bridge_altitude_override(), 12.5);
    let (mut a, mut b) = (-7.0, -8.0);
    assert!(!t.get_major_bridge_altitude(&mut a));
    assert!(!t.get_major_bridge_reference_altitude(&mut b));
    t.shutdown();
}
