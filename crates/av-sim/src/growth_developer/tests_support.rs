//! Shared fixtures of the growth developer tests: real sim grids over a small city, and fakes of
//! the services the developer reads.
use super::*;
use ::av_lib::sim_grid::{SimGrid, SimGridCity, SimGridValue};
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeDemandInterface, FakeDemandSimulatorInterface, FakeLotInterface,
    FakeNeighborsSimulatorInterface, FakeRegionalCityInterface, FakeSimulatorInterface, FakeTractDeveloperInterface,
    FakeZoneManagerInterface,
};

/// A square city of `0` cells per side, 16 m wide each.
pub(super) struct Dims(pub i32);

impl SimGridCity for Dims {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.0
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

pub(super) fn grid<T: SimGridValue + 'static>(tract: i32, cells: i32) -> Rc<dyn SimGridInterface<T>>
where
    SimGrid<T>: SimGridInterface<T>,
{
    let g = SimGrid::<T>::new();
    g.set_tract_size_on(tract, &Dims(cells));
    g
}

/// A developer whose six grids cover a city of `cells` cells with tracts of `tract` cells.
pub(super) fn developer(tract: i32, cells: i32) -> Rc<GrowthDeveloper> {
    let d = GrowthDeveloper::new();
    *d.zoned_cell_count_map.borrow_mut() = Some(grid::<u8>(tract, cells));
    *d.working_desirability_map.borrow_mut() = Some(grid::<i16>(tract, cells));
    *d.desirability_map.borrow_mut() = Some(grid::<i16>(tract, cells));
    *d.population_map.borrow_mut() = Some(grid::<i16>(tract, cells));
    *d.capacity_map.borrow_mut() = Some(grid::<u16>(tract, cells));
    *d.max_capacity_map.borrow_mut() = Some(grid::<u16>(tract, cells));
    *d.scan_iterator_mut() = Some(Box::new(GrowthScanIterator::default()));
    d
}

pub(super) fn working(d: &GrowthDeveloper) -> Rc<dyn SimGridInterface<i16>> {
    d.working_desirability_map.borrow().clone().unwrap()
}

pub(super) fn curve(points: &[(f32, f32)]) -> ResponseCurve {
    let mut c = ResponseCurve::new();
    let p: Vec<_> = points.iter().map(|&(x, y)| GridPoint { x, y }).collect();
    c.set_response_curve_data(&p);
    c
}

pub(super) fn boxed(points: &[(f32, f32)]) -> Box<ResponseCurve> {
    Box::new(curve(points))
}

/// The building development simulator: one building purpose, a max capacity of ten per zone number,
/// and a recording tract developer.
pub(super) struct Bds {
    pub purpose: u32,
    pub cap_per_zone: f32,
    pub multiplier: f32,
    pub tract: Rc<Tracts>,
}

impl Bds {
    pub fn new(purpose: u32) -> Rc<Bds> {
        Rc::new(Bds { purpose, cap_per_zone: 10.0, multiplier: 1.0, tract: Rc::new(Tracts::default()) })
    }
}

impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_profile(&self, _value: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: self.purpose, ..Default::default() })
    }
    fn get_max_capacity(
        &self,
        zone_type: ZoneManager_ZoneType,
        _purpose_type: BuildingOccupant_PurposeType,
        _wealth_type: BuildingOccupant_WealthType,
    ) -> f32 {
        zone_type.0.to_f32_lossy() * self.cap_per_zone
    }
    fn get_special_buildings(&self) -> Vec<Rc<dyn OccupantInterface>> {
        Vec::new()
    }
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        Some(self.tract.clone())
    }
    fn get_stage_population_multiplier(&self) -> f32 {
        self.multiplier
    }
}

/// Records the tracts whose population was updated.
#[derive(Default)]
pub(super) struct Tracts(pub RefCell<Vec<(i32, i32)>>);

impl Object for Tracts {}
impl FakeTractDeveloperInterface for Tracts {
    fn update_population(&self, growth_profile: &BuildingDevelopmentSimulator_GrowthProfile) {
        self.0.borrow_mut().push((growth_profile.value_8, growth_profile.density_type));
    }
}

/// A lot with a capacity, a size, a cell rectangle and a location.
pub(super) struct Lot {
    pub capacity: i32,
    pub size: (u8, u8),
    pub rect: (i32, i32, i32, i32),
    pub location: (i32, i32),
}

impl Object for Lot {
    framework::interfaces! { Lot { dyn LotInterface, dyn Object } }
}
impl FakeLotInterface for Lot {
    fn get_capacity_by_developer_type(
        &self,
        _developer_type: BuildingDevelopmentSimulator_DeveloperType,
        _use_configuration: bool,
    ) -> i32 {
        self.capacity
    }
    fn get_size(&self, out_width: &mut u8, out_depth: &mut u8) {
        (*out_width, *out_depth) = self.size;
    }
    fn get_bounding_rect(&self, out_rect: &mut GridRect<i32>) {
        let (x1, y1, x2, y2) = self.rect;
        *out_rect = GridRect { x1, y1, x2, y2 };
    }
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.location;
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        None
    }
}

/// A zone manager over a map of `(x, z) -> zone`; other cells are unzoned.
pub(super) struct Zones(pub BTreeMap<(i32, i32), i32>);

impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, x: i32, y: i32) -> i32 {
        self.0.get(&(x, y)).copied().unwrap_or(0)
    }
}

/// A simulator whose date number is stored.
pub(super) struct Clock(pub Cell<i32>);

impl Object for Clock {}
impl FakeSimulatorInterface for Clock {
    fn get_sim_date_number(&self) -> i32 {
        self.0.get()
    }
}

/// A demand with a stored supply value; it records what is added to its demand value.
#[derive(Default)]
pub(super) struct Demand {
    pub supply: f32,
    pub added: RefCell<Vec<f32>>,
}

impl Object for Demand {}
impl FakeDemandInterface for Demand {
    fn query_supply_value(&self) -> f32 {
        self.supply
    }
    fn add_to_demand_value(&self, value: f32) -> bool {
        self.added.borrow_mut().push(value);
        true
    }
}

/// A demand simulator answering the supply value stored for each demand id.
pub(super) struct Demands(pub BTreeMap<u32, f32>);

impl Object for Demands {}
impl FakeDemandSimulatorInterface for Demands {
    fn get_demand(&self, value: u32, _region: u32) -> Option<Rc<dyn DemandInterface>> {
        let supply = *self.0.get(&value).expect("a demand the test set up");
        Some(Rc::new(Demand { supply, ..Default::default() }))
    }
}

struct City;
impl Object for City {}
impl FakeRegionalCityInterface for City {}

/// A neighbours simulator with `connected` connected cities out of `all` reachable ones.
pub(super) struct Neighbors {
    pub connected: usize,
    pub all: usize,
}

impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_connected_cities(&self, out: &mut Vec<Rc<dyn RegionalCityInterface>>, _include_unestablished: bool) {
        for _ in 0..self.connected {
            out.push(Rc::new(City));
        }
    }
    fn get_all_connected_cities(&self, out: &mut Vec<Rc<dyn RegionalCityInterface>>, _include_unestablished: bool) {
        for _ in 0..self.all {
            out.push(Rc::new(City));
        }
    }
}
