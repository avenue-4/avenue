//! Hand-written test doubles shared by the model-maker, placement, pipe-tool and subway-tool
//! tests: an occupant whose typed views (network piece, building, prop, flora, power line, ...)
//! each test chooses, a network occupant that answers its flags, an underground occupant that
//! records how a tool set it up, a terrain with a fixed cell width and per-vertex altitudes, and
//! property helpers for uint32 lists, bools and uint8 lists.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use av_testkit::{FakePropertyHolder, FakeValue};
use framework::cast::*;

use crate::network_tool::CellInfoFields;
use crate::network_world_cache::NetworkCellInfo;
use crate::pipe_tool::create_underground_tool_occupant;
use crate::underground_network_tool::{UndergroundNetworkTool, UndergroundToolOccupant};

/// A property holder seeded with the given uint32-list properties.
pub(crate) fn holder_with(props: &[(u32, &[u32])]) -> Rc<FakePropertyHolder> {
    let h = Rc::new(FakePropertyHolder::default());
    for (id, values) in props {
        h.set(*id, FakeValue::Uint32s(values.to_vec()));
    }
    h
}

/// Stores a single uint32 property.
pub(crate) fn set_u32(h: &FakePropertyHolder, id: u32, v: u32) {
    h.set(id, FakeValue::Uint32(v));
}

/// Stores a bool property.
pub(crate) fn set_bool(h: &FakePropertyHolder, id: u32, v: bool) {
    h.set(id, FakeValue::Bool(v));
}

/// Stores a uint8-list property (the stored list type of station-type and similar byte lists).
pub(crate) fn set_u8s(h: &FakePropertyHolder, id: u32, bytes: &[u8]) {
    let p: Rc<dyn PropertyInterface> =
        Rc::new(U8sProperty { id, value: Rc::new(U8sVariant(RefCell::new(bytes.to_vec()))) });
    PropertyHolderInterface::add_property(h, Some(&p), true);
}

/// A uint8-array variant: the array type tag (uint8 with the array flag), its count and its bytes.
struct U8sVariant(RefCell<Vec<u8>>);

impl Object for U8sVariant {}

impl FakeVariantInterface for U8sVariant {
    fn get_type(&self) -> u32 {
        0x8002
    }
    fn get_count(&self) -> u32 {
        u32::try_from(self.0.borrow().len()).expect("short list")
    }
    fn ref_uint8(&self) -> *mut u8 {
        self.0.borrow_mut().as_mut_ptr()
    }
}

struct U8sProperty {
    id: u32,
    value: Rc<U8sVariant>,
}

impl Object for U8sProperty {}

impl FakePropertyInterface for U8sProperty {
    fn get_property_id(&self) -> u32 {
        self.id
    }
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
}

/// A network occupant answering a fixed network flag word; `has_any_network_flag` tests the
/// asked mask against it and records each mask it was asked.
#[derive(Default)]
pub(crate) struct Net {
    pub flags: Cell<u32>,
    pub asked: RefCell<Vec<u32>>,
}

impl Net {
    pub(crate) fn with_flags(flags: u32) -> Rc<Net> {
        Rc::new(Net { flags: Cell::new(flags), asked: RefCell::default() })
    }
}

impl Object for Net {}

impl FakeNetworkOccupantInterface for Net {
    fn get_network_flag(&self) -> u32 {
        self.flags.get()
    }
    fn has_any_network_flag(&self, any_network_flag: u32) -> bool {
        self.asked.borrow_mut().push(any_network_flag);
        self.flags.get() & any_network_flag != 0
    }
}

/// A building with a fixed orientation.
pub(crate) struct Building(pub i32);
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_orientation(&self) -> i32 {
        self.0
    }
}

/// A prop with a fixed orientation and state.
pub(crate) struct Prop {
    pub orientation: u32,
    pub state: u32,
}
impl Object for Prop {}
impl FakePropOccupantInterface for Prop {
    fn get_orientation(&self) -> u32 {
        self.orientation
    }
    fn get_state(&self) -> u32 {
        self.state
    }
}

/// A flora item with a fixed orientation and state.
pub(crate) struct Flora {
    pub orientation: i32,
    pub state: i32,
}
impl Object for Flora {}
impl FakeFloraOccupantInterface for Flora {
    fn get_orientation(&self) -> i32 {
        self.orientation
    }
    fn get_state(&self) -> i32 {
        self.state
    }
}

/// A landfill tile with a fixed orientation.
pub(crate) struct Landfill(pub i32);
impl Object for Landfill {}
impl FakeLandfillOccupantInterface for Landfill {
    fn get_orientation(&self) -> i32 {
        self.0
    }
}

/// A building foundation with a fixed orientation.
pub(crate) struct Foundation(pub i32);
impl Object for Foundation {}
impl FakeFoundationOccupantInterface for Foundation {
    fn get_orientation(&self) -> i32 {
        self.0
    }
}

/// A power line (no behaviour needed: only its presence is asked).
pub(crate) struct PowerLine;
impl Object for PowerLine {}
impl FakePowerLineOccupantInterface for PowerLine {}

/// A power pole (no behaviour needed: only its presence is asked).
pub(crate) struct PowerPole;
impl Object for PowerPole {}
impl FakePowerPoleOccupantInterface for PowerPole {}

/// An occupant whose typed views each test chooses. Every view defaults to absent, the type to
/// 0, the flags to 0, and the property holder to an empty one.
pub(crate) struct Occ {
    pub ty: u32,
    pub flags: u32,
    pub holder: Option<Rc<FakePropertyHolder>>,
    pub groups: Vec<u32>,
    pub network: Option<Rc<Net>>,
    pub building: Option<Rc<Building>>,
    pub prop: Option<Rc<Prop>>,
    pub flora: Option<Rc<Flora>>,
    pub landfill: Option<Rc<Landfill>>,
    pub foundation: Option<Rc<Foundation>>,
    pub power_line: bool,
    pub power_pole: bool,
    pub underground: Option<UndergroundPieceKind>,
    pub pipe_connection: Option<Rc<dyn OccupantInterface>>,
    /// Every `set_highlight(kind, b)` the code under test made.
    pub highlights: RefCell<Vec<(i32, bool)>>,
    /// How many times the property holder was asked for.
    pub holder_asks: Cell<u32>,
}

impl Default for Occ {
    fn default() -> Self {
        Occ {
            ty: 0,
            flags: 0,
            holder: Some(Rc::new(FakePropertyHolder::default())),
            groups: Vec::new(),
            network: None,
            building: None,
            prop: None,
            flora: None,
            landfill: None,
            foundation: None,
            power_line: false,
            power_pole: false,
            underground: None,
            pipe_connection: None,
            highlights: RefCell::default(),
            holder_asks: Cell::new(0),
        }
    }
}

impl Occ {
    /// The seeded property holder (panics for an occupant built without one).
    pub(crate) fn props(&self) -> &FakePropertyHolder {
        self.holder.as_deref().expect("occupant has a holder")
    }
}

/// `Rc<Occ>` as `Rc<dyn OccupantInterface>`.
pub(crate) fn dyn_occ(o: &Rc<Occ>) -> Rc<dyn OccupantInterface> {
    o.clone()
}

impl Object for Occ {}

impl FakeOccupantInterface for Occ {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.holder_asks.set(self.holder_asks.get() + 1);
        self.holder.clone().map(|h| h as Rc<dyn PropertyHolderInterface>)
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn is_flag_set(&self, flag_bit: u32) -> bool {
        self.flags & flag_bit != 0
    }
    fn set_highlight(&self, kind: i32, b: bool) {
        self.highlights.borrow_mut().push((kind, b));
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.groups.contains(&group)
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.network.clone().map(|n| n as Rc<dyn NetworkOccupantInterface>)
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building.clone().map(|b| b as Rc<dyn BuildingOccupantInterface>)
    }
    fn as_prop_occupant(&self) -> Option<Rc<dyn PropOccupantInterface>> {
        self.prop.clone().map(|p| p as Rc<dyn PropOccupantInterface>)
    }
    fn as_flora_occupant(&self) -> Option<Rc<dyn FloraOccupantInterface>> {
        self.flora.clone().map(|f| f as Rc<dyn FloraOccupantInterface>)
    }
    fn as_landfill_occupant(&self) -> Option<Rc<dyn LandfillOccupantInterface>> {
        self.landfill.clone().map(|l| l as Rc<dyn LandfillOccupantInterface>)
    }
    fn as_foundation_occupant(&self) -> Option<Rc<dyn FoundationOccupantInterface>> {
        self.foundation.clone().map(|f| f as Rc<dyn FoundationOccupantInterface>)
    }
    fn as_power_line_occupant(&self) -> Option<Rc<dyn PowerLineOccupantInterface>> {
        self.power_line.then(|| Rc::new(PowerLine) as Rc<dyn PowerLineOccupantInterface>)
    }
    fn as_power_pole_occupant(&self) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
        self.power_pole.then(|| Rc::new(PowerPole) as Rc<dyn PowerPoleOccupantInterface>)
    }
    fn underground_piece_kind(&self) -> Option<UndergroundPieceKind> {
        self.underground
    }
    fn as_pipe_connection_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.pipe_connection.clone()
    }
}

/// An underground occupant that records how the tool set it up.
#[derive(Default)]
pub(crate) struct Recorder {
    pub network_flag: Cell<u32>,
    pub init_corners: RefCell<Option<[[f32; 3]; 4]>>,
    pub terrain_heights: Cell<[f32; 4]>,
    pub edge_types: RefCell<Vec<(u32, u32)>>,
    pub demolition_cost: Cell<Option<i64>>,
}

impl Object for Recorder {}

impl FakeNetworkOccupantInterface for Recorder {
    fn init(&self, values: &[[f32; 3]; 4]) -> bool {
        *self.init_corners.borrow_mut() = Some(*values);
        true
    }
    fn set_network_flag(&self, network_flag: u32) {
        self.network_flag.set(network_flag);
    }
    fn get_network_flag(&self) -> u32 {
        self.network_flag.get()
    }
    fn set_edge_types_flag(&self, network_type: NetworkManager_eNetworkType, edge_types_flag: u32) {
        self.edge_types.borrow_mut().push((network_type.0, edge_types_flag));
    }
    fn set_cost_of_demolition(&self, cost_of_demolition: i64) {
        self.demolition_cost.set(Some(cost_of_demolition));
    }
}

impl UndergroundToolOccupant for Recorder {
    fn set_highlight(&self, _a: i32, _b: bool) {}
    fn set_vertex_heights_103(&self, _h: &[f32; 4]) {}
    fn create_geometry(&self, _b: bool) {}
    fn create_walls(&self, _b: bool) {}
    fn create_floor(&self, _b: bool) {}
    fn create_highlight(&self, _b: bool) {}
    fn get_terrain_heights(&self, h: &mut [f32; 4]) {
        *h = self.terrain_heights.get();
    }
    fn set_terrain_heights(&self, h: &[f32; 4]) {
        self.terrain_heights.set(*h);
    }
}

thread_local! {
    /// The recorder the `new_recorder` constructor hands out (a fresh one when none is stored).
    static NEXT_RECORDER: RefCell<Option<Rc<Recorder>>> = const { RefCell::new(None) };
}

/// Makes `new_recorder` hand out `r`.
pub(crate) fn hand_out(r: &Rc<Recorder>) {
    NEXT_RECORDER.with(|c| *c.borrow_mut() = Some(r.clone()));
}

/// The occupant constructor the tools call through their hooks: the stored recorder, or a new one.
pub(crate) fn new_recorder() -> Rc<dyn UndergroundToolOccupant> {
    NEXT_RECORDER.with(|c| c.borrow().clone()).unwrap_or_default()
}

/// The shared underground tuning (piece depth, depth switch, intersection height).
pub(crate) fn tuning() -> (f32, bool, f32) {
    crate::thread_state::THREAD_STATE
        .with(|t| (t.k_piece_depth.get(), t.k_use_piece_depth.get(), t.k_piece_intersection_height.get()))
}

/// Puts the shared underground tuning back as it was when captured, on drop: building an
/// occupant copies the tool's tuning into it.
pub(crate) struct RestoreTuning((f32, bool, f32));

impl RestoreTuning {
    pub(crate) fn capture() -> RestoreTuning {
        RestoreTuning(tuning())
    }
}

impl Drop for RestoreTuning {
    fn drop(&mut self) {
        let (depth, use_depth, height) = self.0;
        crate::underground_occupant::set_tuning_params(depth, use_depth, height);
    }
}

/// A solved cell at (x, z) with the given network types, corner heights 1..4, vertex indices
/// 100..103 and an edge-type word per network type (0x100 + type).
pub(crate) fn solved_cell(x: u32, z: u32, types: u32) -> NetworkCellInfo {
    let mut c = NetworkCellInfo { words_00: [x, z, types], ..NetworkCellInfo::default() };
    for k in 0..4 {
        c.set_height(k, 1.0 + k.to_f32_lossy());
        c.set_word_at(0xb0 + 4 * k, 100 + u32::try_from(k).expect("small"));
    }
    for (t, n) in c.neighborhoods.iter_mut().enumerate() {
        *n = TileNeighborhoodCompact(0x100 + i32::try_from(t).expect("small"));
    }
    c
}

/// What building an underground occupant left behind: the occupant, the corners it got and the
/// shared tuning right after.
pub(crate) struct Built {
    pub rec: Rc<Recorder>,
    pub corners: [[f32; 3]; 4],
    pub tuning: (f32, bool, f32),
}

/// Builds the underground occupant of `c` for `tool` with a fresh recorder, checks the recorder is
/// what comes out, and restores the shared tuning afterwards.
pub(crate) fn build_occupant(tool: &UndergroundNetworkTool, ground: &Ground, c: &mut NetworkCellInfo) -> Built {
    let _keep = RestoreTuning::capture();
    let rec = Rc::new(Recorder::default());
    hand_out(&rec);
    let (mut out, mut corners) = (None, [[0.0; 3]; 4]);
    create_underground_tool_occupant(tool, ground, c, &mut out, &mut corners, new_recorder);
    let out = out.expect("an occupant");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&out), Rc::as_ptr(&rec)), "the new occupant is handed out");
    Built { rec, corners, tuning: tuning() }
}

/// A terrain with a fixed cell width whose altitude at vertex index `i` is `base + i`; it records
/// each vertex index it was asked.
pub(crate) struct Ground {
    pub width: f32,
    pub base: f32,
    pub asked: RefCell<Vec<i32>>,
}

impl Ground {
    pub(crate) fn new(width: f32, base: f32) -> Rc<Ground> {
        Rc::new(Ground { width, base, asked: RefCell::default() })
    }
}

impl Object for Ground {}

impl FakeTerrainMapInterface for Ground {
    fn cell_width(&self) -> f32 {
        self.width
    }
    fn get_altitude_by_index(&self, index: i32) -> f32 {
        self.asked.borrow_mut().push(index);
        self.base + index.to_f32_lossy()
    }
}

impl FakeTerrainInterface for Ground {}

/// The application face the tool's static init needs (registering a shutdown callback).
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

/// A renderer without a draw context that accepts view objects.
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

/// Render properties that answer false to every bool.
struct RenderProps;
impl Object for RenderProps {}
impl FakeRenderPropertiesInterface for RenderProps {
    fn bool_value(&self, _id: u32) -> bool {
        false
    }
}

/// A texture binding factory nothing is asked of.
struct Textures;
impl Object for Textures {}
impl FakeTextureBindingFactoryInterface for Textures {}

/// Flat dry ground with 16 m cells over a 64x64-cell city.
struct FlatGround;
impl Object for FlatGround {}
impl FakeTerrainMapInterface for FlatGround {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        FLAT_ALTITUDE
    }
    fn get_altitude_by_index(&self, _index: i32) -> f32 {
        FLAT_ALTITUDE
    }
    fn get_altitude_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        FLAT_ALTITUDE
    }
    fn get_cell_corner_altitudes(&self, _x: u32, _z: u32, out_values: &mut [f32; 4]) {
        *out_values = [FLAT_ALTITUDE; 4];
    }
    fn cell_width(&self) -> f32 {
        16.0
    }
    fn cell_count_x(&self) -> i32 {
        FLAT_CELLS
    }
    fn cell_count_z(&self) -> i32 {
        FLAT_CELLS
    }
    fn get_vert_index(&self, x: i32, z: i32) -> i32 {
        z * (FLAT_CELLS + 1) + x
    }
    fn get_vertex(&self, value: i32, x: &mut i32, z: &mut i32) {
        *x = value % (FLAT_CELLS + 1);
        *z = value / (FLAT_CELLS + 1);
    }
    fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
        let size = 16.0 * FLAT_CELLS.to_f32_lossy();
        (0.0..size).contains(&x) && (0.0..size).contains(&z)
    }
    fn min_height(&self) -> f32 {
        0.0
    }
    fn max_height(&self) -> f32 {
        FLAT_ALTITUDE
    }
    fn min_allowed_height(&self) -> f32 {
        0.0
    }
    fn max_allowed_height(&self) -> f32 {
        5000.0
    }
    fn get_sea_level(&self) -> f32 {
        250.0
    }
    fn get_water_level_by_index(&self, _index: i32) -> f32 {
        250.0
    }
    fn get_water_level_xz(&self, _x: f32, _z: f32) -> f32 {
        250.0
    }
    fn get_water_depth_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        0.0
    }
    fn cell_has_water(&self, _x: u32, _z: u32) -> bool {
        false
    }
    fn cell_has_land(&self, _x: u32, _z: u32) -> bool {
        true
    }
    fn is_land_vertex(&self, _x: u32, _z: u32) -> bool {
        true
    }
    fn is_water_vertex(&self, _x: u32, _z: u32) -> bool {
        false
    }
    fn is_sea_vertex(&self, _x: u32, _z: u32) -> bool {
        false
    }
}

/// The flat ground's altitude: above the 250 m sea level, as dry land is.
const FLAT_ALTITUDE: f32 = 300.0;
/// The flat ground's cells per side (a small city).
const FLAT_CELLS: i32 = 64;
impl FakeTerrainInterface for FlatGround {}

/// A 64x64-cell city over the installed game's data, with flat ground and the network rules
/// readable, so a tool's init loads its real placement parameters. None without the game data.
pub(crate) fn rules_world() -> Option<av_testkit::World> {
    use av_testkit::{Dat, FakeCity, FakeOccupantManager, World};
    if !Dat::Game.installed() {
        eprintln!("skip: no game data");
        return None;
    }
    let rules =
        [av_testkit::Class::new(::av_lib::utility::CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE, || -> Rc<dyn Object> {
            ::av_lib::utility::DBSerialRecordAsFile::new(None)
        })];
    let om = FakeOccupantManager::new().rc();
    let city = FakeCity::new().with_size(1024.0, 1024.0).with_occupant_manager(om.clone()).rc();
    Some(
        World::builder()
            .classes(crate::CLASSES)
            .classes(&rules)
            .bus()
            .resources(Dat::Game)
            .city(city)
            .terrain(Rc::new(FlatGround))
            .occupant_manager(om)
            .renderer(Rc::new(Renderer))
            .render_properties(Rc::new(RenderProps))
            .texture_binding_factory(Rc::new(Textures))
            .sc4(Rc::new(App))
            .build(),
    )
}

/// Drags `tool` from `a` to `b` (both anchors), returning whether the line was drawn, the end point
/// as the tool left it, and the dragged cells.
pub(crate) fn drag(
    tool: &Rc<dyn NetworkToolInterface>,
    a: (u32, u32),
    b: (u32, u32),
    network_type: u32,
) -> (bool, GridPoint<u32>, Vec<GridPoint<u32>>) {
    let (mut p0, mut p1) = (GridPoint { x: a.0, y: a.1 }, GridPoint { x: b.0, y: b.1 });
    tool.set_anchor_points(&[p0, p1]);
    let ok = tool.draw_network_line(&mut p0, &mut p1, false, NetworkManager_eNetworkType(network_type));
    let mut cells = Vec::new();
    tool.get_dragged_cells(&mut cells);
    (ok, p1, cells)
}
