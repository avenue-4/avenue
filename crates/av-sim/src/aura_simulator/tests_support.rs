//! Shared fixtures of the aura simulator tests: real grids over a small city, lots and a lot list.

use super::*;
use crate::safe_list::SafeList;
use ::av_lib::sim_grid::{SimGrid, SimGridCity, SimGridValue};
use av_testkit::api::{FakeBuildingOccupantInterface, FakeLotInterface, FakeLotManager};
use framework::libcxx::ByAddress;
use std::collections::BTreeMap;

/// A square city of `0` cells per side with 16 m cells.
pub struct City(pub i32);

impl SimGridCity for City {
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

/// A grid over a city of `cells` cells per side with tracts of `size` cells, filled with `fill`.
pub fn grid<T: SimGridValue + 'static>(size: i32, cells: i32, fill: T) -> Rc<dyn SimGridInterface<T>> {
    let g = SimGrid::<T>::new();
    g.set_tract_size_on(size, &City(cells));
    let g: Rc<dyn SimGridInterface<T>> = g;
    g.set_tract_values(fill);
    g
}

pub fn get<T: Copy + 'static>(g: &Rc<dyn SimGridInterface<T>>, x: usize, z: usize) -> T {
    g.get_grid_data()[x][z].get()
}

pub fn put<T: Copy + 'static>(g: &Rc<dyn SimGridInterface<T>>, x: usize, z: usize, v: T) {
    g.get_grid_data()[x][z].set(v);
}

pub fn curve(points: &[(f32, f32)]) -> ResponseCurve {
    let p: Vec<GridPoint<f32>> = points.iter().map(|&(x, y)| GridPoint { x, y }).collect();
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&p);
    c
}

/// Sets the developer-type base-aura table to the three zone rows with the given auras.
pub fn set_base_auras(r: i32, c: i32, i: i32) {
    THREAD_STATE.with(|tls| {
        let mut t = DEVELOPER_TYPE_TO_BASE_AURA_INIT;
        for (row, v) in t.iter_mut().zip([r, c, i]) {
            row.base = v;
            row.current = v;
        }
        *tls.developer_type_to_base_aura.borrow_mut() = t;
    });
}

/// The current aura of table row `i`.
pub fn current_aura(i: usize) -> i32 {
    THREAD_STATE.with(|tls| tls.developer_type_to_base_aura.borrow()[i].current)
}

pub struct Building;
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {}

pub struct Lot {
    pub building: bool,
    pub pops: Vec<(u32, u16)>,
    pub rect: GridRect<i32>,
    pub wealth: u32,
    pub zone: i32,
}

impl Default for Lot {
    fn default() -> Self {
        Lot { building: true, pops: Vec::new(), rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }, wealth: 0, zone: 1 }
    }
}

impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building.then(|| Rc::new(Building) as Rc<dyn BuildingOccupantInterface>)
    }
    fn get_populations(&self) -> Vec<BTreeMap<u32, u16>> {
        vec![self.pops.iter().copied().collect()]
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect;
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(self.wealth)
    }
    fn get_zone_type(&self) -> i32 {
        self.zone
    }
}

/// A lot manager over a list of lots; `get_lot` finds the lot whose rectangle holds the cell.
pub struct Lots {
    pub lots: Vec<Rc<dyn LotInterface>>,
    pub list: SafeList<ByAddress<Rc<dyn LotInterface>>>,
}

impl Lots {
    pub fn new(lots: Vec<Lot>) -> Rc<Lots> {
        let list = SafeList::new();
        let lots: Vec<Rc<dyn LotInterface>> = lots.into_iter().map(|l| Rc::new(l) as Rc<dyn LotInterface>).collect();
        for l in &lots {
            list.push_back_node(ByAddress(l.clone()));
        }
        Rc::new(Lots { lots, list })
    }
}

impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        self.list.get_iterator()
    }
    fn get_lot_count(&self) -> i32 {
        self.lots.len().trunc::<i32>()
    }
    fn get_lot(&self, x: i32, z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.lots
            .iter()
            .find(|l| {
                let mut r = GridRect::default();
                l.get_bounding_rect(&mut r);
                (r.x1..=r.x2).contains(&x) && (r.y1..=r.y2).contains(&z)
            })
            .cloned()
    }
}
