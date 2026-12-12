//! The cost transforms of a pass with no route provider bound: the adjustment lists the game thread gathered ride in
//! the batch mirror, compose against the pass's own costs when the worker's world is built, and reach both of its
//! searches as step cost adjustments of the cells they price (projection schema 1: one cost per cell and travel
//! type, the step cost of entering the cell).

use avenue_mod_api::CostDelta;
use avenue_mod_api::provider::graph::FIRST_JUMP;

use super::super::gather::{GatherACursor, PendingBatch, gather_a_slice};
use super::super::snapshot::{SnapshotWorld, TripBatch};
use super::costs::CostAnswer;
use super::fixture::{CAR, ROW, city, key};

/// The car step leaving cell (x, ROW) by `side` (0 -x, 1 -z, 2 +x, 3 +z).
fn step(x: i32, side: u32) -> u32 {
    key(x, ROW) * 40 + CAR as u32 * 4 + side
}

fn answer(owner: &str, deltas: &[(u32, i32)]) -> CostAnswer {
    (owner.to_owned(), deltas.iter().map(|&(edge, delta_ms)| CostDelta { edge, delta_ms }).collect())
}

/// The fixture city's batch, as the real gather makes it.
fn batch() -> TripBatch {
    let (sim, _) = city();
    let mut cursor = GatherACursor::default();
    let mut pending = PendingBatch::default();
    loop {
        if let Some(batch) = gather_a_slice(&sim, &mut cursor, &mut pending, &mut || false) {
            return batch;
        }
    }
}

/// The worker's world over the fixture city's batch carrying `answers`.
fn world(answers: Option<Vec<CostAnswer>>) -> SnapshotWorld {
    let mut batch = batch();
    batch.mirror.native_costs = answers;
    SnapshotWorld::new(batch)
}

/// Behaviour: +5 min on the car step east of (10, ROW) and -0.1 s then +0.6 s on (12, ROW) by two mods in load order
/// give both searches a table adding 300 to entering (10, ROW) by car and 0.5 to entering (12, ROW), and nothing to
/// anything else (another travel type, a neighbour cell).
#[test]
fn the_gathered_transforms_reach_both_searches_as_step_adjustments() {
    let world = world(Some(vec![
        answer("price", &[(step(10, 2), 300_000), (step(12, 0), -100)]),
        answer("later", &[(step(12, 2), 600)]),
    ]));
    let tables = world.native_step_costs();
    for table in tables {
        let table = table.expect("both searches read the pricing");
        assert_eq!(table.delta(key(10, ROW), CAR as u8), 300.0);
        assert_eq!(table.delta(key(12, ROW), CAR as u8), 0.5);
        assert_eq!(table.delta(key(10, ROW), 0), 0.0);
        assert_eq!(table.delta(key(11, ROW), CAR as u8), 0.0);
    }
    assert!(std::ptr::eq(tables[0].expect("outward"), tables[1].expect("return")), "one table, shared");
}

/// Behaviour: no listener (no answers), listeners that moved nothing, and a list refused whole (a jump has no
/// published cost) leave both searches without a table: they search exactly as the game does.
#[test]
fn nothing_priced_gives_the_searches_no_table() {
    for answers in [
        None,
        Some(vec![]),
        Some(vec![answer("quiet", &[])]),
        Some(vec![answer("jump", &[(key(10, ROW) * 40 + FIRST_JUMP, 1)])]),
    ] {
        let world = world(answers.clone());
        assert_eq!(world.native_step_costs().map(|t| t.is_some()), [false, false], "{answers:?}");
    }
}
