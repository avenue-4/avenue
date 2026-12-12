//! The context the terrain's behaviour tests share (docs/CONTRACT-TESTS.md): a real Terrain and
//! SurfaceWater created by CLSID and put in `SL::spTerrain` / `SL::spSurfaceWater`, the city as a
//! fake by interface, the app's new-city specification, a recording simulator, the bus and, when
//! the game is installed, the shipped tunables (`Dat::Game` with the exemplar and FSH readers).
#![allow(dead_code, reason = "each test binary uses a different subset of this shared module")]

use std::cell::RefCell;
use std::rc::Rc;

use av_testkit::api::*;
use framework::cast::*;

pub const CLSID_TERRAIN: u32 = 0xe98f_9525;
pub const CLSID_SURFACE_WATER: u32 = 0x0b8d_a7db;
/// The record group of every terrain record (the terrain's CLSID).
pub const GROUP: u32 = 0xe98f_9525;
/// `SaveMiscTerrainData`'s type, `SaveAltitudes`' (and the edges'), `SaveVertexProperties`'.
pub const T_MISC: u32 = 0x8a91_e7e3;
pub const T_ALT: u32 = 0xa9dd_6ff4;
pub const T_PROPS: u32 = 0x8a91_e7e0;

/// A city of `cells` x `cells` cells, not established, with none of the simulators the terrain
/// asks for (weather, flora, effects).
pub struct City {
    pub cells: i32,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_count_x(&self) -> i32 {
        self.cells
    }
    fn cell_count_z(&self) -> i32 {
        self.cells
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
    fn size_x(&self) -> f32 {
        self.cells.to_f32_lossy() * 16.0
    }
    fn size_z(&self) -> f32 {
        self.cells.to_f32_lossy() * 16.0
    }
    fn cell_is_in_bounds(&self, x: i32, z: i32) -> bool {
        (0..self.cells).contains(&x) && (0..self.cells).contains(&z)
    }
    fn get_city_size_type(&self) -> i32 {
        0
    }
    fn get_weather_simulator(&self) -> Option<Rc<dyn WeatherSimulatorInterface>> {
        None
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        None
    }
    fn get_effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        None
    }
    fn get_established(&self) -> bool {
        false
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
}

/// A city of `cells_x` x `cells_z` cells of the giant size class (3), as a mod opens one: any rectangle
/// of region units up to a whole region. Not established, with none of the simulators the terrain asks for.
pub struct GiantCity {
    pub cells_x: i32,
    pub cells_z: i32,
}
impl Object for GiantCity {}
impl FakeCityInterface for GiantCity {
    fn cell_count_x(&self) -> i32 {
        self.cells_x
    }
    fn cell_count_z(&self) -> i32 {
        self.cells_z
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
    fn size_x(&self) -> f32 {
        self.cells_x.to_f32_lossy() * 16.0
    }
    fn size_z(&self) -> f32 {
        self.cells_z.to_f32_lossy() * 16.0
    }
    fn cell_is_in_bounds(&self, x: i32, z: i32) -> bool {
        (0..self.cells_x).contains(&x) && (0..self.cells_z).contains(&z)
    }
    fn get_city_size_type(&self) -> i32 {
        3
    }
    fn get_weather_simulator(&self) -> Option<Rc<dyn WeatherSimulatorInterface>> {
        None
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        None
    }
    fn get_effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        None
    }
    fn get_established(&self) -> bool {
        false
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
}

/// The new-city specification read when creating a terrain, with no region set.
pub struct App {
    pub spec: Rc<NewCitySpec>,
}
impl Object for App {}
impl FakeApplicationInterface for App {
    fn get_new_city_specification(&self) -> Rc<NewCitySpec> {
        self.spec.clone()
    }
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        None
    }
    fn register_shutdown_callback_function(
        &self,
        _f: Option<fn(*mut std::ffi::c_void) -> bool>,
        _c: *mut std::ffi::c_void,
    ) -> bool {
        true
    }
    fn unregister_shutdown_callback_function(
        &self,
        _f: Option<fn(*mut std::ffi::c_void) -> bool>,
        _c: *mut std::ffi::c_void,
    ) {
    }
}

/// `SL::spSimulator`: records `AddAgent` (priority, name, flags).
#[derive(Default)]
pub struct Sim {
    pub agents: RefCell<Vec<(i32, String, u32)>>,
}
impl Object for Sim {}
impl FakeSimulatorInterface for Sim {
    fn add_agent(&self, _t: Option<&TargetRef>, priority: i32, name: &framework::EngineString, flags: u32) -> bool {
        self.agents.borrow_mut().push((priority, name.to_string(), flags));
        true
    }
    fn remove_agent_by_target(&self, _t: Option<&TargetRef>) -> bool {
        true
    }
}

/// A traffic network map holding no networks, as queried when checking whether surface water is navigable.
pub struct NoNetworks;
impl Object for NoNetworks {}
impl FakeTrafficNetworkMapInterface for NoNetworks {
    fn find_network_occupant_of_type(
        &self,
        _x: i32,
        _z: i32,
        _t: u32,
        _b: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        None
    }
}

/// `SL::spOccupantManager` with no occupant anywhere.
pub struct NoOccupants;
impl Object for NoOccupants {}
impl FakeOccupantManagerInterface for NoOccupants {
    fn get_occupants_by_standard_city_cells(
        &self,
        _out: &mut Vec<Rc<dyn OccupantInterface>>,
        _a: Option<&[i32; 2]>,
        _b: Option<&[i32; 2]>,
        _t: u32,
        _f: u32,
    ) -> bool {
        false
    }
}

pub struct Terrain {
    pub w: World,
    pub t: Rc<dyn TerrainInterface>,
    pub sim: Rc<Sim>,
    pub cells: i32,
    /// Whether the shipped tunables were read (the game is installed).
    pub real: bool,
}

impl Terrain {
    /// The vertex count per side.
    pub fn n(&self) -> i32 {
        self.cells + 1
    }
    pub fn alt(&self, x: i32, z: i32) -> f32 {
        self.t.get_altitude_at_vertex(x, z)
    }
    pub fn depth(&self, x: i32, z: i32) -> f32 {
        self.t.get_water_depth_at_vertex(x, z)
    }
    /// Every vertex altitude, row by row.
    pub fn altitudes(&self) -> Vec<f32> {
        let n = self.n();
        (0..n).flat_map(|z| (0..n).map(move |x| (x, z))).map(|(x, z)| self.alt(x, z)).collect()
    }
    pub fn surface_water(&self) -> Rc<dyn SurfaceWaterInterface> {
        self.w.instance::<dyn SurfaceWaterInterface>(CLSID_SURFACE_WATER).expect("cSTESurfaceWater")
    }
    /// Whether the shipped tunables were read; false, after saying so, skips the test: its expected values come from
    /// the game's exemplars, so without the game data it would check nothing. (Under the `AVENUE_NO_SKIP` merge gate a
    /// missing install already failed when the terrain was built.)
    #[must_use]
    pub fn has_game_data(&self) -> bool {
        if !self.real {
            eprintln!("skip: needs the game data: SimCity_1.dat is not installed (set AVENUE_GAMEDATA)");
        }
        self.real
    }
    /// The serializable face (Serializable, 0xe4fda3d4).
    pub fn serializable(&self) -> Rc<dyn Serializable> {
        self.w.instance::<dyn Serializable>(CLSID_TERRAIN).expect("cSTETerrain answers cIGZSerializable")
    }
}

/// A terrain of `cells` x `cells` cells after initialisation, which initialises the surface water and, with nothing loaded, runs the terrain's create step.
/// `obliterated`: the segment loaded instead of that create step.
pub fn terrain_with(cells: i32, obliterated: Option<Rc<dyn PersistDBSegment>>) -> Terrain {
    terrain_of_city(Rc::new(City { cells }), cells, obliterated)
}

/// A terrain of a giant city of `cells_x` x `cells_z` cells after initialisation, like [`terrain_with`]. Its `cells`
/// is the x count: the helpers that assume a square terrain ([`Terrain::n`], [`Terrain::altitudes`]) do not apply.
pub fn giant_terrain_with(cells_x: i32, cells_z: i32, obliterated: Option<Rc<dyn PersistDBSegment>>) -> Terrain {
    terrain_of_city(Rc::new(GiantCity { cells_x, cells_z }), cells_x, obliterated)
}

/// The terrain of `city` after initialisation (see [`terrain_with`]).
fn terrain_of_city(city: Rc<dyn CityInterface>, cells: i32, obliterated: Option<Rc<dyn PersistDBSegment>>) -> Terrain {
    let spec = Rc::new(NewCitySpec::default());
    *spec.obliterated_segment.borrow_mut() = obliterated;
    let sim = Rc::new(Sim::default());
    let real = Dat::Game.installed();
    let mut b = World::builder()
        .classes(av_terrain::CLASSES)
        .city(city)
        .sc4(Rc::new(App { spec }))
        .simulator(sim.clone())
        .traffic_network_map(Rc::new(NoNetworks))
        .occupant_manager(Rc::new(NoOccupants))
        .bus()
        .terrain_of(CLSID_TERRAIN)
        .terrain_map_of(CLSID_TERRAIN)
        .surface_water_of(CLSID_SURFACE_WATER);
    if real {
        b = b.resources(Dat::Game).dat_readers();
    } else {
        eprintln!("the game is not installed: the terrain runs on its compiled-in tunables");
        b = b.no_resources();
    }
    let w = b.build();
    let t = w.instance::<dyn TerrainInterface>(CLSID_TERRAIN).expect("cSTETerrain");
    assert!(t.init(), "cSTETerrain::Init returns true");
    Terrain { w, t, sim, cells, real }
}

pub fn terrain(cells: i32) -> Terrain {
    terrain_with(cells, None)
}

pub fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

/// Reads little-endian fields of a record.
pub struct Fields<'a>(pub &'a [u8], pub usize);
impl Fields<'_> {
    pub fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes(self.0[self.1..self.1 + 2].try_into().unwrap());
        self.1 += 2;
        v
    }
    pub fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.0[self.1..self.1 + 4].try_into().unwrap());
        self.1 += 4;
        v
    }
    pub fn f32(&mut self) -> f32 {
        f32::from_bits(self.u32())
    }
    pub fn left(&self) -> usize {
        self.0.len() - self.1
    }
}
