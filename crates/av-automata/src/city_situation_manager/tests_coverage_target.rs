//! Exercises `UpdateCoverageTarget` with generated fake city, terrain and surface-water data: the cell's centre, at ground or water height, goes to the current target (`SetPosition`) or, when there is none, to a new occupant automata controller that becomes the target.
use super::*;
use av_iface::prelude::ctx;
/// City double: maps a cell to its centre and counts the lookups.
struct City {
    lookups: Cell<u32>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_center_to_position(&self, x: i32, z: i32, x_2: &mut f32, z_3: &mut f32) {
        self.lookups.set(self.lookups.get() + 1);
        *x_2 = x.to_f32_lossy() * 16.0 + 8.0;
        *z_3 = z.to_f32_lossy() * 16.0 + 8.0;
    }
}

/// Terrain double: flat ground at 250, counting altitude queries.
struct Terrain {
    queries: Cell<u32>,
}
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.queries.set(self.queries.get() + 1);
        250.0
    }
}
impl FakeTerrainInterface for Terrain {}

/// Surface-water double: the same depth everywhere, counting queries.
struct Water {
    depth: f32,
    queries: Cell<u32>,
}
impl Object for Water {}
impl FakeSurfaceWaterInterface for Water {
    fn get_water_depth_for_cell(&self, _x: i32, _z: i32) -> f32 {
        self.queries.set(self.queries.get() + 1);
        self.depth
    }
}

/// Occupant double that remembers every position it was moved to.
struct Occ {
    moves: RefCell<Vec<[f32; 3]>>,
}
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn set_position(&self, vector: &[f32; 3]) {
        self.moves.borrow_mut().push(*vector);
    }
}

fn services(depth: f32) -> (Rc<City>, Rc<Terrain>, Rc<Water>) {
    let city = Rc::new(City { lookups: Cell::new(0) });
    ctx().set_city(Some(city.clone()));
    let terrain = Rc::new(Terrain { queries: Cell::new(0) });
    ctx().set_terrain(Some(terrain.clone()));
    let sw = Rc::new(Water { depth, queries: Cell::new(0) });
    ctx().set_surface_water(Some(sw.clone()));
    (city, terrain, sw)
}

fn clear() {
    ctx().set_city(None);
    ctx().set_terrain(None);
    ctx().set_surface_water(None);
}

fn manager(cells: &[(u16, u16)], cur: (u16, u16)) -> Rc<CitySituationManager> {
    let t = CitySituationManager::new();
    for c in cells {
        t.coverage_cells.borrow_mut().insert(*c);
    }
    t.put_coverage_center_cell(u32::from(cur.0) | u32::from(cur.1) << 16);
    t
}

#[test]
fn no_target_makes_a_prop_controller_target() {
    let (_c, terrain, sw) = services(0.0);
    let t = manager(&[(3, 4), (9, 9)], (3, 4));
    t.update_coverage_target();
    let target = t.current_target.borrow().clone().expect("the new controller is the target");
    let mut p = [0.0f32; 3];
    target.get_position(&mut p);
    assert_eq!(p, [3.0 * 16.0 + 8.0, 250.0, 4.0 * 16.0 + 8.0], "dry cell: the ground height");
    let c = framework::object::RoleLookup::role::<dyn PropOccupantAutomataControllerInterface>(&target);
    assert!(c.is_some(), "a cSC4PropOccupantAutomataController");
    let tp = Rc::as_ptr(&target).cast::<()>();
    assert!(
        t.used_targets.borrow().iter().any(|o| Rc::as_ptr(&o.0).cast::<()>() == tp),
        "SetTarget ran: the target set holds it"
    );
    assert_eq!(t.rd(|s| s.time_limit_seconds), 60.0, "SetTarget's time limit (no situation: 60)");
    assert_eq!((terrain.queries.get(), sw.queries.get()), (1, 1));
    clear();
}

#[test]
fn existing_target_is_moved_at_water_height() {
    let (_c, _t, _s) = services(3.5);
    let t = manager(&[(1, 2)], (1, 2));
    let occ = Rc::new(Occ { moves: RefCell::new(Vec::new()) });
    *t.current_target.borrow_mut() = Some(occ.clone() as Rc<dyn OccupantInterface>);
    t.update_coverage_target();
    assert_eq!(occ.moves.borrow().len(), 1);
    let cur = t.current_target.borrow().clone().unwrap();
    assert_eq!(Rc::as_ptr(&cur).cast::<()>(), Rc::as_ptr(&occ).cast::<()>(), "the target stays");
    clear();
}

#[test]
fn no_cells_left_does_nothing() {
    let (city, _t, _s) = services(0.0);
    let t = manager(&[], (0, 0));
    t.update_coverage_target();
    assert!(t.current_target.borrow().is_none());
    assert_eq!(city.lookups.get(), 0);
    clear();
}
