//! The contract's "Trace that every implementation must reproduce" (docs/WASM-PROVIDER-CONTRACT.md section 4), row
//! by row, over the fixture city and the read-only overlay.

use avenue_mod_api::provider::schema::{
    CancelRecord, PageKind, ProviderOp, RequestBody, ResultKind, RouteRect, RouteRequest,
};

use super::fixture::{CAR, ROW, SWITCH_ID, city, gather, key, page};
use super::overlay::OverlayPort;
use super::pages::Projection;
use super::port::{AnswerTag, Session, open_record};

/// `n` independent car requests along the road.
fn requests(n: u64) -> Vec<RouteRequest> {
    (0..n)
        .map(|id| RouteRequest {
            id,
            start: RouteRect { x1: 3, z1: ROW as i16, x2: 3, z2: ROW as i16 },
            goal: RouteRect { x1: 30, z1: ROW as i16, x2: 30, z2: ROW as i16 },
            start_types: 1 << CAR,
            allowed_types: 1 << CAR,
            max_edges: 64,
            travellers: 1,
            ..RouteRequest::default()
        })
        .collect()
}

fn begin_of(op: &RequestBody) -> ((u64, u64), (u64, u64), bool) {
    let RequestBody::Begin(b) = op else { panic!("not a Begin: {op:?}") };
    ((b.base_graph, b.base_inputs), (b.target_graph, b.target_inputs), b.baseline)
}

fn seal_of(op: &RequestBody) -> (u64, u64) {
    let RequestBody::Seal(s) = op else { panic!("not a Seal: {op:?}") };
    (s.graph, s.inputs)
}

/// The page kinds and pages between a Begin and its Seal.
fn pages_of(ops: &[RequestBody]) -> Vec<(PageKind, u32)> {
    ops.iter()
        .filter_map(|op| match op {
            RequestBody::Page(p) => Some((p.kind, p.page)),
            _ => None,
        })
        .collect()
}

/// Behaviour: the seven rows of the contract trace.
/// 1. Open city A: one `Open`, one baseline stream sealed at graph 17, inputs 4.
/// 2. 32 independent requests: one `Solve`, no page, no topology byte, no host scan.
/// 3. Ten unchanged passes without trips: zero provider calls and zero bytes.
/// 4. A toll change: only dynamic pages, graph 17, inputs 5.
/// 5. Removing a road an in-flight answer used: affected topology pages and a tombstone at graph 18; the late
///    graph-17 answer is dropped.
/// 6. A lost page: the update is refused, the projection re-seeds once, and the cache equals a clean open.
/// 7. City B with equal revision numbers: a new city generation, a fresh cache, and no answer of A accepted.
#[test]
fn the_contract_trace_is_reproduced() {
    // 1. Open city A.
    let (sim, budget) = city();
    let (world, _) = gather(&sim);
    let city_a = sim.projection_city();
    let mut projection = Projection::new(city_a, world.mirror.cell_shift).expect("a projection");
    projection.seed_revisions(16, 4);
    let baseline = projection.baseline(&world).expect("a baseline");
    let open = open_record(&projection, 1, 1 << 26);
    let mut session = Session::open(OverlayPort::default(), &projection, &open).expect("open");
    session.publish(&mut projection, &world, &baseline).expect("baseline");
    let ops = &session.port().ops;
    assert_eq!(ops.iter().filter(|op| matches!(op, RequestBody::Open(_))).count(), 1);
    assert!(matches!(ops[0], RequestBody::Open(_)));
    assert_eq!(begin_of(&ops[1]), ((16, 4), (17, 4), true));
    assert_eq!(pages_of(ops).len(), baseline.pages.len());
    assert!(!baseline.pages.is_empty());
    assert_eq!(seal_of(ops.last().expect("ops")), (17, 4));
    assert_eq!(session.port().cache.revision(), Some((17, 4)));
    assert_eq!(session.port().cache.digest(), projection.digest());

    // 2. 32 independent requests fitting one Solve, after a pass with no change.
    let (stats, sent) = (projection.stats(), session.port().ops.len());
    let (world, marks) = gather(&sim);
    assert_eq!(projection.advance(&world, &marks), Ok(None));
    let mut answers = Vec::new();
    let tag = session.solve(&requests(32), &mut answers).expect("solve");
    assert_eq!(session.port().ops_since(sent), [ProviderOp::Solve]);
    assert_eq!(answers.len(), 32);
    assert!(answers.iter().enumerate().all(|(i, a)| a.request == i as u64 && a.kind == ResultKind::Unreachable));
    assert_eq!(projection.stats(), stats, "no page built, no topology byte, no cell scanned");
    assert_eq!(session.accept(tag, answers).map(|a| a.len()), Some(32));

    // 3. Ten unchanged passes without trips.
    let sent = session.port().ops.len();
    for _ in 0..10 {
        let (world, marks) = gather(&sim);
        assert_eq!(projection.advance(&world, &marks), Ok(None));
    }
    assert_eq!(session.port().ops.len(), sent, "zero provider calls");
    assert_eq!(projection.stats(), stats, "zero bytes, zero scans");

    // 4. A toll change: the switch's factor and the transit funding move its entry cost.
    sim.transit_switches.borrow_mut().get_mut(&SWITCH_ID).expect("the switch").entry_cost_factor = 3.0;
    budget.0.set(0.9);
    sim.update_transit_switch_entry_cost();
    let (world, marks) = gather(&sim);
    let delta = projection.advance(&world, &marks).expect("advance").expect("a toll delta");
    let sent = session.port().ops.len();
    session.publish(&mut projection, &world, &delta).expect("published");
    let ops = &session.port().ops[sent..];
    assert_eq!(begin_of(&ops[0]), ((17, 4), (17, 5), false));
    assert_eq!(pages_of(ops), [(PageKind::Dynamic, page(24, ROW))], "only the switch's cost record");
    assert_eq!(seal_of(ops.last().expect("seal")), (17, 5));

    // 5. Remove the east end of the road while an answer pinned to graph 17 is in flight.
    let mut late = Vec::new();
    let in_flight = session.solve(&requests(1), &mut late).expect("solve");
    assert_eq!(in_flight.revision, (17, 5));
    sim.do_connections_changed(32, ROW, 37, ROW);
    let (world, marks) = gather(&sim);
    let delta = projection.advance(&world, &marks).expect("advance").expect("a road delta");
    let sent = session.port().ops.len();
    session.publish(&mut projection, &world, &delta).expect("published");
    let ops = &session.port().ops[sent..];
    assert_eq!(ops[0], RequestBody::Cancel(CancelRecord { target_sequence: in_flight.sequence }), "old work dropped");
    assert_eq!(begin_of(&ops[1]), ((17, 5), (18, 5), false));
    let pages = pages_of(ops);
    assert!(pages.iter().all(|&(_, p)| p == page(31, ROW) || p == page(32, ROW)), "affected tiles only: {pages:?}");
    assert!(pages.contains(&(PageKind::Topology, page(31, ROW))));
    assert!(pages.contains(&(PageKind::Tombstone, page(32, ROW))), "the emptied tile");
    assert_eq!(seal_of(ops.last().expect("seal")), (18, 5));
    assert_eq!(session.accept(in_flight, late), None, "the late graph-17 answer");
    assert_eq!(session.stale_replies(), 1);
    assert_eq!(session.port().cache.outgoing(key(33, ROW)), Vec::<u32>::new());

    // 6. Lose a page of the next update.
    sim.transit_switches.borrow_mut().get_mut(&SWITCH_ID).expect("the switch").entry_cost_factor = 4.0;
    sim.update_transit_switch_entry_cost();
    let (world, marks) = gather(&sim);
    let delta = projection.advance(&world, &marks).expect("advance").expect("a delta");
    session.port_mut().drop_page = Some(0);
    let sent = session.port().ops.len();
    session.publish(&mut projection, &world, &delta).expect("re-seeded");
    assert_eq!(session.reseeds(), 1);
    let ops = &session.port().ops[sent..];
    let begins: Vec<_> = ops.iter().filter(|op| matches!(op, RequestBody::Begin(_))).map(begin_of).collect();
    assert_eq!(begins, [((18, 5), (18, 6), false), ((18, 6), (19, 6), true)], "the refused delta, one baseline");
    let (fresh, _) = Projection::fresh(city_a, &world).expect("a clean open");
    assert_eq!(session.port().cache.digest(), fresh.digest());
    assert_eq!(session.port().cache.revision(), Some((19, 6)));
    assert_eq!(session.acknowledged(), Some((19, 6)));

    // 7. City B, with revisions that coincide with A's.
    let a_answer = AnswerTag { city: city_a, revision: (19, 6), sequence: 1 };
    let port = session.close();
    let (sim_b, _) = city();
    assert_ne!(sim_b.projection_city(), city_a, "a new city generation");
    let (world_b, _) = gather(&sim_b);
    let mut projection_b = Projection::new(sim_b.projection_city(), world_b.mirror.cell_shift).expect("B");
    projection_b.seed_revisions(18, 6);
    let mut session_b = Session::open(port, &projection_b, &open_record(&projection_b, 1, 1 << 26)).expect("open B");
    assert_eq!((session_b.port().cache.tiles(), session_b.port().cache.revision()), (0, None), "nothing of A");
    let baseline_b = projection_b.baseline(&world_b).expect("B's baseline");
    session_b.publish(&mut projection_b, &world_b, &baseline_b).expect("B published");
    assert_eq!(session_b.acknowledged(), Some((19, 6)), "the same numbers as A");
    assert_eq!(session_b.accept(a_answer, Vec::new()), None, "an answer of A");
    assert_eq!(session_b.stale_replies(), 1);
}
