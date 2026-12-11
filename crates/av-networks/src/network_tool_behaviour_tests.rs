//! Behaviours of the network tool (the base tool and its derived pipe, power line and subway tools), tests/BEHAVIOURS.md section 1. Everything goes through the facade's World, except one step: the network manager is built by its constructor, because the manager interface has no Interface type in av_api, so `World::create` cannot hand it out.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};

use crate::network_manager::NetworkManager;

/// The data address of an interface pointer, to tell whether two faces are one object.
fn addr<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

/// The application face the tool's `StaticInit` needs (`RegisterShutdownCallbackFunction`).
struct App;
impl Object for App {}
impl FakeApplicationInterface for App {
    fn register_shutdown_callback_function(
        &self,
        _f: Option<fn(*mut std::ffi::c_void) -> bool>,
        _d: *mut std::ffi::c_void,
    ) -> bool {
        true
    }
}

/// A renderer without draw context (the init step that adds a view object and the read of the draw
/// context pointer).
struct Renderer;
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn get_draw_context(&self) -> Option<Rc<DrawContext>> {
        None
    }
    fn add_view_object(&self, _o: Option<&Rc<dyn ViewObject3DInterface>>, _layer: i32, _priority: u32) -> bool {
        true
    }
    fn remove_view_object(&self, _o: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        true
    }
}

/// The render properties the preview's Init reads (BoolValue(33), the depth write): all false.
struct Props;
impl Object for Props {}
impl FakeRenderPropertiesInterface for Props {
    fn bool_value(&self, _id: u32) -> bool {
        false
    }
}

/// The texture binding factory the throwaway occupant's `StaticInit` keeps (no call on it here).
struct Textures;
impl Object for Textures {}
impl FakeTextureBindingFactoryInterface for Textures {}

/// A flat terrain at altitude 0 (16 m cells).
struct Flat;
impl Object for Flat {}
impl FakeTerrainMapInterface for Flat {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
    fn cell_width(&self) -> f32 {
        16.0
    }
}
impl FakeTerrainInterface for Flat {}

/// The World of a 64x64-cell city with the game's resources, a
/// flat terrain and the fake occupant manager. None without the game data.
fn city_world() -> Option<World> {
    city_world_with(&[])
}

/// [`city_world`] with extra classes.
fn city_world_with(extra: &[av_testkit::Class]) -> Option<World> {
    if !Dat::Game.installed() {
        eprintln!("skip: no game data");
        return None;
    }
    let om = FakeOccupantManager::new().rc();
    let city = FakeCity::new().with_size(1024.0, 1024.0).with_occupant_manager(om.clone()).rc();
    Some(
        World::builder()
            .classes(crate::CLASSES)
            .classes(extra)
            .bus()
            .resources(Dat::Game)
            .city(city)
            .terrain(Rc::new(Flat))
            .occupant_manager(om)
            .renderer(Rc::new(Renderer))
            .render_properties(Rc::new(Props))
            .texture_binding_factory(Rc::new(Textures))
            .sc4(Rc::new(App))
            .build(),
    )
}

fn tool(w: &World, ty: u32) -> Rc<dyn NetworkToolInterface> {
    let _ = w;
    let nm = NetworkManager::new();
    nm.get_network_tool(NetworkManager_eNetworkType(ty), true).expect("GetNetworkTool(create)")
}

/// Every network tool the manager makes (the base tool for kinds 0..3, 6, 8..12, the pipe tool for 4, the power line tool for 5, the subway tool for 7) answers the unknown interface (1), the network tool interface (0x0a74ca15) and the message target interface (0x452294aa). All three are the same object, and nothing else is answered. The message target face is the message-target subobject at offset 8 of the tool. Derived tools share this query behaviour.
/// Why: the message server and the view input controls reach the tool through those faces, and the view change (0xa6b79602) is delivered to the message target that Init subscribes.
#[test]
fn every_network_tool_answers_its_three_faces() {
    let qi =
        original!("cSC4NetworkTool::InterfaceLookup", "0x452294aa answers the cIGZMessageTarget2 subobject (+0x8)");
    let Some(w) = city_world() else { return };
    for ty in 0..=12u32 {
        let t = tool(&w, ty);
        let unk = w.role::<dyn Object, _>(&t).expect("Object");
        let target = w.role::<dyn MessageTarget2Interface, _>(&t).unwrap_or_else(|| panic!("{qi}: type {ty}"));
        assert_eq!(addr(&unk), addr(&t), "type {ty}");
        assert_eq!(addr(&target), addr(&t), "{qi}: type {ty}");
        assert!(w.role::<dyn NetworkOccupantInterface, _>(&t).is_none(), "type {ty}");
    }
}

/// Init subscribes the tool to the view change message 0xa6b79602 when a message server is present, and Shutdown removes that subscription.
/// Why: the message handler reads the new view rotation from that message's payload at offset 0x1d8, which sets the preview's orientation.
#[test]
fn init_subscribes_to_the_view_change_and_shutdown_drops_it() {
    let init = original!("cSC4NetworkTool::Init", "AddNotification(this+8, 0xa6b79602)");
    let shutdown = original!("cSC4NetworkTool::Shutdown", "RemoveNotification(this+8, 0xa6b79602)");
    let Some(w) = city_world() else { return };
    let t = tool(&w, 0);
    assert!(t.init(), "{init}");
    assert_eq!(w.subscriptions(&t), vec![<msg::ViewChanged as MessageId>::ID], "{init}");
    assert!(t.shutdown(), "{shutdown}");
    assert!(w.subscriptions(&t).is_empty(), "{shutdown}");
}

/// A tool with no solved cells costs nothing. When its cell list is empty the cell loop is skipped, so cost and height sum to 0, and no bridge, tunnel or intersection adds anything. The answer is the demolition cost field, which is 0 after Init.
#[test]
fn nothing_solved_costs_nothing() {
    let cost = original!("cSC4NetworkTool::GetCostOfSolution", "no solved cell, no bridge/tunnel/intersection: +0x480");
    let Some(w) = city_world() else { return };
    for ty in [0u32, 3, 6] {
        let t = tool(&w, ty);
        assert!(t.init());
        assert_eq!(t.get_cost_of_solution(), 0, "{cost}: type {ty}");
        t.shutdown();
    }
}

/// The dragger lays one cell per step of a straight line, both ends included: a road from (8, 20) to (40, 20) drags the 33 cells x = 8..=40 at z = 20 (the straight-x test cases for road, dirt road and light rail each place 33 occupants), in order from the start.
/// Segments are broken into straight and diagonal steps, then the cells of every step (first..=last) are collected into the dragged-cell list, which the getter returns.
/// Why: the cell count of a drag is the number of pieces and so the cost; an off-by-one would place a piece more or less than the game.
#[test]
fn the_dragger_lays_one_cell_per_step_of_a_straight_line() {
    let draw = original!("cSC4NetworkTool::DrawNetworkLine", "ComputeDraggedCells: first..=last of each step");
    let Some(w) = city_world() else { return };
    let t = tool(&w, 0);
    assert!(t.init());
    let (mut p0, mut p1) = (GridPoint { x: 8u32, y: 20u32 }, GridPoint { x: 40u32, y: 20u32 });
    t.set_anchor_points(&[p0, p1]);
    assert!(t.draw_network_line(&mut p0, &mut p1, false, NetworkManager_eNetworkType(0)), "{draw}");
    let mut cells = Vec::new();
    t.get_dragged_cells(&mut cells);
    let want: Vec<GridPoint<u32>> = (8..=40).map(|x| GridPoint { x, y: 20 }).collect();
    assert_eq!(cells, want, "{draw}");
    t.shutdown();
}

/// The record-as-file class `GetResourceAsFile` creates, so the tool's static init reads the
/// network rules (and with them each network type's placement parameters) from the game data.
const RULES_FILE: [av_testkit::Class; 1] =
    [av_testkit::Class::new(::av_lib::utility::CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE, || -> Rc<dyn Object> {
        ::av_lib::utility::DBSerialRecordAsFile::new(None)
    })];

/// Behaviour: a Street drag from (10, 10) to (14, 13) is straightened along its longer axis: the
/// end point becomes (14, 10) and the street drags the five cells x = 10..=14 at z = 10. The same
/// drag with the road tool keeps its end point (14, 13).
/// Why: `NetworkTool::Init` copies the network type's placement parameters into the tool, and
/// their byte 0x25 is 1 for Street only (`ReloadNetworkTypeInfo` sets it for type 3 right after
/// `LoadPlacementParams`, which clears it for every type). With that byte set,
/// `BreakIntoStraightAndDiagSegments` skips the diagonal snapping and moves the end point onto the
/// start's row (x distance larger) or column (otherwise), so a Street is never laid diagonally;
/// without it and without snapping the end point is left as dragged.
#[test]
fn the_street_tool_straightens_a_diagonal_drag() {
    let draw = original!(
        "cSC4NetworkTool::BreakIntoStraightAndDiagSegments",
        "placement byte 0x25 set: the end point is moved onto the start's row or column"
    );
    let Some(w) = city_world_with(&RULES_FILE) else { return };
    for (ty, end) in [(3u32, GridPoint { x: 14u32, y: 10u32 }), (0, GridPoint { x: 14, y: 13 })] {
        let t = tool(&w, ty);
        assert!(t.init());
        let (mut p0, mut p1) = (GridPoint { x: 10u32, y: 10u32 }, GridPoint { x: 14u32, y: 13u32 });
        t.set_anchor_points(&[p0, p1]);
        assert!(t.draw_network_line(&mut p0, &mut p1, false, NetworkManager_eNetworkType(ty)), "{draw}: type {ty}");
        assert_eq!(p1, end, "{draw}: type {ty}");
        if ty == 3 {
            let mut cells = Vec::new();
            t.get_dragged_cells(&mut cells);
            let want: Vec<GridPoint<u32>> = (10..=14).map(|x| GridPoint { x, y: 10 }).collect();
            assert_eq!(cells, want, "{draw}");
        }
        t.shutdown();
    }
}

/// Behaviour: a Street drag along an exact 45-degree diagonal, from (26, 4) to (34, 12), is laid on
/// the start's column: the end point becomes (26, 12) and the street drags the nine cells z = 4..=12
/// at x = 26, so the far corner (34, 12) gets no Street piece.
/// Why: with placement byte 0x25 set (Street), `BreakIntoStraightAndDiagSegments` keeps the x of
/// the start whenever the x distance is not larger than the z distance, so an equal-distance drag
/// goes onto the column.
#[test]
fn the_street_tool_lays_an_exact_diagonal_drag_on_the_start_column() {
    let draw = original!(
        "cSC4NetworkTool::BreakIntoStraightAndDiagSegments",
        "placement byte 0x25 set and equal x and z distances: the end point is moved onto the start's column"
    );
    let Some(w) = city_world_with(&RULES_FILE) else { return };
    let t = tool(&w, 3);
    assert!(t.init());
    let (mut p0, mut p1) = (GridPoint { x: 26u32, y: 4u32 }, GridPoint { x: 34u32, y: 12u32 });
    t.set_anchor_points(&[p0, p1]);
    assert!(t.draw_network_line(&mut p0, &mut p1, false, NetworkManager_eNetworkType(3)), "{draw}");
    assert_eq!(p1, GridPoint { x: 26, y: 12 }, "{draw}");
    let mut cells = Vec::new();
    t.get_dragged_cells(&mut cells);
    let want: Vec<GridPoint<u32>> = (4..=12).map(|y| GridPoint { x: 26, y }).collect();
    assert_eq!(cells, want, "{draw}");
    t.shutdown();
}
