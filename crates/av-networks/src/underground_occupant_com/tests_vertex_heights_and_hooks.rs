//! Tests the pipe/subway occupant as seen by the underground tools: `UndergroundToolOccupant`'s `SetVertexHeights`, the default `new` of the pipe and subway tools, and the default `static_cast` behind `SetWateredState`. Runs against the real objects with generated fakes for the city and the occupant manager. The fake city reports `CellIsInBounds` as false, so `ModelStateChanged` returns early.
use super::*;
use crate::fakes::{FakeCityInterface, FakeOccupantManagerInterface};
use crate::pipe_occupant::set_watered_state_of;
use crate::underground_network_tool::UndergroundToolOccupant;
use av_iface::prelude::ctx;
use std::rc::Rc;

fn globals() -> (Rc<FakeCityInterface>, Rc<FakeOccupantManagerInterface>) {
    let city = FakeCityInterface::new("city");
    city.ret("CellIsInBounds", 0);
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    let om = FakeOccupantManagerInterface::new("om");
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    (city, om)
}

/// `SetVertexHeights` (slot 103): the y of the four base vertices as given, then
/// `ComputeModelYPosition`, CreateWalls(true) (one `FindUndergroundConnectionOccupant`, walls on
/// the four open edges) and CreateFloor(true) (the trench is the four new vertices), each
/// notify reaching `ModelStateChanged` (`CellIsInBounds` twice).
#[test]
fn set_vertex_heights_writes_y_and_rebuilds_walls_and_floor() {
    let (city, om) = globals();
    let p = UndergroundOccupantCom::new_pipe();
    let tool: Rc<dyn UndergroundToolOccupant> = p.clone();
    tool.set_vertex_heights_103(&[1.5, -2.0, 3.25, 4.0]);
    let v = p.net.vertices.borrow();
    assert_eq!([v[0].pos[1], v[1].pos[1], v[2].pos[1], v[3].pos[1]], [1.5, -2.0, 3.25, 4.0]);
    drop(v);
    let ys: Vec<f32> = p.ug().trench.borrow().iter().map(|t| t.y).collect();
    assert_eq!(ys, vec![1.5, -2.0, 3.25, 4.0]);
    assert_eq!(p.ug().wall_count_get(), 4, "no neighbour: a wall per edge");
    assert_eq!(city.count("CellIsInBounds"), 2, "CreateWalls(true) and CreateFloor(true) notify");
    let log = crate::fakes::log_take();
    assert_eq!(log.matches("om.GetOccupantsByStandardCityCells").count(), 1, "{log}");
    let _ = om;
}

/// Slots 113/114 keep the four terrain heights; 81 (`SetHighlight`) and 110 (`CreateHighlight`)
/// are empty bodies and change nothing.
#[test]
fn terrain_heights_and_empty_slots() {
    let _g = globals();
    let s = UndergroundOccupantCom::new_subway();
    let tool: Rc<dyn UndergroundToolOccupant> = s.clone();
    tool.set_terrain_heights(&[10.0, 11.0, 12.0, 13.0]);
    let mut h = [0f32; 4];
    tool.get_terrain_heights(&mut h);
    assert_eq!(h, [10.0, 11.0, 12.0, 13.0]);
    let walls = s.ug().wall_count_get();
    tool.set_highlight(3, true);
    tool.create_highlight(true);
    assert_eq!(s.ug().wall_count_get(), walls);
    assert_eq!(s.ug().terrain_heights_get(), [10.0, 11.0, 12.0, 13.0]);
    let _ = crate::fakes::log_take();
}

/// The default `new` of the two tools gives the port's pipe / subway COM object, and the
/// default `as_tool` finds the same object behind its UndergroundOccupant face.
#[test]
fn default_tool_hooks_make_the_com_objects() {
    let _g = globals();
    let pipe = new_pipe_tool_occupant();
    assert_eq!(UndergroundOccupantCom::of(&pipe).expect("pipe").clsid(), CLSID_PIPE_OCCUPANT);
    let sub = new_subway_tool_occupant();
    let com = UndergroundOccupantCom::of(&sub).expect("subway");
    assert_eq!(com.clsid(), CLSID_SUBWAY_OCCUPANT);
    let view: Rc<dyn UndergroundOccupantVirtuals> = com.clone();
    let back = underground_tool_occupant_of(&view).expect("as_tool");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&back), Rc::as_ptr(&sub)));
    let _ = crate::fakes::log_take();
}

/// `SetWateredState` through the default `static_cast`: a real pipe goes 0 -> 1 (`ModelStateChanged`
/// reached: `CellIsInBounds`) and stays at 1 without another notify.
#[test]
fn set_watered_state_of_real_pipe() {
    let (city, _om) = globals();
    let p = UndergroundOccupantCom::new_pipe();
    let net: Rc<dyn NetworkOccupantInterface> = p.clone();
    let before = city.count("CellIsInBounds");
    set_watered_state_of(&net, true);
    match &p.kind {
        UndergroundKind::Pipe(x) => assert_eq!(x.watered_state.get(), 1),
        UndergroundKind::Subway(_) => unreachable!(),
    }
    assert_eq!(city.count("CellIsInBounds"), before + 1);
    set_watered_state_of(&net, true);
    assert_eq!(city.count("CellIsInBounds"), before + 1);
    let _ = crate::fakes::log_take();
}
