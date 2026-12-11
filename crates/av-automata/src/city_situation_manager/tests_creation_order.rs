//! The order the automata sets of a group are walked in. The original fills hash sets keyed by
//! automaton pointer, so its walk order follows heap addresses and cannot be reproduced; the port
//! walks them in creation order, which is the same on every run (owner decision, B0617, B0618).
use super::*;

/// An automaton at a point on the x axis, with a creation serial.
struct Car {
    me: Weak<Car>,
    serial: Cell<u64>,
    x: f32,
}
impl Object for Car {}
impl FakeAutomatonInterface for Car {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|c| c as Rc<dyn OccupantInterface>)
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        *out_position = [self.x, 0.0, 0.0];
    }
}
impl FakeOccupantInterface for Car {
    fn creation_serial(&self) -> u64 {
        self.serial.get()
    }
}

/// Eight automata at `x`, created in serial order 1 to 8, laid out in memory upward (each above
/// the one before) or downward.
fn cars(upward: bool, x: f32) -> Vec<Rc<Car>> {
    let mut v: Vec<Rc<Car>> =
        (0..8).map(|_| Rc::new_cyclic(|me| Car { me: me.clone(), serial: Cell::new(0), x })).collect();
    v.sort_by_key(|c| Rc::as_ptr(c).cast::<()>() as usize);
    if !upward {
        v.reverse();
    }
    for (c, serial) in v.iter().zip(1..) {
        c.serial.set(serial);
    }
    v
}

/// The order a group's instances are added in: the first-created one first, then scrambled. A
/// hash set never walks its first-inserted node first once it holds two or more, so a walk in set
/// order cannot start with the first-created automaton.
const INSERTION: [usize; 8] = [0, 5, 2, 7, 1, 4, 6, 3];

fn group_set(cars: &[Rc<Car>]) -> TrackedAutomata {
    let mut set = TrackedAutomata::new();
    for i in INSERTION {
        set.insert(ByAddress(cars[i].clone() as Rc<dyn AutomatonInterface>));
    }
    set
}

fn serial(a: &Rc<dyn AutomatonInterface>) -> u64 {
    a.as_occupant().map_or(0, |o| o.creation_serial())
}

/// Behaviour: the situation manager walks a group's automata (the situation automaton, the
/// candidates of a success condition, the evade list, the tracked set) in creation order, whatever
/// their addresses and the order the managers added them in. Why: the original fills a hash set
/// keyed by automaton pointer and takes the first automaton that qualifies in that set's order,
/// which depends on where the heap put each automaton; the port cannot reproduce heap addresses
/// and uses creation order instead.
#[test]
fn group_automata_walk_in_creation_order() {
    for upward in [true, false] {
        let set = group_set(&cars(upward, 0.0));
        let walk: Vec<u64> = automata_in_creation_order(&set).iter().map(serial).collect();
        assert_eq!(walk, (1..=8).collect::<Vec<u64>>(), "layout upward={upward}");
    }
}

/// A manager whose group holds the given automata and that records each chase it is asked for.
struct Mgr {
    group: Vec<Rc<Car>>,
    chasers: RefCell<Vec<u64>>,
}
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {
    fn get_instances_of_group(
        &self,
        _value: u32,
        out_automatons: &mut UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>,
    ) -> bool {
        *out_automatons = group_set(&self.group);
        true
    }
    fn chase_automaton(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        _automaton2: Option<&Rc<dyn AutomatonInterface>>,
    ) -> bool {
        self.chasers.borrow_mut().push(automaton.map_or(0, serial));
        true
    }
    fn release_automaton_set(
        &self,
        out_automatons: &mut UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>,
    ) {
        out_automatons.clear();
    }
}

/// The serials of the automata that chase a target at the origin, with the whole group at x = 3.
fn chasers(upward: bool, all: bool) -> Vec<u64> {
    let mgr = Mgr { group: cars(upward, 3.0), chasers: RefCell::new(Vec::new()) };
    let target = Rc::new_cyclic(|me| Car { me: me.clone(), serial: Cell::new(100), x: 0.0 });
    let target = target as Rc<dyn AutomatonInterface>;
    assert!(crate::automata::AutomataManager::new().chase_automaton_by_group(&mgr, 7, 10.0, Some(&target), all));
    mgr.chasers.take()
}

/// Behaviour: `ChaseAutomatonByGroup` walks the group in creation order: with the whole group at
/// the same distance, the nearest-only chase sends the first-created automaton, and the chase of
/// all sends them in creation order, whatever their addresses. Why: the original walks a hash set
/// keyed by automaton pointer and keeps the first of the nearest in that set's order, which depends
/// on heap addresses; the port uses creation order instead.
#[test]
fn chase_by_group_walks_the_group_in_creation_order() {
    for upward in [true, false] {
        assert_eq!(chasers(upward, false), [1], "nearest only, layout upward={upward}");
        assert_eq!(chasers(upward, true), (1..=8).collect::<Vec<u64>>(), "all, layout upward={upward}");
    }
}

/// Behaviour: built automata answer their creation serial through their occupant face, so a group
/// of them walks in the order they were built. Why: the walk sorts by the occupant's creation
/// serial; an automaton that answered none would fall back to its address.
#[test]
fn built_automata_walk_in_the_order_they_were_built() {
    let built: Vec<Rc<dyn AutomatonInterface>> =
        (0..6).map(|_| crate::automata_leaves::SC4AirplaneCom::new() as Rc<dyn AutomatonInterface>).collect();
    let mut set = TrackedAutomata::new();
    for i in [0, 4, 1, 5, 2, 3] {
        set.insert(ByAddress(built[i].clone()));
    }
    let walk = automata_in_creation_order(&set);
    assert_eq!(walk.len(), built.len());
    assert!(walk.iter().zip(&built).all(|(a, b)| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))));
    assert!(serial(&built[0]) > 0, "a built automaton has a serial");
}
