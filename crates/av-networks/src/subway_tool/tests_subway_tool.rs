//! The subway tool: its identity, how it builds the subway occupant of a solved cell (sharing the
//! pipe tool's set-up but with the subway edge types), its occupant filter (network pieces,
//! subway connections, stations, grouped occupants, the subway bool), and, on the installed
//! game's data, how a subway drag is laid out cell by cell.
use std::rc::Rc;

use super::*;
use crate::pipe_tool::PipeTool;
use crate::test_doubles::{
    Ground, Net, Occ, Recorder, RestoreTuning, build_occupant, drag, dyn_occ, hand_out, new_recorder, rules_world,
    set_bool, set_u8s, set_u32, solved_cell,
};
use crate::underground_occupant_com::UndergroundOccupantCom;

/// Installs a test occupant constructor and cast for the subway tool; removes them when dropped.
struct HookGuard;
impl HookGuard {
    fn install(
        as_tool: fn(&Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>>,
    ) -> HookGuard {
        set_subway_occupant_hooks(Some(UndergroundOccupantHooks { new: new_recorder, as_tool }));
        HookGuard
    }
}
impl Drop for HookGuard {
    fn drop(&mut self) {
        set_subway_occupant_hooks(None);
    }
}

fn no_tool(_: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>> {
    None
}

// ---- identity ----

/// The subway tool is the underground tool for network type 7, identified by the subway
/// occupant's class, with its extra byte cleared; `Default` is the same tool.
#[test]
fn subway_tool_identity() {
    let t = SubwayTool::new();
    assert_eq!(t.base.base.network_type(), SUBWAY_TOOL_NETWORK_TYPE);
    assert_eq!(SUBWAY_TOOL_NETWORK_TYPE, 7);
    assert_eq!(t.f690.get(), 0);
    assert_eq!(t.network_gziid(), SUBWAY_TOOL_NETWORK_GZIID);
    assert_eq!(UndergroundNetworkToolVirtuals::network_gziid(&t), SUBWAY_TOOL_NETWORK_GZIID);
    assert_ne!(SUBWAY_TOOL_NETWORK_GZIID, crate::pipe_tool::PIPE_TOOL_NETWORK_GZIID);
    assert_eq!(SubwayTool::default().base.base.network_type(), 7);
}

/// The reference-counted tool knows itself: its network-tool face is the tool itself.
#[test]
fn new_rc_subway_tool_is_its_own_network_tool() {
    let t = SubwayTool::new_rc();
    let me = t.self_tool().expect("its own face");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&me), Rc::as_ptr(&t)));
}

// ---- building the occupant ----

/// The subway occupant is set up like the pipe one, except for the edge types: each tool takes
/// the word of its own network type from the cell.
#[test]
fn each_tool_takes_its_own_edge_types() {
    let ground = Ground::new(16.0, 0.0);
    let subway = build_occupant(&SubwayTool::new().base, &ground, &mut solved_cell(6, 9, 0x80));
    let pipe = build_occupant(&PipeTool::new().base, &ground, &mut solved_cell(6, 9, 0x80));
    assert_eq!(*subway.rec.edge_types.borrow(), vec![(7, 0x107)]);
    assert_eq!(*pipe.rec.edge_types.borrow(), vec![(4, 0x104)]);
    assert_eq!(subway.corners, pipe.corners);
    assert_eq!(subway.rec.network_flag.get(), pipe.rec.network_flag.get());
    assert_eq!(subway.rec.terrain_heights.get(), pipe.rec.terrain_heights.get());
}

/// The demolition cost and the tuning come from the subway tool's own settings.
#[test]
fn the_subway_occupant_takes_the_tool_cost_and_tuning() {
    let tool = SubwayTool::new();
    tool.base.base.placement_params.borrow_mut().mida8[36..40].copy_from_slice(&1234u32.to_le_bytes());
    tool.base.clearance_640.set(12.0);
    tool.base.flag_644.set(true);
    tool.base.clearance_648.set(0.5);
    let built = build_occupant(&tool.base, &Ground::new(16.0, 0.0), &mut solved_cell(0, 0, 1));
    assert_eq!(built.rec.demolition_cost.get(), Some(1234));
    assert_eq!(built.tuning, (12.0, true, 0.5));
}

/// The tool's own entry point builds with its terrain and its installed constructor.
#[test]
fn the_subway_tool_builds_with_its_terrain_and_constructor() {
    let _keep = RestoreTuning::capture();
    let _g = HookGuard::install(no_tool);
    let tool = SubwayTool::new();
    *tool.base.base.terrain.borrow_mut() = Some(Ground::new(8.0, 40.0));
    let rec = Rc::new(Recorder::default());
    hand_out(&rec);
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    let mut c = solved_cell(4, 3, 0x200);
    UndergroundNetworkToolVirtuals::create_underground_occupant(&tool, &mut c, &mut out, &mut corners, 0);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&out.expect("built")), Rc::as_ptr(&rec)));
    assert_eq!(corners[0], [32.0, 1.0, 24.0]);
    assert_eq!(corners[2], [40.0, 3.0, 32.0]);
    assert_eq!(rec.terrain_heights.get(), [140.0, 141.0, 142.0, 143.0]);
    assert_eq!(*rec.edge_types.borrow(), vec![(7, 0x107)]);
}

/// Building a subway occupant needs the terrain the tool's init stores.
#[test]
#[should_panic(expected = "terreno")]
fn building_a_subway_without_a_terrain_panics() {
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    SubwayTool::new().create_network_occupant(&mut solved_cell(0, 0, 1), &mut out, &mut corners, 0);
}

/// The tool sees an underground occupant through the installed cast: by default the subway
/// object itself, and nothing when the cast refuses.
#[test]
fn the_subway_tool_casts_through_its_hook() {
    let tool = SubwayTool::new();
    let subway = UndergroundOccupantCom::new_subway();
    let view: Rc<dyn UndergroundOccupantVirtuals> = subway.clone();
    let got = tool.tool_occupant_of(&view).expect("the default cast finds the subway");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&subway)));
    let _g = HookGuard::install(no_tool);
    assert!(tool.tool_occupant_of(&view).is_none());
}

// ---- SubwayOccupantFilter ----

fn subway_includes(o: &Rc<Occ>) -> bool {
    SubwayOccupantFilter::new().is_occupant_included(Some(&dyn_occ(o)))
}

fn station_occ(bytes: &[u8]) -> Rc<Occ> {
    let o = Rc::new(Occ::default());
    set_u8s(o.props(), PROP_SUBWAY_STATION_TYPES, bytes);
    o
}

/// A network piece is kept exactly when one of its flags is in the shared network mask.
#[test]
fn subway_filter_keeps_network_pieces_by_flag_mask() {
    for bit in 0..32 {
        let flags = 1u32 << bit;
        let o = Rc::new(Occ { network: Some(Net::with_flags(flags)), ..Occ::default() });
        assert_eq!(subway_includes(&o), FILTER_NETWORK_FLAGS & flags != 0, "bit {bit}");
    }
}

/// Of the underground pieces, only the subway connection to a neighbouring city is kept by its
/// kind; pipes, tunnels and pipe connections are not.
#[test]
fn subway_filter_keeps_only_subway_connections_by_kind() {
    use av_iface::UndergroundPieceKind as K;
    for (kind, kept) in [(K::SubwayConnection, true), (K::Subway, false), (K::Pipe, false), (K::PipeConnection, false)]
    {
        let o = Rc::new(Occ { underground: Some(kind), ..Occ::default() });
        assert_eq!(subway_includes(&o), kept, "{kind:?}");
    }
    let o = Rc::new(Occ { pipe_connection: Some(dyn_occ(&Rc::new(Occ::default()))), ..Occ::default() });
    assert!(!subway_includes(&o), "a pipe connection is not a subway piece");
}

/// A subway station is an occupant whose station-type list holds 6, wherever it sits in the list.
#[test]
fn a_subway_station_has_type_six_in_its_list() {
    for (bytes, station) in [(&[6u8][..], true), (&[1, 2, 6], true), (&[6, 6], true), (&[5, 7], false), (&[], false)] {
        let o = station_occ(bytes);
        assert_eq!(SubwayOccupantFilter::is_occupant_subway_station(&dyn_occ(&o)), station, "{bytes:?}");
        assert_eq!(subway_includes(&o), station, "{bytes:?}");
    }
    assert!(!SubwayOccupantFilter::is_occupant_subway_station(&dyn_occ(&Rc::new(Occ::default()))));
}

/// Only a byte equal to 6 marks a station: bytes that merely contain a 6 nibble (0x16, 0x60) or
/// the top value do not.
#[test]
fn a_station_list_of_other_values_is_not_a_station() {
    let o = station_occ(&[0x16, 0x60, 0xff]);
    assert!(!SubwayOccupantFilter::is_occupant_subway_station(&dyn_occ(&o)));
}

/// Occupants of the grouped subway type are kept when they belong to one of its two groups, and
/// only for that type.
#[test]
fn subway_filter_keeps_grouped_occupants() {
    for g in SUBWAY_GROUPS {
        let o = Rc::new(Occ { ty: TYPE_SUBWAY_GROUPED, groups: vec![g], ..Occ::default() });
        assert!(subway_includes(&o), "group {g:#x}");
        let other_type = Rc::new(Occ { ty: TYPE_SUBWAY_GROUPED ^ 1, groups: vec![g], ..Occ::default() });
        assert!(!subway_includes(&other_type), "group {g:#x} on another type");
    }
    let o = Rc::new(Occ { ty: TYPE_SUBWAY_GROUPED, groups: vec![0x4218, 0x1000], ..Occ::default() });
    assert!(!subway_includes(&o));
    assert_eq!(SUBWAY_GROUPS, [0x4217, 0x4208]);
}

/// Otherwise the subway bool decides, and its absence means no.
#[test]
fn subway_filter_bool_property() {
    let o = Rc::new(Occ::default());
    assert!(!subway_includes(&o));
    set_bool(o.props(), PROP_SUBWAY_FILTER_BOOL, false);
    assert!(!subway_includes(&o));
    set_bool(o.props(), PROP_SUBWAY_FILTER_BOOL, true);
    assert!(subway_includes(&o));
}

/// The water filter's bool and presence properties mean nothing to the subway filter.
#[test]
fn subway_filter_ignores_the_water_properties() {
    let o = Rc::new(Occ::default());
    set_u32(o.props(), crate::pipe_tool::PROP_WATER_FILTER_1, 1);
    set_u32(o.props(), crate::pipe_tool::PROP_WATER_FILTER_2, 1);
    set_bool(o.props(), crate::pipe_tool::PROP_WATER_FILTER_BOOL, true);
    assert!(!subway_includes(&o));
}

/// Asked about a bare property holder, the filter keeps stations and holders with the subway bool.
#[test]
fn subway_filter_property_holder_rules() {
    let f = SubwayOccupantFilter::new();
    let holder_of = |o: &Rc<Occ>| dyn_occ(o).as_property_holder();
    assert!(f.is_property_holder_included(holder_of(&station_occ(&[6])).as_ref()));
    assert!(!f.is_property_holder_included(holder_of(&station_occ(&[3])).as_ref()));
    let o = Rc::new(Occ::default());
    assert!(!f.is_property_holder_included(holder_of(&o).as_ref()));
    set_bool(o.props(), PROP_SUBWAY_FILTER_BOOL, true);
    assert!(f.is_property_holder_included(holder_of(&o).as_ref()));
}

/// An occupant that matches nothing has its property holder looked up twice: once for the
/// station check and once for the final property check.
#[test]
fn a_plain_occupant_has_its_holder_asked_twice() {
    let o = Rc::new(Occ::default());
    assert!(!subway_includes(&o));
    assert_eq!(o.holder_asks.get(), 2);
}

/// Every occupant type passes the type check.
#[test]
fn subway_filter_type_check_accepts_everything() {
    let f = SubwayOccupantFilter::new();
    assert!(f.is_occupant_type_included(0));
    assert!(f.is_occupant_type_included(TYPE_SUBWAY_GROUPED));
    assert!(f.is_occupant_type_included(u32::MAX));
}

/// A missing occupant is a caller error.
#[test]
#[should_panic(expected = "null cISC4Occupant")]
fn subway_filter_without_an_occupant_panics() {
    let _ = SubwayOccupantFilter::new().is_occupant_included(None);
}

/// The station check reads the property holder before the grouped-type check, so a grouped
/// occupant without a holder is a caller error even though its group would keep it.
#[test]
#[should_panic(expected = "null cISCPropertyHolder")]
fn a_grouped_occupant_without_a_holder_panics_at_the_station_check() {
    let o = Rc::new(Occ { holder: None, ty: TYPE_SUBWAY_GROUPED, groups: vec![SUBWAY_GROUPS[0]], ..Occ::default() });
    let _ = subway_includes(&o);
}

/// A network piece kept by its flags never needs a property holder.
#[test]
fn a_kept_network_piece_needs_no_holder() {
    let o = Rc::new(Occ { holder: None, network: Some(Net::with_flags(0x1)), ..Occ::default() });
    assert!(subway_includes(&o));
    let o = Rc::new(Occ { holder: None, underground: Some(UndergroundPieceKind::SubwayConnection), ..Occ::default() });
    assert!(subway_includes(&o));
}

// ---- drags on the game's data ----

fn subway_tool() -> Rc<dyn NetworkToolInterface> {
    SubwayTool::new_rc()
}

fn line(cells: &[(u32, u32)]) -> Vec<GridPoint<u32>> {
    cells.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

/// Init and shutdown are idempotent; the idle subway tool costs nothing, has a one-cell pen, does
/// not stop picking at water, offers no bridge, has no failure, and its view and cursor are its
/// own, not the pipe tool's.
#[test]
fn subway_tool_lifecycle_and_idle_state() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    let p: Rc<dyn NetworkToolInterface> = PipeTool::new_rc();
    assert!(t.init() && t.init());
    assert!(p.init());
    assert_eq!(t.get_cost_of_solution(), 0);
    let (mut w, mut h) = (0, 0);
    t.pen_width(&mut w, &mut h);
    assert_eq!((w, h), (1, 1));
    assert!(!t.stop_pick_at_water());
    assert!(!t.get_possible_bridges(&mut Vec::new()));
    assert_eq!(t.get_preferred_bridge(), -1);
    assert_ne!(t.get_tool_view_id(), p.get_tool_view_id());
    assert_ne!(t.cursor_id(), p.cursor_id());
    assert_ne!(t.view_input_control_id(), p.view_input_control_id());
    let mut params = NetworkToolPlacementParams::default();
    t.get_placement_params(&mut params);
    assert!(params.mida8.iter().all(|&b| b == 0));
    assert!(p.shutdown());
    assert!(t.shutdown() && t.shutdown());
}

/// A straight subway drag lays every cell from start to end, in order from the start, including
/// when dragged backwards.
#[test]
fn a_straight_subway_drag_lays_every_cell() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (5, 5), (1, 5), 7);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 1, y: 5 });
    assert_eq!(cells, line(&[(5, 5), (4, 5), (3, 5), (2, 5), (1, 5)]));
    assert_eq!((t.get_straight_step_count(), t.get_total_step_count()), (5, 5));
    let (_, _, cells) = drag(&t, (8, 20), (8, 24), 7);
    assert_eq!(cells, line(&[(8, 20), (8, 21), (8, 22), (8, 23), (8, 24)]));
    t.shutdown();
}

/// An uneven diagonal (four across, three down) keeps its end and is laid as an orthogonal
/// staircase that starts along x, every cell touching the next.
#[test]
fn an_uneven_diagonal_subway_drag_keeps_its_end() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    assert!(t.init());
    let (ok, end, cells) = drag(&t, (10, 10), (14, 13), 7);
    assert!(ok);
    assert_eq!(end, GridPoint { x: 14, y: 13 });
    let want = [(10, 10), (11, 10), (11, 11), (12, 11), (12, 12), (13, 12), (13, 13), (14, 13)];
    assert_eq!(cells, line(&want));
    assert_eq!(t.get_total_step_count(), 5);
    for w in cells.windows(2) {
        assert_eq!(w[0].x.abs_diff(w[1].x) + w[0].y.abs_diff(w[1].y), 1);
    }
    t.shutdown();
}

/// Pipes and subways lay the same cells for the same drag.
#[test]
fn pipe_and_subway_drags_lay_the_same_cells() {
    let Some(_w) = rules_world() else { return };
    let s = subway_tool();
    let p: Rc<dyn NetworkToolInterface> = PipeTool::new_rc();
    assert!(s.init() && p.init());
    for (a, b) in
        [((8, 20), (12, 20)), ((10, 10), (14, 14)), ((10, 10), (14, 13)), ((10, 10), (11, 14)), ((3, 3), (3, 3))]
    {
        assert_eq!(drag(&s, a, b, 7), drag(&p, a, b, 4), "{a:?} -> {b:?}");
    }
    s.shutdown();
    p.shutdown();
}

/// The dragger lays the line as asked even past the edge of the city's terrain: a diagonal from
/// near the corner of a 64-cell city runs on to (70, 70), and a straight drag to row 80.
#[test]
fn a_subway_drag_past_the_city_edge_is_not_clipped() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    assert!(t.init());
    let (_, end, cells) = drag(&t, (60, 60), (63, 63), 7);
    assert_eq!((end, cells.len(), t.get_total_step_count()), (GridPoint { x: 63, y: 63 }, 7, 4));
    let (_, end, cells) = drag(&t, (60, 60), (70, 70), 7);
    assert_eq!((end, cells.len(), t.get_total_step_count()), (GridPoint { x: 70, y: 70 }, 21, 11));
    assert_eq!(cells.last(), Some(&GridPoint { x: 70, y: 70 }));
    let (_, _, cells) = drag(&t, (63, 0), (63, 80), 7);
    assert_eq!(cells.len(), 81);
    t.shutdown();
}

/// Reset cancels the drag: no cell stays dragged, and the next drag starts afresh.
#[test]
fn reset_cancels_a_subway_drag() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    assert!(t.init());
    let (_, _, cells) = drag(&t, (2, 2), (2, 9), 7);
    assert_eq!(cells.len(), 8);
    t.reset();
    let mut after = vec![GridPoint::default()];
    t.get_dragged_cells(&mut after);
    assert!(after.is_empty());
    let (_, _, cells) = drag(&t, (4, 4), (6, 4), 7);
    assert_eq!(cells, line(&[(4, 4), (5, 4), (6, 4)]));
    t.shutdown();
}

/// Nothing is under an idle subway tool's cells, and asking leaves the output untouched; with
/// no drag at a city edge there is no neighbour connection to offer.
#[test]
fn subway_tool_queries_on_an_empty_city() {
    let Some(_w) = rules_world() else { return };
    let t = subway_tool();
    assert!(t.init());
    let mut out = 0xdead_beef;
    assert!(!t.occupant_exists(3, 3, 0, &mut out));
    assert_eq!(out, 0xdead_beef);
    let mut info = NetworkTool_NeighborConnectionInfo::default();
    assert!(!t.get_possible_neighbor_connection(&mut info));
    t.shutdown();
}
