//! B0535: the order in which the agents of a set are simulated.
//!
//! The original keeps each of its eleven agent sets as a tree keyed by the agent's pointer, and in its
//! reference runs a later object lies above every earlier one, so a new city walks each set in the
//! order its agent objects were created (recorded sets: scenarios/evidence/original-sim-order, the
//! new city). The port's `Rc` addresses carry no such order, so an agent is keyed by the creation
//! serial its object was stamped with when built, and an unstamped one by a serial taken when the
//! simulator first sees it. Each test sorts its agents by address before registering them, so the
//! registration order is known to differ from the address order whatever the allocator does.

use super::*;
use framework::message2::MessageTarget2Interface;
use std::cell::Cell;

type Log = Rc<RefCell<Vec<u32>>>;

/// An agent that records its id each time the simulator sends it a message.
struct Agent {
    id: Cell<u32>,
    log: Log,
}

impl MessageTarget2Interface for Agent {
    fn do_message(&self, _: &MessageRef) -> bool {
        self.log.borrow_mut().push(self.id.get());
        true
    }
}

/// Allocates one agent per entry of `ids`; the agent at the k-th lowest address gets `ids[k]`. The
/// result is indexed by id (`ids` is a permutation of `0..ids.len()`).
fn agents(ids: &[u32], log: &Log) -> Vec<TargetRef> {
    let mut by_address: Vec<Rc<Agent>> =
        ids.iter().map(|_| Rc::new(Agent { id: Cell::new(0), log: log.clone() })).collect();
    by_address.sort_by_key(|a| Rc::as_ptr(a) as usize);
    for (a, id) in by_address.iter().zip(ids) {
        a.id.set(*id);
    }
    by_address.sort_by_key(|a| a.id.get());
    by_address.into_iter().map(|a| a as TargetRef).collect()
}

fn add(sim: &Simulator, set: i32, t: &TargetRef, id: usize) {
    assert!(SimulatorInterface::add_agent(sim, Some(t), set, &EngineString::from_str(&format!("agent{id}")), 3));
}

/// The ids in the order one whole interval of set `set` sends to them. The first pass leaves the set's
/// iterator at its first node, so the second one is a whole walk.
fn walk(sim: &Simulator, set: usize, log: &Log) -> Vec<u32> {
    sim.begin_new_interval(set);
    log.borrow_mut().clear();
    sim.begin_new_interval(set);
    log.take()
}

/// The names of set `set` as `agent_list` reports them.
fn names(sim: &Simulator, set: usize) -> Vec<String> {
    sim.agent_list(set).iter().map(|a| a.1.to_string()).collect()
}

#[test]
fn agents_are_simulated_in_creation_order_not_address_order() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let sim = Simulator::new();
    let log = Log::default();
    // Id 0 is registered first and lies at the highest address.
    let t = agents(&[4, 3, 2, 1, 0], &log);
    for (id, a) in t.iter().enumerate() {
        add(&sim, 4, a, id);
    }
    // An agent keeps its place in every set, whatever order that set was filled in.
    for id in [3, 0, 4, 1, 2] {
        add(&sim, 10, &t[id], id);
    }
    assert_eq!(walk(&sim, 4, &log), [0, 1, 2, 3, 4]);
    assert_eq!(walk(&sim, 10, &log), [0, 1, 2, 3, 4]);
    assert_eq!(names(&sim, 10), ["agent0", "agent1", "agent2", "agent3", "agent4"]);
}

/// A new city creates its components in one order and registers them as agents in another (each
/// registers in its Init, and the Inits run in their own order); the original walks the set in
/// creation order (new city's set 6: terrain, lot developer, tract developer, landfill developer, ...).
/// Here A is created before B but registers after it; an unstamped agent registered first still goes
/// last, since it counts as created when the simulator first sees it.
#[test]
fn agents_are_visited_in_object_creation_order_not_registration_order() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let sim = Simulator::new();
    let log = Log::default();
    let unstamped: TargetRef = Rc::new(Agent { id: Cell::new(2), log: log.clone() });
    let a: TargetRef = framework::libcxx::create_stamped(|| Rc::new(Agent { id: Cell::new(0), log: log.clone() }));
    let b: TargetRef = framework::libcxx::create_stamped(|| Rc::new(Agent { id: Cell::new(1), log: log.clone() }));
    add(&sim, 6, &unstamped, 2);
    add(&sim, 6, &b, 1);
    add(&sim, 6, &a, 0);
    assert_eq!(walk(&sim, 6, &log), [0, 1, 2]);
    assert_eq!(names(&sim, 6), ["agent0", "agent1", "agent2"]);
}

#[test]
fn two_runs_with_different_addresses_give_the_same_order() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let run = |layout: &[u32]| {
        let sim = Simulator::new();
        let log = Log::default();
        let t = agents(layout, &log);
        for (id, a) in t.iter().enumerate() {
            add(&sim, 6, a, id);
        }
        walk(&sim, 6, &log)
    };
    let first = run(&[2, 5, 0, 3, 1, 4]);
    let second = run(&[5, 4, 3, 2, 1, 0]);
    assert_eq!(first, [0, 1, 2, 3, 4, 5]);
    assert_eq!(second, first);
}

#[test]
fn a_removed_and_re_added_agent_returns_to_its_place() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let sim = Simulator::new();
    let log = Log::default();
    let t = agents(&[3, 2, 1, 0], &log);
    for (id, a) in t.iter().take(3).enumerate() {
        add(&sim, 4, a, id);
    }
    assert!(!SimulatorInterface::remove_agent(&*sim, Some(&t[3]), 4), "never added");
    assert!(SimulatorInterface::remove_agent(&*sim, Some(&t[1]), 4));
    assert!(!SimulatorInterface::remove_agent(&*sim, Some(&t[1]), 4), "already gone");
    assert_eq!(walk(&sim, 4, &log), [0, 2]);
    // The same object has the same place again, as the same pointer has in the original's tree; a
    // newcomer goes last. Adding a member again changes nothing.
    add(&sim, 4, &t[3], 3);
    add(&sim, 4, &t[1], 1);
    add(&sim, 4, &t[1], 1);
    assert_eq!(walk(&sim, 4, &log), [0, 1, 2, 3]);
    assert!(SimulatorInterface::remove_agent_by_target(&*sim, Some(&t[0])));
    assert_eq!(walk(&sim, 4, &log), [1, 2, 3]);
    assert!(SimulatorInterface::remove_all_agents(&*sim));
    assert!(names(&sim, 4).is_empty());
    add(&sim, 4, &t[2], 2);
    add(&sim, 4, &t[0], 0);
    assert_eq!(walk(&sim, 4, &log), [0, 2]);
}
