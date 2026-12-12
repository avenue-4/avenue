//! The route provider SDK: the checked writer, reply paging, the guest driver over published pages, and the native
//! harness that checks replies as the host does.

use super::graph::{projection_digest, tile_digest};
use super::schema::{
    BeginRecord, ErrorCode, MAX_PATH_EDGES, MAX_PAYLOAD, MAX_REPLY_PAGES, OpenRecord, PageKind, PageRecord, ProviderOp,
    ResultKind, RouteRect, RouteRequest, RouteResult, SealRecord,
};
use super::sdk::{
    CheckedWriter, EdgeId, FindPath, Found, NodeId, ProviderError, RequestId, Route, RouteWriter, SingleTrip,
    TrafficRoutes, TrafficWorld, Trip, layout_pages,
};
use super::testing::{Harness, HarnessError};

/// [`MAX_PATH_EDGES`] as an edge count.
#[allow(clippy::cast_possible_truncation, reason = "16,384 fits a u32")]
const PATH_CAP: u32 = MAX_PATH_EDGES as u32;

fn trip(id: u64, max_edges: u32) -> Trip {
    let rect = RouteRect { x1: 0, z1: 0, x2: 0, z2: 0 };
    Trip { id: RequestId(id), from: None, start: rect.clone(), goal: rect, start_modes: 1, allowed_modes: 1, max_edges }
}

/// Behaviour: the writer takes exactly one final answer per request, in request order: an answer ahead of its turn
/// is out of order, a second one is a duplicate, and finishing early names the first unanswered request. Why:
/// contract section 4, "Exactly one final result per request in order".
#[test]
fn checked_writer_enforces_one_answer_per_request_in_order() {
    let trips = [trip(1, 64), trip(2, 64), trip(3, 64)];
    let mut writer = CheckedWriter::new(&trips);
    assert_eq!(writer.push(RequestId(2), Route::Unreachable), Err(ProviderError::OutOfOrder(RequestId(2))));
    assert_eq!(writer.push(RequestId(1), Route::Path(&[EdgeId(3)])), Ok(()));
    assert_eq!(writer.push(RequestId(1), Route::Delegate), Err(ProviderError::DuplicateAnswer(RequestId(1))));
    assert_eq!(writer.push(RequestId(9), Route::Delegate), Err(ProviderError::OutOfOrder(RequestId(9))));
    assert_eq!(writer.push(RequestId(2), Route::Delegate), Ok(()));
    assert_eq!(writer.push(RequestId(3), Route::Unreachable), Ok(()));
    assert_eq!(writer.push(RequestId(3), Route::Unreachable), Err(ProviderError::DuplicateAnswer(RequestId(3))));
    let results = writer.finish().expect("every request answered");
    assert_eq!(
        results.iter().map(|r| (r.request, r.kind)).collect::<Vec<_>>(),
        [(1, ResultKind::Path), (2, ResultKind::Delegate), (3, ResultKind::Unreachable)]
    );
    assert_eq!(results[0].edges, [3]);
    let short = CheckedWriter::new(&trips);
    assert_eq!(short.finish(), Err(ProviderError::MissingAnswer(RequestId(1))));
}

/// Behaviour: a path longer than its request's `max_edges` (or than 16,384 edges) is recorded as `Delegate` and
/// reported as `PathTooLong`; nothing of the long path is kept. Why: contract section 6, "Explicitly delegate before
/// publishing any result for a request exceeding the supported path limit".
#[test]
fn a_path_over_the_cap_is_delegated_before_any_result() {
    let trips = [trip(1, 2), trip(2, u32::MAX)];
    let mut writer = CheckedWriter::new(&trips);
    let three = [EdgeId(1), EdgeId(2), EdgeId(3)];
    assert_eq!(writer.push(RequestId(1), Route::Path(&three)), Err(ProviderError::PathTooLong(RequestId(1))));
    let huge: Vec<EdgeId> = (0..=PATH_CAP).map(EdgeId).collect();
    assert_eq!(writer.push(RequestId(2), Route::Path(&huge)), Err(ProviderError::PathTooLong(RequestId(2))));
    let results = writer.finish().expect("both answered");
    assert!(results.iter().all(|r| r.kind == ResultKind::Delegate && r.edges.is_empty()), "{results:?}");
}

/// Answers every trip with a path of `self.0` made-up edges; the harness checks paging, not legality.
struct LongPaths(u32);

impl TrafficRoutes for LongPaths {
    fn solve(
        &mut self,
        _world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        let edges: Vec<EdgeId> = (0..self.0).map(EdgeId).collect();
        for trip in trips {
            out.push(trip.id, Route::Path(&edges))?;
        }
        Ok(())
    }
}

/// Behaviour: long answers are split across reply pages of at most 60 KiB of payload, a path continuing on the
/// next page; the pages joined give back every path whole; past sixteen pages the writer refuses with `Full`. Why:
/// contract section 6, "up to 16 reply pages per solve ... Split a long answer across pages".
#[test]
fn results_split_across_at_most_16_pages() {
    let results: Vec<RouteResult> = (0..32)
        .map(|i: u32| RouteResult {
            request: u64::from(i),
            kind: ResultKind::Path,
            edges: (0..4000).map(|e| e + i).collect(),
        })
        .collect();
    let pages = layout_pages(&results);
    assert!(pages.len() > 1 && pages.len() <= MAX_REPLY_PAGES as usize, "{} pages", pages.len());
    for page in &pages {
        assert!(crate::wire::to_bytes(page).len() <= MAX_PAYLOAD);
    }
    let mut joined: Vec<RouteResult> = Vec::new();
    for entry in pages.into_iter().flat_map(|page| page.results) {
        match joined.last_mut() {
            Some(last) if last.request == entry.request => last.edges.extend(entry.edges),
            _ => joined.push(entry),
        }
    }
    assert_eq!(joined, results);

    let mut harness = opened(Box::new(LongPaths(16_000)));
    let mut asks = requests(&[(0, 0, 0, 3); 3]);
    for ask in &mut asks {
        ask.max_edges = PATH_CAP;
    }
    let answered = harness.solve(REVISION, &asks).expect("three long paths fit");
    assert!(answered.iter().all(|r| r.edges.len() == 16_000));
    assert!(harness.last_reply().len() > 65_536, "the reply spans several frames");

    let trips: Vec<Trip> = (0..32).map(|i| trip(i, u32::MAX)).collect();
    let mut writer = CheckedWriter::new(&trips);
    let long: Vec<EdgeId> = (0..PATH_CAP).map(EdgeId).collect();
    let full = trips.iter().map(|t| writer.push(t.id, Route::Path(&long))).find(Result::is_err);
    assert_eq!(full, Some(Err(ProviderError::Full)));
}

/// A breadth-first router: the first legal path in edge id order from the first start node to a goal node.
#[derive(Default)]
struct Bfs;

impl FindPath for Bfs {
    fn find_path(
        &mut self,
        world: &dyn TrafficWorld,
        trip: &Trip,
        path: &mut Vec<EdgeId>,
    ) -> Result<Found, ProviderError> {
        let mut frontier: Vec<(NodeId, Vec<EdgeId>)> = world.starts(trip).iter().map(|&n| (n, Vec::new())).collect();
        let mut seen: Vec<NodeId> = frontier.iter().map(|(n, _)| *n).collect();
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for (node, walked) in frontier {
                if world.is_goal(trip, node) {
                    path.extend(walked);
                    return Ok(Found::Path);
                }
                for edge in world.outgoing(node) {
                    let legal = walked.last().is_none_or(|&prev| world.may_follow(prev, edge.id));
                    if edge.allowed && legal && !seen.contains(&edge.to) {
                        seen.push(edge.to);
                        let mut longer = walked.clone();
                        longer.push(edge.id);
                        next.push((edge.to, longer));
                    }
                }
            }
            frontier = next;
        }
        Ok(Found::Unreachable)
    }
}

const REVISION: (u64, u64) = (17, 4);

fn open_record() -> OpenRecord {
    OpenRecord {
        system: 7,
        slot_major: 1,
        schema: 1,
        cell_shift: 8,
        epoch: 1,
        columns: 0b1111,
        ..OpenRecord::default()
    }
}

/// A corridor of four type-0 cells (0,0)..(0,3) in tile 0; each but the last may leave by +z. Every cell costs 1000.
fn corridor() -> (Vec<PageRecord>, u64) {
    let mut topology = 4u16.to_le_bytes().to_vec();
    for z in 0..4u8 {
        let mask: u16 = if z < 3 { 0x8888 } else { 0 };
        topology.push(z);
        topology.extend(1u16.to_le_bytes());
        topology.extend(mask.to_le_bytes());
        topology.push(0);
    }
    let mut dynamic = 4u16.to_le_bytes().to_vec();
    for z in 0..4u8 {
        dynamic.extend([z, 0]);
        dynamic.extend(1000u32.to_le_bytes());
    }
    dynamic.extend(0u16.to_le_bytes());
    let digest = projection_digest([(&0u32, &tile_digest(&topology)), (&0u32, &tile_digest(&dynamic))]);
    let pages = vec![
        PageRecord { kind: PageKind::Topology, page: 0, epoch: 1, body: topology },
        PageRecord { kind: PageKind::Dynamic, page: 0, epoch: 1, body: dynamic },
    ];
    (pages, digest)
}

fn baseline(pages: u32) -> BeginRecord {
    BeginRecord { base_graph: 0, base_inputs: 0, target_graph: 17, target_inputs: 4, pages, baseline: true }
}

/// A harness with `routes` opened and given the corridor.
fn opened(routes: Box<dyn TrafficRoutes>) -> Harness {
    let mut harness = Harness::new(routes);
    harness.open(&open_record()).expect("ready");
    let (pages, digest) = corridor();
    let sealed = harness
        .publish(&baseline(2), &pages, &SealRecord { graph: 17, inputs: 4, digest })
        .expect("the corridor is sealed");
    assert_eq!(sealed, digest);
    harness
}

/// Requests `(x1, z1)` to `(x2, z2)` by cell, ids from 1. Each end is a row of three cells along x around its cell,
/// so the cell itself is no corner of its rectangle (a one-cell rectangle is all corner).
fn requests(cells: &[(i16, i16, i16, i16)]) -> Vec<RouteRequest> {
    cells
        .iter()
        .zip(1..)
        .map(|(&(x1, z1, x2, z2), id)| RouteRequest {
            id,
            start: RouteRect { x1: x1 - 1, z1, x2: x1 + 1, z2: z1 },
            goal: RouteRect { x1: x2 - 1, z1: z2, x2: x2 + 1, z2 },
            start_types: 1,
            allowed_types: 1,
            max_edges: 64,
            ..RouteRequest::default()
        })
        .collect()
}

/// Behaviour: a provider built on the SDK answers through the guest driver: it sees the published corridor as
/// nodes and edges (ids `key * 40 + side`, each with its cell's cost), finds the legal path, answers unreachable
/// where no path exists, and delegates a path over its request's cap. Why: the SDK's world is built from the pages
/// alone and its answers come back checked (contract section 1).
#[test]
fn a_provider_answers_through_the_driver() {
    let mut harness = opened(Box::new(SingleTrip(Bfs)));
    let mut asks = requests(&[(0, 0, 0, 3), (0, 3, 0, 0), (0, 0, 0, 2)]);
    asks[2].max_edges = 1;
    let answers = harness.solve(REVISION, &asks).expect("answered");
    assert_eq!(answers[0].kind, ResultKind::Path);
    assert_eq!(answers[0].edges, [3, 43, 83]);
    assert_eq!(answers[1].kind, ResultKind::Unreachable, "the corridor is one-way");
    assert_eq!(answers[2].kind, ResultKind::Delegate, "two edges are over a cap of one");
}

/// Behaviour: a seal whose digest is not the applied pages' is answered with `DigestMismatch` and the update is
/// dropped: a solve on that revision is refused for a missing base. Why: a new revision is active only after a
/// complete, checked seal (contract section 4).
#[test]
fn a_seal_with_another_digest_is_refused() {
    let mut harness = Harness::new(Box::new(SingleTrip(Bfs)));
    harness.open(&open_record()).expect("ready");
    let (pages, digest) = corridor();
    let refused = harness.publish(&baseline(2), &pages, &SealRecord { graph: 17, inputs: 4, digest: digest ^ 1 });
    let Err(HarnessError::Guest(error)) = refused else { panic!("not refused: {refused:?}") };
    assert_eq!((error.code, error.op), (ErrorCode::DigestMismatch.raw(), ProviderOp::Seal.tag()));
    let Err(HarnessError::Guest(error)) = harness.solve(REVISION, &requests(&[(0, 0, 0, 3)])) else {
        panic!("a solve on an unsealed revision answered");
    };
    assert_eq!(error.code, ErrorCode::MissingBase.raw());
}

/// Behaviour: the same pages and requests give byte-identical answers from a fresh harness and from one reused
/// across three solves. Why: hidden mutable history must never decide outcomes (contract section 4).
#[test]
fn warm_and_cold_answers_are_identical() {
    let asks = requests(&[(0, 0, 0, 3), (0, 1, 0, 3), (0, 3, 0, 0)]);
    let mut warm = opened(Box::new(SingleTrip(Bfs)));
    for _ in 0..3 {
        warm.solve(REVISION, &asks).expect("answered");
    }
    let warm_payload = warm.last_reply()[68..].to_vec();
    let mut cold = opened(Box::new(SingleTrip(Bfs)));
    cold.solve(REVISION, &asks).expect("answered");
    assert_eq!(cold.last_reply()[68..], warm_payload);
}

/// Behaviour: a cost-only (dynamic) delta updates the edge costs a provider sees without touching the topology.
/// Why: costs are independent from topology; only dirty ranges are sent (contract section 4, item 5).
#[test]
fn a_dynamic_delta_updates_costs_only() {
    struct FirstCost;
    impl TrafficRoutes for FirstCost {
        fn solve(
            &mut self,
            world: &dyn TrafficWorld,
            trips: &[Trip],
            out: &mut dyn RouteWriter,
        ) -> Result<(), ProviderError> {
            for trip in trips {
                let cost = world.starts(trip).first().and_then(|&n| world.outgoing(n).first()).map_or(0, |e| e.cost_ms);
                out.push(trip.id, Route::Path(&[EdgeId(cost)]))?;
            }
            Ok(())
        }
    }
    let mut harness = opened(Box::new(FirstCost));
    let ask = requests(&[(0, 0, 0, 3)]);
    assert_eq!(harness.solve(REVISION, &ask).expect("answered")[0].edges, [1000]);
    let (pages, _) = corridor();
    let mut dynamic = 1u16.to_le_bytes().to_vec();
    dynamic.extend([0, 0]);
    dynamic.extend(2500u32.to_le_bytes());
    dynamic.extend(0u16.to_le_bytes());
    let digest = projection_digest([(&0u32, &tile_digest(&pages[0].body)), (&0u32, &tile_digest(&dynamic))]);
    let begin =
        BeginRecord { base_graph: 17, base_inputs: 4, target_graph: 17, target_inputs: 5, pages: 1, baseline: false };
    let page = PageRecord { kind: PageKind::Dynamic, page: 0, epoch: 1, body: dynamic };
    harness.publish(&begin, &[page], &SealRecord { graph: 17, inputs: 5, digest }).expect("the delta is sealed");
    assert_eq!(harness.solve((17, 5), &ask).expect("answered")[0].edges, [2500]);
}

/// Behaviour: the four corner cells of a request rectangle are never a start or a goal: with the start rectangle
/// x 0..=2, z -1..=1 only the corridor cell (0, 0) starts (the corner (0, 1) does not), with the goal rectangle
/// x 0..=2, z 1..=3 only (0, 2) is a goal (the corners (0, 1) and (0, 3) are not), and a breadth-first provider
/// therefore walks two edges to (0, 2) instead of stopping on the corner (0, 1). A one-cell-wide rectangle keeps its
/// middle cells. Why: the host refuses a path that leaves from or arrives on a corner (the cells diagonal to the
/// lot), and pauses the provider (contract section 5, "Corner cells of a request rectangle").
#[test]
fn request_corners_are_never_a_start_or_a_goal() {
    /// Answers each trip with its start nodes, a 900 marker, the corridor nodes that are goals, a 901 marker and
    /// its first start node (902 for none).
    struct Probe;
    impl TrafficRoutes for Probe {
        fn solve(
            &mut self,
            world: &dyn TrafficWorld,
            trips: &[Trip],
            out: &mut dyn RouteWriter,
        ) -> Result<(), ProviderError> {
            for trip in trips {
                let mut seen: Vec<EdgeId> = world.starts(trip).iter().map(|n| EdgeId(n.0)).collect();
                seen.push(EdgeId(900));
                seen.extend((0..4).filter(|&z| world.is_goal(trip, NodeId(z))).map(EdgeId));
                seen.push(EdgeId(901));
                seen.push(EdgeId(trip.from.map_or(902, |n| n.0)));
                out.push(trip.id, Route::Path(&seen))?;
            }
            Ok(())
        }
    }
    let square = |id, start: (i16, i16, i16, i16), goal: (i16, i16, i16, i16)| RouteRequest {
        id,
        start: RouteRect { x1: start.0, z1: start.1, x2: start.2, z2: start.3 },
        goal: RouteRect { x1: goal.0, z1: goal.1, x2: goal.2, z2: goal.3 },
        start_types: 1,
        allowed_types: 1,
        max_edges: 64,
        ..RouteRequest::default()
    };
    let asks = [square(1, (0, -1, 2, 1), (0, 1, 2, 3)), square(2, (-1, 0, 1, 0), (-1, 3, 1, 3))];
    let answers = opened(Box::new(Probe)).solve(REVISION, &asks).expect("answered");
    assert_eq!(answers[0].edges, [0, 900, 2, 901, 0], "the corners (0, 1) and (0, 3) are neither start nor goal");
    assert_eq!(answers[1].edges, [0, 900, 3, 901, 0], "a thin rectangle keeps its middle cells");
    let routed = opened(Box::new(SingleTrip(Bfs))).solve(REVISION, &asks[..1]).expect("answered");
    assert_eq!((routed[0].kind, routed[0].edges.as_slice()), (ResultKind::Path, &[3, 43][..]));
}
