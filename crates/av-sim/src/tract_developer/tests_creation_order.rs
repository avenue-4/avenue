//! The order of the developer's lot and lot-configuration sets. The original keys them by
//! pointer; its reference runs allocate every object above the ones before it, so the sets walk
//! their objects in creation order. The fakes here carry creation serials that run against their
//! addresses, so a set ordered by address walks them differently.
use super::*;
use av_testkit::api::{
    FakeGrowthDeveloperInterface, FakeLotConfigurationInterface, FakeLotConfigurationManagerInterface,
    FakeLotInterface, FakeLotManager, FakeSimGridInterface,
};

/// A lot at a cell, with the creation serial the test gives it.
struct Lot {
    cell: Cell<(i32, i32)>,
    serial: Cell<u64>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn creation_serial(&self) -> u64 {
        self.serial.get()
    }
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.cell.get();
    }
}

fn cell_of(lot: &dyn LotInterface) -> (i32, i32) {
    let (mut x, mut z) = (0, 0);
    lot.get_location(&mut x, &mut z);
    (x, z)
}

/// A lot configuration the developer finds suitable, with an ID and a creation serial.
struct Config {
    id: Cell<u32>,
    serial: Cell<u64>,
}
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn creation_serial(&self) -> u64 {
        self.serial.get()
    }
    fn get_id(&self) -> i32 {
        self.id.get().cast_signed()
    }
    fn is_compatible_with_purpose_type(&self, _: i32) -> bool {
        true
    }
    fn is_compatible_with_wealth_type(&self, _: i32) -> bool {
        true
    }
    fn get_growth_stage(&self) -> i32 {
        1
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        Some(Rc::new(LotConfigObject::default()))
    }
    fn get_min_building_capacity(&self) -> i32 {
        0
    }
    fn get_max_building_capacity(&self) -> i32 {
        10
    }
}

/// A desirability map whose only use here is the tract shift.
struct Grid<T>(std::marker::PhantomData<T>);
impl<T: Copy + 'static> Object for Grid<T> {}
impl<T: Copy + 'static> FakeSimGridInterface<T> for Grid<T> {
    fn get_tract_shift(&self) -> i32 {
        6
    }
}
mod grid_impl {
    use super::Grid;
    use av_iface::*;
    av_iface::fake_impl_SimGridInterface!([T: Copy + 'static] Grid<T>);
}

/// A residential developer (purpose 1, wealth 1) on a 64x64-cell tract.
struct Developer;
impl Object for Developer {}
impl FakeGrowthDeveloperInterface for Developer {
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        Some(Rc::new(Grid::<i16>(std::marker::PhantomData)))
    }
    fn get_purpose(&self) -> i32 {
        1
    }
    fn get_wealth(&self) -> i32 {
        1
    }
}

struct Lots(Vec<Rc<Lot>>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, _: bool) -> Option<Rc<dyn LotInterface>> {
        self.0.iter().find(|l| l.cell.get() == (x, z)).map(|l| l.clone() as Rc<dyn LotInterface>)
    }
}

struct Configs(Vec<Rc<Config>>);
impl Object for Configs {}
impl FakeLotConfigurationManagerInterface for Configs {
    fn register_lot_configuration_filter(&self, _: Option<&Rc<dyn LotConfigurationFilterInterface>>) {}
    fn get_lot_configurations_by_filter(
        &self,
        out: &mut framework::libcxx::UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
        _: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) -> u32 {
        for c in &self.0 {
            out.insert(ByAddress(c.clone() as Rc<dyn LotConfigurationInterface>));
        }
        self.0.len().trunc::<u32>()
    }
}

/// `n` new objects, from the highest address down: whatever the test numbers them in this order
/// runs against their address order.
fn against_addresses<T>(n: usize, new: impl Fn() -> T) -> Vec<Rc<T>> {
    let mut v: Vec<Rc<T>> = (0..n).map(|_| Rc::new(new())).collect();
    v.sort_by_key(|o| std::cmp::Reverse(Rc::as_ptr(o).cast::<()>() as usize));
    v
}

fn developer(lots: Vec<Rc<Lot>>, configs: Vec<Rc<Config>>) -> Rc<TractDeveloper> {
    let t = TractDeveloper::new();
    *t.growth_developer.borrow_mut() = Some(Rc::new(Developer) as Rc<dyn GrowthDeveloperInterface>);
    *t.lot_manager.borrow_mut() = Some(Rc::new(Lots(lots)) as Rc<dyn LotManager>);
    *t.lot_configuration_manager.borrow_mut() =
        Some(Rc::new(Configs(configs)) as Rc<dyn LotConfigurationManagerInterface>);
    t.set_profile_stage(8);
    *t.outcome_counters_mut() = vec![vec![0; 28]; 13];
    t
}

/// The cells the original placed 1x1 parks on, in placement order (a scrambled 4x4 grid).
const PLACED: [(i32, i32); 16] = [
    (28, 24),
    (24, 32),
    (20, 20),
    (24, 28),
    (32, 32),
    (32, 20),
    (28, 28),
    (24, 24),
    (20, 32),
    (24, 20),
    (20, 28),
    (28, 32),
    (32, 24),
    (28, 20),
    (32, 28),
    (20, 24),
];

/// Behaviour: the developer's existing-lot set walks the tract's lots in the order they were
/// created, whatever their cells and wherever they live in memory. Why: `ListExistingLots` fills a
/// `std::set<LotInterface*>`; in two runs of the original, 16 parks placed on a 4x4 grid in a
/// scrambled cell order sorted by address exactly in placement order, and 4 parks placed after
/// bulldozing sorted after every earlier lot (no address reused). That walk order feeds the
/// candidate scores, whose ties the sort leaves in input order.
#[test]
fn existing_lots_walk_in_creation_order() {
    let new_lot = || Lot { cell: Cell::new((0, 0)), serial: Cell::new(0) };
    let first = against_addresses(PLACED.len(), new_lot);
    for ((l, cell), serial) in first.iter().zip(PLACED).zip(1..) {
        l.cell.set(cell);
        l.serial.set(serial);
    }
    let t = developer(first.clone(), Vec::new());
    t.list_existing_lots();
    let cells: Vec<(i32, i32)> = t.existing_lots.borrow().iter().map(|l| cell_of(&*l.0)).collect();
    assert_eq!(cells, PLACED);
    // Four parks placed after bulldozing, on the cells of the first four, come after every
    // earlier lot.
    let later = against_addresses(4, new_lot);
    for ((l, cell), serial) in later.iter().zip(PLACED).zip(17..) {
        l.cell.set((cell.0 + 16, cell.1 + 16));
        l.serial.set(serial);
    }
    let mut all = first;
    all.extend(later);
    let t = developer(all, Vec::new());
    t.list_existing_lots();
    let serials: Vec<u64> = t.existing_lots.borrow().iter().map(|l| l.0.creation_serial()).collect();
    assert_eq!(serials, (1..=20).collect::<Vec<u64>>());
}

/// Behaviour: the suitable lot configurations are kept in the order they were created, which for
/// the game's standard configurations is ascending ID. Why: `ListPossibleLotConfigurations` fills
/// a `std::set<LotConfigurationInterface*>` that `PickBuilding` walks to take the n-th compatible
/// configuration for a random n; in two runs of the original, the 1908 configurations sorted by
/// address in ascending ID order (they are created in that order).
#[test]
fn suitable_configurations_keep_creation_order() {
    let ids = [0x6000_1000_u32, 0x6000_1001, 0x6000_2000, 0x6000_3000, 0x6000_3001];
    let configs = against_addresses(ids.len(), || Config { id: Cell::new(0), serial: Cell::new(0) });
    for ((c, id), serial) in configs.iter().zip(ids).zip(1..) {
        c.id.set(id);
        c.serial.set(serial);
    }
    let t = developer(Vec::new(), configs);
    assert_eq!(t.list_possible_lot_configurations().0, 27);
    let walk: Vec<u32> = t.configurations.borrow().iter().map(|c| c.0.get_id().cast_unsigned()).collect();
    assert_eq!(walk, ids);
}
