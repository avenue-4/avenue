//! The ordered cost transforms over the fixture city: asked once per publishing pass on the game thread, composed in
//! load order with checked arithmetic, refused whole on an unknown edge, an overflow or a negative cost, and published
//! in the dynamic pages the provider reads, exactly once per inputs revision.

use std::cell::Cell;
use std::sync::{Arc, Mutex};

use avenue_mod_api::provider::schema::{OpenRecord, ReadyRecord, RouteRequest, RouteResult};
use avenue_mod_api::{CostDelta, RouteCostTransformEvent};

use super::super::route_seam::{SeamHandle, SeamLink, SeamMode, lock, stage_cost_transforms};
use super::costs::{CostAnswer, compose};
use super::fixture::{CAR, ROW, city, gather, key};
use super::journal::Marks;
use super::overlay::OverlayPort;
use super::pages::{Delta, entry_cost};
use super::port::{PortFault, RoutePort};

/// An overlay the test still reads after the link took it.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<OverlayPort>>);

impl RoutePort for Shared {
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault> {
        self.0.lock().expect("unpoisoned").open(open)
    }
    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault> {
        self.0.lock().expect("unpoisoned").publish(delta)
    }
    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault> {
        self.0.lock().expect("unpoisoned").solve(revision, requests, out)
    }
    fn cancel(&mut self, sequence: u64) {
        self.0.lock().expect("unpoisoned").cancel(sequence);
    }
    fn close(&mut self) {
        self.0.lock().expect("unpoisoned").close();
    }
}

/// The car step leaving cell (x, ROW) by `side` (0 -x, 1 -z, 2 +x, 3 +z).
fn step(x: i32, side: u32) -> u32 {
    key(x, ROW) * 40 + CAR as u32 * 4 + side
}

fn delta(edge: u32, delta_ms: i32) -> CostDelta {
    CostDelta { edge, delta_ms }
}

fn answer(owner: &str, deltas: Vec<CostDelta>) -> CostAnswer {
    (owner.to_owned(), deltas)
}

/// Five minutes, in milli-cost.
const FIVE_MINUTES: i32 = 300_000;

/// Behaviour: a pricer adding five minutes to the car step east of cell (10, ROW) is asked once for the first
/// publication, and the provider's cache reads the game's cost plus five minutes. A pass with nothing marked asks
/// nobody and publishes nothing; a later road edit asks again and republishes, and the cost is still the game's plus
/// five minutes (never compounded). When the pricer stops listening the game's cost comes back at the next inputs
/// revision, in only the repriced page.
/// Why: contract section 5 applies the ordered transforms at inputs-revision publication, before the search, and
/// converts the published cost once; a transform that compounded or leaked between revisions would move routes.
#[test]
fn a_toll_reaches_the_provider_once_per_inputs_revision() {
    let (sim, _) = city();
    let city_id = sim.projection_city();
    let port = Shared::default();
    let link: SeamHandle = SeamLink::new(SeamMode::Authoritative, Box::new(port.clone()), 1).into_handle();
    let asked: Cell<Vec<RouteCostTransformEvent>> = Cell::new(Vec::new());
    let ask = |event| {
        let mut seen = asked.take();
        seen.push(event);
        asked.set(seen);
        vec![answer("price", vec![delta(step(10, 2), FIVE_MINUTES)])]
    };
    let cost = || port.0.lock().expect("unpoisoned").cache.cost_ms(key(10, ROW), CAR as u8);

    let (world, marks) = gather(&sim);
    let base = entry_cost(&world, 10, ROW, CAR).expect("the road has a car cost");
    stage_cost_transforms(&link, city_id, &marks, true, ask);
    lock(&link).begin_pass(city_id, &world, &marks);
    assert_eq!(asked.take(), [RouteCostTransformEvent { city: city_id, graph: 1, inputs: 0 }]);
    assert_eq!(cost(), Some(base + FIVE_MINUTES as u32));
    assert_eq!(cost_of_neighbour(&port), entry_cost(&world, 11, ROW, CAR), "only the priced cost moved");
    let revision = lock(&link).projection().expect("published").revision();

    let (world, marks) = gather(&sim);
    assert_eq!(marks, Marks::Some(Vec::new()), "nothing changed");
    stage_cost_transforms(&link, city_id, &marks, true, ask);
    lock(&link).begin_pass(city_id, &world, &marks);
    assert!(asked.take().is_empty(), "a pass that publishes nothing asks nobody");
    assert_eq!(lock(&link).stats().publishes, 1);

    sim.do_connections_changed(30, ROW, 30, ROW);
    let (world, marks) = gather(&sim);
    stage_cost_transforms(&link, city_id, &marks, true, ask);
    lock(&link).begin_pass(city_id, &world, &marks);
    assert_eq!(asked.take(), [RouteCostTransformEvent { city: city_id, graph: revision.0, inputs: revision.1 + 1 }]);
    assert_eq!(lock(&link).stats().publishes, 2);
    assert_eq!(cost(), Some(base + FIVE_MINUTES as u32), "applied once, never compounded");

    let before = port.0.lock().expect("unpoisoned").ops.len();
    let revision = lock(&link).projection().expect("published").revision();
    sim.do_connections_changed(31, ROW, 31, ROW);
    let (world, marks) = gather(&sim);
    stage_cost_transforms(&link, city_id, &marks, false, |_| panic!("no listener is asked"));
    lock(&link).begin_pass(city_id, &world, &marks);
    assert_eq!(cost(), Some(base), "the game's cost is back");
    let now = lock(&link).projection().expect("published").revision();
    assert_eq!(now.1, revision.1 + 1, "one inputs revision");
    let pages: Vec<u32> = port.0.lock().expect("unpoisoned").ops[before..]
        .iter()
        .filter_map(|op| match op {
            avenue_mod_api::provider::schema::RequestBody::Page(page) => Some(page.page),
            _ => None,
        })
        .collect();
    assert!(pages.contains(&super::fixture::page(10, ROW)), "the repriced page is published: {pages:?}");
}

fn cost_of_neighbour(port: &Shared) -> Option<u32> {
    port.0.lock().expect("unpoisoned").cache.cost_ms(key(11, ROW), CAR as u8)
}

/// Behaviour: two transforms compose in their (load) order on one cost; a list whose stage overflows the published
/// cost, drives a cost below zero, names an unknown edge (a jump, a step the cell does not allow, an empty cell) or
/// moves one cost twice is refused whole, naming its mod, and the others still apply.
/// Why: contract section 5: compose in resolved order with a checked signed 64-bit accumulator; reject overflow,
/// unknown edges and negative final costs; a refused list must not half-apply.
#[test]
fn transforms_compose_in_order_and_bad_lists_are_refused_whole() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let base = |x| i64::from(entry_cost(&world, x, ROW, CAR).expect("a road cost"));
    let composed = compose(
        &world,
        &[
            answer("a", vec![delta(step(10, 2), FIVE_MINUTES)]),
            answer("b", vec![delta(step(10, 2), -100_000), delta(step(12, 0), 5)]),
        ],
    );
    assert!(composed.refused.is_empty(), "{:?}", composed.refused);
    assert_eq!(composed.costs.get(&(key(10, ROW), CAR as u8)).map(|&c| i64::from(c)), Some(base(10) + 200_000));
    assert_eq!(composed.costs.get(&(key(12, ROW), CAR as u8)).map(|&c| i64::from(c)), Some(base(12) + 5));

    let negative = i32::try_from(-(base(14) + 300_001)).expect("small");
    let jump = key(super::fixture::TUNNEL.0, ROW) * 40 + 36;
    let cases: [(&str, Vec<CostDelta>, &str); 5] = [
        ("overflow", vec![delta(step(10, 2), i32::MAX)], "overflows the published cost"),
        ("negative", vec![delta(step(14, 2), negative)], "below zero"),
        ("jump", vec![delta(jump, 1)], "a jump has no published cost"),
        ("north", vec![delta(step(10, 1), 1)], "no such step"),
        ("twice", vec![delta(step(16, 0), 1), delta(step(16, 2), 1)], "already moved"),
    ];
    let mut answers = vec![answer("first", vec![delta(step(10, 2), i32::MAX), delta(step(14, 2), FIVE_MINUTES)])];
    answers.extend(cases.iter().map(|(owner, deltas, _)| answer(owner, deltas.clone())));
    answers.push(answer("empty-cell", vec![delta(key(3, 3) * 40 + CAR as u32 * 4 + 2, 1)]));
    let composed = compose(&world, &answers);
    let first = base(10) + i64::from(i32::MAX);
    assert_eq!(composed.costs.get(&(key(10, ROW), CAR as u8)).map(|&c| i64::from(c)), Some(first));
    assert_eq!(composed.costs.get(&(key(14, ROW), CAR as u8)).map(|&c| i64::from(c)), Some(base(14) + 300_000));
    assert_eq!(composed.costs.len(), 2, "no refused list moved a cost: {:?}", composed.costs);
    assert_eq!(composed.refused.len(), cases.len() + 1, "{:?}", composed.refused);
    for ((owner, _, why), line) in cases.iter().zip(&composed.refused) {
        assert!(line.contains(&format!("of {owner} were refused")) && line.contains(why), "{owner}: {line}");
    }
    assert!(composed.refused[cases.len()].contains("no such cell") || composed.refused[cases.len()].contains("step"));
}

/// Behaviour: with no listener and no pricing in force, staging asks nothing and stages nothing, so the link's
/// publication is the one it made before transforms existed.
/// Why: a vanilla game (or a provider with no pricer) builds no event and pays no transform call.
#[test]
fn no_listener_stages_no_transform() {
    let (sim, _) = city();
    let city_id = sim.projection_city();
    let port = Shared::default();
    let link: SeamHandle = SeamLink::new(SeamMode::Authoritative, Box::new(port.clone()), 1).into_handle();
    let (world, marks) = gather(&sim);
    stage_cost_transforms(&link, city_id, &marks, false, |_| panic!("no listener is asked"));
    lock(&link).begin_pass(city_id, &world, &marks);
    assert_eq!(
        port.0.lock().expect("unpoisoned").cache.cost_ms(key(10, ROW), CAR as u8),
        entry_cost(&world, 10, ROW, CAR)
    );
    assert!(lock(&link).cost_refusals().is_empty());
}
