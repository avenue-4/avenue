//! The projection's pages, revisions and bounds over the fixture city and a fully connected city.

use avenue_mod_api::provider::schema::{MAX_FRAME, MAX_PAYLOAD, PageKind, RequestBody};

use super::super::snapshot::{NetworkMirror, SnapshotWorld, SwitchLite, TripBatch, TripPhase, TripStats};
use super::super::{CellPathRecord, TunnelInfo};
use super::fixture::{ROAD, ROW, SIDE, city, gather, key, page, road_cell};
use super::journal::{JOURNAL_CAP, Mark, Marks};
use super::overlay::OverlayPort;
use super::pages::{MAX_CELL_SHIFT, Projection, ProjectionFault, admit};
use super::port::{RoutePort, Session, open_record};
use crate::path_finder::PathFinderNetworkInfo;
use av_iface::GridRect;

/// Every page of the 40 x 40 fixture map (3 x 3 tiles).
fn map_pages() -> Vec<u32> {
    (0..3).flat_map(|tx| (0..3).map(move |tz| tx << 4 | tz)).collect()
}

/// Behaviour: removing the road across the tile boundary at x = 15/16 (the real connection rebuild of cell 15)
/// changes exactly the two tiles of both endpoints (pages 1 and 17); every other tile digest is bit-identical, and the
/// incremental digest equals a fresh projection's.
/// Why: an edit must publish its endpoints and adjacent dependencies, and nothing else (contract section 4, "Avoid
/// sending the city again" item 3).
#[test]
fn one_edge_change_leaves_unrelated_pages_untouched() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let (mut projection, _) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
    let before: Vec<_> = map_pages().into_iter().map(|p| (p, projection.tile(p))).collect();
    sim.do_connections_changed(15, ROW, 15, ROW);
    let (world, marks) = gather(&sim);
    let delta = projection.advance(&world, &marks).expect("advance").expect("a delta");
    let mut changed: Vec<u32> = delta.pages.iter().map(|p| p.page).collect();
    changed.dedup();
    assert_eq!(changed, [page(15, ROW), page(16, ROW)]);
    for (p, digest) in before {
        if !changed.contains(&p) {
            assert_eq!(projection.tile(p), digest, "page {p} untouched");
        }
    }
    let (fresh, _) = Projection::fresh(sim.projection_city(), &world).expect("fresh");
    assert_eq!(projection.digest(), fresh.digest());
}

/// A city of `side` x `side` cells (cell shift 8) where every cell has all nine travel types in every direction,
/// all six networks, a transit switch and a tunnel: the largest pages schema 1 can produce.
fn full_world(side: i32) -> SnapshotWorld {
    let shift = 8u32;
    let keys = 1usize << (2 * shift);
    let mut m = NetworkMirror {
        cell_shift: shift,
        map_rect: GridRect { x1: 0, y1: 0, x2: side - 1, y2: side - 1 },
        highway_return_bounds: (side - 1, side - 1),
        ..NetworkMirror::default()
    };
    m.cells = vec![CellPathRecord { connection_masks: [0xffff; 9], ..CellPathRecord::INIT }; keys].into_boxed_slice();
    m.network_start = (0..=keys as u32).map(|k| k * 6).collect();
    let info = PathFinderNetworkInfo { congestion_scale: 0.75, kind: 1, extra_step_cost: 0.125 };
    m.networks = (0..keys).flat_map(|_| (0..6u8).map(move |n| (n, info))).collect();
    m.traffic = std::array::from_fn(|_| vec![3.0f32; keys].into_boxed_slice());
    m.transit_switch_keys = vec![1u32; keys].into_boxed_slice();
    m.switches = vec![(1, SwitchLite { load: 1.0, entry_cost: 1.0, fare: 0.0 })];
    m.switch_capacities = vec![10.0];
    m.tunnels = (0..keys as u32).map(|k| (k, TunnelInfo { other_x: 1, other_z: 1, ..TunnelInfo::default() })).collect();
    m.tables.inverse_maximum_speed = [[0.333; 13]; 9];
    m.tables.travel_type_affected_by_traffic = [true; 9];
    m.tables.congestion_curve = vec![(0.0, 1.0), (10.0, 3.0)];
    m.tables.transit_switch_entry_cost = Some(2.0);
    SnapshotWorld::new(TripBatch { epoch: 0, phase: TripPhase::Full, mirror: Box::new(m), stats: TripStats::default() })
}

/// Behaviour: on a fully connected 256 x 256 city every page body is within 61,440 bytes and every frame the
/// overlay received is within 65,536; a city of cell shift 11 is refused before anything is scanned; a store too
/// small for the baseline plus the workspace is refused with the exact needed and available bytes.
/// Why: pages are split before encoding and never sent down an oversize path; an oversized map is refused at
/// admission, never silently cut (contract section 4).
#[test]
fn pages_fit_the_frame_and_oversized_cities_are_refused() {
    let world = full_world(256);
    let mut projection = Projection::new(1, 8).expect("shift 8");
    let baseline = projection.baseline(&world).expect("a baseline");
    assert_eq!(baseline.pages.len(), 2 * 256, "a topology and a dynamic page per tile");
    let largest = baseline.pages.iter().map(|p| p.body.len()).max().expect("pages");
    assert!(largest <= MAX_PAYLOAD, "largest body {largest}");
    assert!(largest > 15_000, "the dynamic page is near its worst case: {largest}");
    let mut session =
        Session::open(OverlayPort::default(), &projection, &open_record(&projection, 1, 1 << 26)).expect("open");
    session.publish(&mut projection, &world, &baseline).expect("published");
    let frames = &session.port().frames;
    assert!(frames.iter().all(|&f| f <= MAX_FRAME), "largest frame {:?}", frames.iter().max());
    assert_eq!(session.port().cache.digest(), projection.digest());

    assert_eq!(Projection::new(1, 11).err(), Some(ProjectionFault::CellShift { cell_shift: 11, max: MAX_CELL_SHIFT }));
    let needed = baseline.body_bytes() + 4096;
    assert_eq!(admit(&baseline, 4096, needed), Ok(()));
    assert_eq!(
        admit(&baseline, 4096, needed - 1),
        Err(ProjectionFault::AdmissionRefused { needed, available: needed - 1 })
    );
}

/// Behaviour: a graph revision at `u64::MAX` cannot advance: a topology edit gives `RevisionExhausted` and the
/// projection keeps its revision; an inputs revision at its end likewise.
/// Why: a live counter never wraps; a wrapped revision would let a stale answer pass as current.
#[test]
fn revisions_never_wrap() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    for (seed, edit) in [((u64::MAX - 1, 0), true), ((0, u64::MAX), false)] {
        let mut projection = Projection::new(sim.projection_city(), world.mirror.cell_shift).expect("new");
        projection.seed_revisions(seed.0, seed.1);
        projection.baseline(&world).expect("the baseline takes the last graph revision");
        let before = projection.revision();
        if edit {
            sim.do_connections_changed(10, ROW, 10, ROW);
        } else {
            sim.entry_cost_curve.borrow_mut().data = vec![super::fixture::point(0.0, 7.0)];
            sim.update_transit_switch_entry_cost();
        }
        let (world, marks) = gather(&sim);
        assert_eq!(projection.advance(&world, &marks), Err(ProjectionFault::RevisionExhausted));
        assert_eq!(projection.revision(), before);
    }
}

/// Behaviour: 4,097 marks drain as `Overflowed`; the next advance rescans every tile once (one scan of every map
/// cell) and still matches a fresh projection.
/// Why: a consumer that fell behind is never handed a partial list; it rescans once.
#[test]
fn an_overflowed_journal_forces_one_full_rescan() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let (mut projection, _) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
    for x in 0..=JOURNAL_CAP as i32 {
        sim.mark_projection(|| {
            Mark::Inputs(super::journal::InputsClass::Costs, Some(GridRect { x1: x, y1: 0, x2: x, y2: 0 }))
        });
    }
    road_cell(&sim, 30, ROW + 5, super::fixture::EAST_WEST);
    let (world, marks) = gather(&sim);
    assert_eq!(marks, Marks::Overflowed);
    let scanned = projection.stats().cells_scanned;
    projection.advance(&world, &marks).expect("advance").expect("the new cell is published");
    assert_eq!(projection.stats().cells_scanned - scanned, (SIDE * SIDE) as u64);
    let (fresh, _) = Projection::fresh(sim.projection_city(), &world).expect("fresh");
    assert_eq!(projection.digest(), fresh.digest());
}

/// Behaviour: after a road edit the overlay's cache lacks the removed edges (a removed cell has no outgoing edge,
/// and the cell before it still has its own), its costs follow, and its digest equals a fresh projection's.
/// Why: this is the first consumer of deltas (the plan's exit "an overlay consumes deltas after a road edit").
#[test]
fn an_overlay_consumes_deltas_after_a_road_edit() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let (mut projection, baseline) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
    let mut session =
        Session::open(OverlayPort::default(), &projection, &open_record(&projection, 1, 1 << 26)).expect("open");
    session.publish(&mut projection, &world, &baseline).expect("baseline");
    let removed = key(20, ROW);
    let east = |k: u32| k * 40 + 4 + 2;
    assert!(session.port().cache.outgoing(removed).contains(&east(removed)));
    assert!(session.port().cache.cost_ms(removed, 1).is_some());

    sim.do_connections_changed(20, ROW, 20, ROW);
    let (world, marks) = gather(&sim);
    let delta = projection.advance(&world, &marks).expect("advance").expect("a delta");
    session.publish(&mut projection, &world, &delta).expect("delta");
    let cache = &session.port().cache;
    assert_eq!(cache.outgoing(removed), Vec::<u32>::new());
    assert_eq!(cache.cost_ms(removed, 1), None);
    let before = key(ROAD.0 + 1, ROW);
    assert!(cache.outgoing(before).contains(&east(before)), "outside the rebuilt rectangle");
    assert_eq!(cache.revision(), Some(projection.revision()));
    let (fresh, _) = Projection::fresh(sim.projection_city(), &world).expect("fresh");
    assert_eq!(cache.digest(), fresh.digest());
    assert!(session.port().ops.iter().all(|op| !matches!(op, RequestBody::Solve(_))), "the overlay never routes");
}

/// Behaviour: a traffic mark on one tile (what a pass's apply reports) republishes only that tile's dynamic page;
/// a mark for a column schema 1 does not publish (a budget) rescans nothing.
/// Why: costs are independent from topology and only dirty ranges are sent.
#[test]
fn traffic_marks_republish_only_dynamic_pages_of_their_tiles() {
    let (sim, _) = city();
    let (world, _) = gather(&sim);
    let (mut projection, _) = Projection::fresh(sim.projection_city(), &world).expect("a baseline");
    let grid = sim.traffic_grids.borrow()[1].clone();
    crate::aura_simulator::tests_support::put(&grid, 3, ROW as usize, 9.0);
    sim.mark_projection(|| Mark::Traffic(vec![page(3, ROW)]));
    sim.mark_budget();
    let (world, marks) = gather(&sim);
    let scanned = projection.stats().cells_scanned;
    let delta = projection.advance(&world, &marks).expect("advance").expect("a delta");
    assert_eq!(projection.stats().cells_scanned - scanned, 16 * 16, "one tile");
    assert_eq!(delta.pages.iter().map(|p| (p.kind, p.page)).collect::<Vec<_>>(), [(PageKind::Dynamic, page(3, ROW))]);
    assert_eq!((delta.base.0, delta.target.0), (1, 1), "the graph stays");
    assert_eq!(delta.target.1, delta.base.1 + 1);
}

/// Behaviour: the overlay answers every request of a solve `Unreachable`, under its id, one answer per request.
/// Why: the overlay is read-only; it must never produce a route the host could apply.
#[test]
fn the_overlay_answers_unreachable_for_every_request() {
    let mut port = OverlayPort::default();
    let request = avenue_mod_api::provider::schema::RouteRequest { id: 7, ..Default::default() };
    let mut out = Vec::new();
    port.solve((1, 1), &[request.clone(), request], &mut out).expect("solve");
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|r| r.request == 7 && r.kind == avenue_mod_api::provider::schema::ResultKind::Unreachable));
}

/// Behaviour: a gather drains the journal once, before its first cell is copied; a mark recorded during the gather
/// stays for the next one; and when the gather restarts (the policy moved under it) the marks it drained are kept and
/// the restart drains again.
/// Why: a change marked before the copy is in this mirror; one marked after may not be, so it must reach the next
/// pass, and a restart must never lose what it drained.
#[test]
fn the_gather_drains_before_copying_and_keeps_its_marks_across_a_restart() {
    use super::super::gather::{GatherACursor, PendingBatch, gather_a_slice};
    let (sim, _) = city();
    sim.mark_policy();
    let mut cursor = GatherACursor::default();
    let mut pending = PendingBatch::default();
    assert!(gather_a_slice(&sim, &mut cursor, &mut pending, &mut || true).is_none(), "one chunk, out of time");
    assert_eq!(pending.marks, Marks::Some(vec![Mark::Policy]));
    sim.mark_topology_all();
    sim.prior_policy_rev.set(sim.prior_policy_rev.get() + 1);
    while gather_a_slice(&sim, &mut cursor, &mut pending, &mut || false).is_none() {}
    assert_eq!(pending.marks, Marks::Some(vec![Mark::Policy, Mark::TopologyAll]), "kept, then drained again");
    assert!(sim.drain_projection_marks().is_empty());
}
