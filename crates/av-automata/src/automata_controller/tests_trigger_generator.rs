//! Covers the trigger generator: the amount chosen per kind, the early exits, and the spawn loop when no network cells are present (angle and distance draw, terrain altitude, group choice, automaton creation, the callback and the default state), plus the cap and the lifetime count.
use super::*;
use av_iface::prelude::ctx;

const GEN: u32 = 0x4a16_28c5;

type Log = Rc<RefCell<Vec<&'static str>>>;

/// An automaton that records the calls the generator makes on it.
#[derive(Default)]
struct Auto {
    calls: RefCell<Vec<String>>,
}
impl Object for Auto {}
impl FakeAutomatonInterface for Auto {
    fn add_callback(&self, _target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>) {
        self.calls.borrow_mut().push("AddCallback".into());
    }
    fn push_state(
        &self,
        state: u32,
        _controller: Option<&Rc<dyn AutomataControllerInterface>>,
        _f: f32,
        _flag: bool,
        _a: u32,
        _b: u32,
        _template: Option<&tBehaviorTemplate>,
    ) -> bool {
        self.calls.borrow_mut().push(format!("PushState({state:#x})"));
        true
    }
}

/// An automata manager that creates `Auto`s and records the group and point of every creation.
struct Am {
    made: RefCell<Vec<Rc<Auto>>>,
    groups: RefCell<Vec<u32>>,
    points: RefCell<Vec<Vector3>>,
    /// When set, creation fails (returns no automaton).
    fail: Cell<bool>,
}
impl Object for Am {}
impl FakeAutomataManagerInterface for Am {
    fn can_create_group(&self, _group: u32) -> bool {
        true
    }
    fn create_automaton(
        &self,
        group: u32,
        point: &Vector3,
        _flags: u32,
        _key: &PersistResourceKey,
        _target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>,
        _priority: u8,
        _extra: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.groups.borrow_mut().push(group);
        self.points.borrow_mut().push(*point);
        if self.fail.get() {
            return None;
        }
        let a = Rc::new(Auto::default());
        self.made.borrow_mut().push(a.clone());
        Some(a)
    }
}

/// A residential simulator with a fixed population.
struct Rs {
    population: i32,
    log: Log,
}
impl Object for Rs {}
impl FakeResidentialSimulatorInterface for Rs {
    fn get_population(&self) -> i32 {
        self.log.borrow_mut().push("GetPopulation");
        self.population
    }
}

/// A city that logs the services the generator asks for.
struct City {
    population: i32,
    in_bounds: Cell<bool>,
    am: Rc<Am>,
    cm: Rc<dyn AutomataControllerManagerInterface>,
    log: Log,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_residential_simulator(&self) -> Option<Rc<dyn ResidentialSimulatorInterface>> {
        Some(Rc::new(Rs { population: self.population, log: self.log.clone() }))
    }
    fn get_automata_controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        self.log.borrow_mut().push("GetAutomataControllerManager");
        Some(self.cm.clone())
    }
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        self.in_bounds.get()
    }
    fn get_vehicle_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        Some(self.am.clone())
    }
}

/// A terrain whose altitude is 5 everywhere.
struct Terrain;
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        5.0
    }
}
impl FakeTerrainInterface for Terrain {}

struct World {
    city: Rc<City>,
    am: Rc<Am>,
    log: Log,
}

fn world(population: i32, in_bounds: bool) -> World {
    let log = Log::default();
    let am = Rc::new(Am {
        made: RefCell::default(),
        groups: RefCell::default(),
        points: RefCell::default(),
        fail: Cell::new(false),
    });
    let city = Rc::new(City {
        population,
        in_bounds: Cell::new(in_bounds),
        am: am.clone(),
        cm: AutomataControllerManager::new(),
        log: log.clone(),
    });
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_terrain(Some(Rc::new(Terrain) as Rc<dyn TerrainInterface>));
    World { city, am, log }
}

fn done() {
    ctx().set_city(None);
    ctx().set_terrain(None);
}

fn generator(kind: u32, amount: f32, capacity: u32, lifetime: u32) -> Rc<AutomataGenerator> {
    let mut t = ControllerTemplate::new_generator();
    t.controller_type = GEN;
    t.radius = 10.0;
    t.capacity = capacity;
    let g = GeneratorTemplateExt {
        radius: 10.0,
        amount,
        amount_kind: kind,
        priority: 9,
        groups: RefCell::new(vec![7]),
        ..Default::default()
    };
    t.ext = Some(ControllerTemplateExt::Generator(g));
    let gr = AutomataGenerator::zeroed(1234);
    *gr.base.template.borrow_mut() = Some(Rc::new(t) as Rc<tControllerTemplate>);
    gr.base.put_position([100.0, 3.0, 200.0]);
    gr.put_lifetime_automata_count(lifetime);
    gr
}

#[test]
fn unknown_kind_or_no_population_does_nothing() {
    let w = world(0, true);
    let g = generator(3, 1.0, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 4.0);
    assert!(w.log.take().is_empty(), "kind 3: return before any call");
    let g = generator(2, 1.0, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 4.0);
    let log = w.log.take();
    assert!(log.contains(&"GetPopulation"));
    assert!(!log.contains(&"GetAutomataControllerManager"), "0 automata: nothing more");
    let g = generator(1, 1.0, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 4.0);
    assert!(w.log.take().is_empty(), "kind 1 without an occupant");
    drop(w);
    done();
}

#[test]
fn count_kind_spawns_round_x_times_amount() {
    let w = world(0, true);
    // round(2.0 * 1.5) = 3 automata.
    let g = generator(0, 1.5, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 2.0);
    assert_eq!(w.am.made.borrow().len(), 3);
    assert_eq!(g.base.rd(|s| s.count), 3);
    assert_eq!(g.base.automata.borrow().len(), 3);
    assert_eq!(g.rd(|s| s.group), 7, "ChooseAutomataGroup: the only group");
    assert_eq!(w.am.groups.borrow().iter().filter(|&&g| g == 7).count(), 3);
    for a in w.am.made.borrow().iter() {
        let calls = a.calls.borrow();
        assert!(calls.iter().any(|c| c == "AddCallback"), "{calls:?}");
        assert!(calls.iter().any(|c| c == "PushState(0x0)"), "no behavior template: PushState(0)");
    }
    // round(0.2 * 1.0) = 0 becomes 1 for the count kind.
    let g = generator(0, 1.0, 0, 0);
    w.am.made.borrow_mut().clear();
    g.trigger_generator(&tControllerTime::default(), 0.2);
    assert_eq!(w.am.made.borrow().len(), 1);
    // At most 25.
    let g = generator(0, 1.0, 0, 0);
    w.am.made.borrow_mut().clear();
    g.trigger_generator(&tControllerTime::default(), 100.0);
    assert_eq!(w.am.made.borrow().len(), 25);
    done();
}

#[test]
fn the_point_is_on_the_ring_with_the_terrain_altitude() {
    let w = world(0, true);
    let g = generator(0, 1.0, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 2.0);
    let pts = w.am.points.borrow();
    assert_eq!(pts.len(), 2);
    for p in pts.iter() {
        let d = ((p.x - 100.0).powi(2) + (p.z - 200.0).powi(2)).sqrt();
        assert!((d - 10.0).abs() < 1e-3, "distance {d}");
        assert_eq!(p.y, 5.0, "GetAltitude in bounds");
    }
    // Out of bounds: the source's height.
    drop(pts);
    w.city.in_bounds.set(false);
    w.am.fail.set(true);
    w.am.points.borrow_mut().clear();
    let g = generator(0, 1.0, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 1.0);
    assert_eq!(w.am.points.borrow()[0].y, 3.0);
    assert_eq!(g.base.rd(|s| s.count), 0, "CreateAutomaton null: nothing listed");
    done();
}

#[test]
fn cap_and_lifetime_count_stop_the_loop() {
    let w = world(0, true);
    // Lifetime 2: the second automaton ends the loop.
    let g = generator(0, 1.0, 0, 2);
    g.trigger_generator(&tControllerTime::default(), 5.0);
    assert_eq!(w.am.made.borrow().len(), 2);
    assert_eq!(g.rd(|s| s.generated), 2);
    // Capacity 1: the loop goes on while the count is not above it (so two).
    w.am.made.borrow_mut().clear();
    let g = generator(0, 1.0, 1, 0);
    g.trigger_generator(&tControllerTime::default(), 5.0);
    assert_eq!(w.am.made.borrow().len(), 2);
    // A value above 1 is the cap instead of the template's.
    w.am.made.borrow_mut().clear();
    let g = generator(0, 1.0, 1, 0);
    g.put_group_capacity(3);
    g.trigger_generator(&tControllerTime::default(), 10.0);
    assert_eq!(w.am.made.borrow().len(), 4);
    done();
}

#[test]
fn population_kind_scales_the_population() {
    let w = world(40, true);
    let g = generator(2, 0.05, 0, 0);
    g.trigger_generator(&tControllerTime::default(), 0.0);
    assert_eq!(w.am.made.borrow().len(), 2, "round(40 * 0.05)");
    done();
}
