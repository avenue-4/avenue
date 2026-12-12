//! The previous-connection rebuild end to end at a tunnel: network occupants with path infos, the full
//! connection rebuild that derives the grouped words from them, and a group table changed mid-session.
//!
//! The city is the 8 x 8 test city of [`super::tests_prior_groups`] with an occupant manager. A monorail line runs
//! along row 2 from the West map edge, through a tunnel from (1,2) to (3,2) under a hill at (2,2), on to (7,2)
//! and the East map edge, where the searches end. Between (4,2) and (6,2) it has three ways: straight on, a detour over row 1 and a
//! detour over row 3. The monorail pieces at (5,2) and (5,1) start on a viaduct, at a level the piece before them
//! does not end at. A light rail runs beside the monorail into the tunnel and has two short pieces at (5,2) and
//! (5,3). A train crosses the hill at (2,2), from North to South, so the cell beside each tunnel mouth holds a
//! network piece with none of the tunnel's paths.

use std::cell::RefCell;
use std::collections::BTreeSet;

use av_testkit::{FakeCity, World};
use framework::extension::decide::Site;

use super::prior_groups::PriorPolicy;
use super::tests_prior_groups::{
    City, MONORAIL, RAIL_PRIOR_MASK, SIDE, alternate_table, city_in, legacy_table, monorail_route, monorail_search,
    rules, words,
};
use super::*;
use crate::extension::test_support;

/// The travel types of the pieces: light rail and train (monorail is [`MONORAIL`]).
const LIGHT_RAIL: usize = 7;
const TRAIN: usize = 3;
/// The network types of the pieces (`NetworkManager::eNetworkType`).
const MONORAIL_NETWORK: u32 = 9;
const LIGHT_RAIL_NETWORK: u32 = 8;
const RAIL_NETWORK: u32 = 1;
/// The network flags of every piece: a plain transport piece, none of the flags the rebuild skips or marks.
const PIECE_FLAGS: u32 = 1;
/// Edges: West, North, East, South.
const W: u8 = 0;
const N: u8 = 1;
const E: u8 = 2;
const S: u8 = 3;
/// The level of a piece's entry on a viaduct; every other path runs at level 0.
const VIADUCT: f32 = 10.0;
/// The tunnel's mouths.
const MOUTH_A: (i32, i32) = (1, 2);
const MOUTH_B: (i32, i32) = (3, 2);

/// A piece of track: its cell, travel type, network type and paths `(entry edge, exit edge, entry level)`.
type Piece = ((i32, i32), usize, u32, &'static [(u8, u8, f32)]);

const PIECES: &[Piece] = &[
    ((0, 2), MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0)]),
    (MOUTH_A, MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0)]),
    (MOUTH_B, MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0)]),
    ((4, 2), MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0), (W, N, 0.0), (W, S, 0.0)]),
    ((5, 2), MONORAIL, MONORAIL_NETWORK, &[(W, E, VIADUCT)]),
    ((6, 2), MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0), (N, E, 0.0), (S, E, 0.0)]),
    ((7, 2), MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0)]),
    // The detour over row 1.
    ((4, 1), MONORAIL, MONORAIL_NETWORK, &[(S, E, 0.0)]),
    ((5, 1), MONORAIL, MONORAIL_NETWORK, &[(W, E, VIADUCT)]),
    ((6, 1), MONORAIL, MONORAIL_NETWORK, &[(W, S, 0.0)]),
    // The detour over row 3.
    ((4, 3), MONORAIL, MONORAIL_NETWORK, &[(N, E, 0.0)]),
    ((5, 3), MONORAIL, MONORAIL_NETWORK, &[(W, E, 0.0)]),
    ((6, 3), MONORAIL, MONORAIL_NETWORK, &[(W, N, 0.0)]),
    // The light rail.
    ((0, 2), LIGHT_RAIL, LIGHT_RAIL_NETWORK, &[(W, E, 0.0)]),
    (MOUTH_A, LIGHT_RAIL, LIGHT_RAIL_NETWORK, &[(W, E, 0.0)]),
    (MOUTH_B, LIGHT_RAIL, LIGHT_RAIL_NETWORK, &[(W, E, 0.0)]),
    ((5, 2), LIGHT_RAIL, LIGHT_RAIL_NETWORK, &[(W, E, 0.0)]),
    ((5, 3), LIGHT_RAIL, LIGHT_RAIL_NETWORK, &[(W, E, 0.0)]),
    // The train over the hill.
    ((2, 2), TRAIN, RAIL_NETWORK, &[(N, S, 0.0), (S, N, 0.0)]),
];

/// A grouped word that allows every turn, and the West entry word of a cell whose West-to-East continuation the
/// rebuild cleared (nothing the previous cell ends with meets it).
const OPEN: [u16; 4] = [0xffff; 4];
const WEST_TO_EAST_CLEARED: [u16; 4] = [0xf0ff, 0xffff, 0xffff, 0xffff];

/// The path type a travel type's pieces carry.
fn path_type(travel_type: usize) -> u32 {
    K_PATH_TYPE[K_TRAVEL_MODE_TO_TRANSIT_NETWORK[travel_type].wrap::<usize>()]
}

/// The midpoint of edge `edge` of cell `(x, z)` (16 m cells) at level `y`.
fn edge_point((x, z): (i32, i32), edge: u8, y: f32) -> Vector3 {
    let e = usize::from(edge);
    Vector3 { x: (x * 16 + 8 + K_DX[e] * 8).to_f32_lossy(), y, z: (z * 16 + 8 + K_DZ[e] * 8).to_f32_lossy() }
}

/// One path of a piece: its edges and its two end points.
struct TrackPath {
    entry: u8,
    exit: u8,
    start: Vector3,
    end: Vector3,
}

impl TrackPath {
    /// The path's key: the exit edge in the low byte, the entry edge in the next one.
    fn key(&self) -> u32 {
        u32::from(self.entry) << 8 | u32::from(self.exit)
    }

    fn path(&self) -> PathInfoPath {
        PathInfoPath { points: vec![self.start, self.end], length: 16.0, flags: 0 }
    }
}

/// The path info of a piece: its paths, all of one path type.
struct TrackPaths {
    path_type: u32,
    paths: Vec<TrackPath>,
}

impl TrackPaths {
    fn of_type(&self, path_type: PathInfoPathType) -> impl Iterator<Item = &TrackPath> {
        self.paths.iter().filter(move |_| path_type.0 == self.path_type)
    }
}

impl Object for TrackPaths {}

impl FakePathInfoInterface for TrackPaths {
    fn get_path(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        exit_edge: u8,
        _lane: u8,
        _out_path: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        let mut paths = self.of_type(path_type);
        paths.find(|p| p.entry == entry_edge && (exit_edge == 255 || p.exit == exit_edge)).map(TrackPath::path)
    }
    fn get_path_by_key(&self, value: u32, _out_path_by_key: Option<&mut f32>) -> Option<PathInfoPath> {
        self.paths.iter().find(|p| p.key() == value).map(TrackPath::path)
    }
    fn get_paths_from_entry_edge(&self, path_type: PathInfoPathType, value: u8, out_values: &mut Vec<u32>) -> i32 {
        let before = out_values.len();
        out_values.extend(self.of_type(path_type).filter(|p| p.entry == value).map(TrackPath::key));
        (out_values.len() - before).wrap::<i32>()
    }
    fn get_paths_near_end_point(
        &self,
        path_type: PathInfoPathType,
        vector: &Vector3,
        from_edge: u8,
        to_edge: u8,
        radius: f32,
    ) -> Vec<u32> {
        let near = |p: &Vector3| {
            let (dx, dy, dz) = (p.x - vector.x, p.y - vector.y, p.z - vector.z);
            (dx * dx + dy * dy + dz * dz).sqrt() <= radius
        };
        self.of_type(path_type)
            .filter(|p| (from_edge == 255 || p.entry == from_edge) && (to_edge == 255 || p.exit == to_edge))
            .filter(|p| near(&p.end))
            .map(TrackPath::key)
            .collect()
    }
}

/// A network piece standing on one cell, with its path info.
struct Track {
    me: Weak<Track>,
    cell: (i32, i32),
    network: u32,
    paths: Rc<TrackPaths>,
}

impl Track {
    fn new(&(cell, travel_type, network, paths): &Piece) -> Rc<Track> {
        let paths = paths
            .iter()
            .map(|&(entry, exit, level)| TrackPath {
                entry,
                exit,
                start: edge_point(cell, entry, level),
                end: edge_point(cell, exit, 0.0),
            })
            .collect();
        let paths = Rc::new(TrackPaths { path_type: path_type(travel_type), paths });
        Rc::new_cyclic(|me| Track { me: me.clone(), cell, network, paths })
    }
}

impl Object for Track {
    framework::interfaces! { Track { dyn OccupantInterface, dyn NetworkOccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Track {
    fn get_type(&self) -> u32 {
        OCCUPANT_TYPE_NETWORK
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        let (x, z) = self.cell;
        *out = [(x * 16 + 8).to_f32_lossy(), 0.0, (z * 16 + 8).to_f32_lossy()];
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        let (x, z) = self.cell;
        *out = GridRect { x1: x, y1: z, x2: x, y2: z };
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn NetworkOccupantInterface>)
    }
}

impl FakeNetworkOccupantInterface for Track {
    fn has_network_flag(&self, network_flag: u32) -> bool {
        PIECE_FLAGS & network_flag == network_flag
    }
    fn has_any_network_flag(&self, any_network_flag: u32) -> bool {
        PIECE_FLAGS & any_network_flag != 0
    }
    fn is_of_type(&self, network_type: NetworkManager_eNetworkType) -> bool {
        network_type.0 == self.network
    }
    fn path_connection_exists(&self, path_type: PathInfoPathType, entry: u8, exit: u8) -> i32 {
        i32::from(self.paths.of_type(path_type).any(|p| p.entry == entry && p.exit == exit))
    }
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        Some(self.paths.clone())
    }
}

/// The occupant manager: the pieces, found by the cells they stand on and their occupant type.
#[derive(Default)]
struct Pieces(Vec<Rc<Track>>);

impl Object for Pieces {}

impl FakeOccupantManagerInterface for Pieces {
    fn get_occupants_by_standard_city_cells(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        x: u32,
        _z: u32,
    ) -> bool {
        let (Some(lo), Some(hi)) = (cell, cell2) else { return false };
        let inside = |(cx, cz): (i32, i32)| lo[0] <= cx && cx <= hi[0] && lo[1] <= cz && cz <= hi[1];
        for piece in self.0.iter().filter(|p| x == OCCUPANT_TYPE_NETWORK && inside(p.cell)) {
            out_occupants.push(piece.clone());
        }
        true
    }
}

thread_local! {
    /// The `(x, z, travel type)` of every `PriorRebuildCell` question since the last [`take_asked`].
    static ASKED: RefCell<BTreeSet<(i64, i64, i64)>> = const { RefCell::new(BTreeSet::new()) };
}

fn ask(args: [i64; 4]) {
    ASKED.with(|a| a.borrow_mut().insert((args[0], args[1], args[2])));
}

fn take_asked() -> BTreeSet<(i64, i64, i64)> {
    ASKED.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

/// The questions both mouths ask for the rebuild sources `sources`.
fn asked_at_mouths(sources: &[i64]) -> BTreeSet<(i64, i64, i64)> {
    let mouths = [MOUTH_A, MOUTH_B].map(|(x, z)| (i64::from(x), i64::from(z)));
    mouths.iter().flat_map(|&(x, z)| sources.iter().map(move |&t| (x, z, t))).collect()
}

/// A mod keeping the words at tunnel cells.
fn keep_tunnel_words(_site: Site, args: [i64; 4], _current: i64) -> i64 {
    ask(args);
    0
}

/// A mod letting the rebuild run at tunnel cells too.
fn rebuild_tunnel_words(_site: Site, args: [i64; 4], _current: i64) -> i64 {
    ask(args);
    1
}

/// The tunnel city: the pieces of [`PIECES`] in the occupant manager, the tunnel's two mouths, and a full
/// connection rebuild under the policy in force, which derives every connection and word from the pieces.
fn tunnel_city() -> City {
    let city = FakeCity::new().with_size(128.0, 128.0).rc();
    let pieces = Rc::new(Pieces(PIECES.iter().map(Track::new).collect()));
    let c = city_in(World::builder().city(city.clone()).occupant_manager(pieces).build());
    let sim = &*c.sim;
    *sim.city.borrow_mut() = Some(city);
    THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow_mut()[MONORAIL] = [2.0; 13]);
    *sim.inverse_max_speed_by_network.borrow_mut() = [1.0; 13];
    *sim.initial_costs_ee0.borrow_mut() = [0.5; 9];
    *sim.travel_mode_costs.borrow_mut() = [1.0; 9];
    *sim.travel_type_flags_e95.borrow_mut() = [true; 9];
    sim.put_value_ea8(1);
    sim.put_value_f60(1.0);
    for (from, to) in [(MOUTH_A, MOUTH_B), (MOUTH_B, MOUTH_A)] {
        let tunnel = TunnelInfo {
            other_x: to.0.wrap::<u16>(),
            other_z: to.1.wrap::<u16>(),
            travel_type_mask: 1 << MONORAIL | 1 << LIGHT_RAIL,
            travel_costs: [1.0; 9],
            network_type: MONORAIL_NETWORK.wrap::<u16>(),
        };
        sim.tunnels.borrow_mut().insert(sim.cell_key(from.0, from.1), tunnel);
    }
    sim.do_connections_changed(0, 0, SIDE - 1, SIDE - 1);
    c
}

/// Starts a Gather A for a full pass on `sim` and runs one slice of it.
fn begin_gather(sim: &TrafficSimulator) -> (gather::GatherACursor, gather::PendingBatch) {
    let mut cursor = gather::GatherACursor { phase: Some(TripPhase::Full), ..gather::GatherACursor::default() };
    let mut pending = gather::PendingBatch {
        epoch: sim.world_epoch(),
        prior_rev: sim.prior_policy_rev(),
        ..gather::PendingBatch::default()
    };
    assert!(gather::gather_a_slice(sim, &mut cursor, &mut pending, &mut || true).is_none(), "the cells are copied");
    (cursor, pending)
}

/// Runs a Gather A to its batch.
fn finish_gather(
    sim: &TrafficSimulator,
    cursor: &mut gather::GatherACursor,
    pending: &mut gather::PendingBatch,
) -> snapshot::TripBatch {
    loop {
        if let Some(batch) = gather::gather_a_slice(sim, cursor, pending, &mut || false) {
            return batch;
        }
    }
}

/// The monorail search over a gathered batch, as the trip worker runs it.
fn batch_route(batch: snapshot::TripBatch) -> (i32, Vec<(u16, u16)>) {
    monorail_search(crate::path_finder::PathFinderState::with_world(snapshot::SnapshotWorld::new(batch)))
}

/// The monorail routes: through the tunnel, over row 3 or over row 1, and off the East map edge (a monorail
/// network piece is never a cell a trip ends in, so the search ends only off the map, beside (7,2)).
fn route_over_row(row: u16) -> Vec<(u16, u16)> {
    vec![(0, 2), (1, 2), (3, 2), (4, 2), (4, row), (5, row), (6, row), (6, 2), (7, 2), (8, 2)]
}

/// Behaviour: under the legacy group table the rebuild derives monorail's words (group 2) from the monorail
/// pieces, keeps them at both tunnel mouths for each rebuild source a mod asked about, and clears the viaduct
/// starts, so the monorail goes through the tunnel and over row 3. Changing only the group table to
/// `{7: 0 (source), 8: 0}` mid-session moves the policy revision and the epoch, cancels the pass in Gather A and
/// rebuilds the whole city from the pieces: only light rail is asked at the mouths, monorail now reads light
/// rail's words (group 0), kept through the tunnel and cleared at the two light rail pieces, so it goes through the
/// tunnel and over row 1. A gather begun before the change starts again and routes as the main thread does; a
/// batch gathered before the change carries the old epoch. A mod then letting the rebuild run at tunnels clears
/// light rail's words at the far mouth, and the monorail no longer passes.
/// Why: before, a group table changed mid-session left the old words until a reload, and the tunnel decision was
/// only ever seen through the helper, not through a rebuild that reads real path infos.
#[test]
fn a_group_table_changed_mid_session_rebuilds_the_tunnel_under_the_new_policy() {
    let _keep = test_support::decider(keep_tunnel_words, Site::PriorRebuildCell.bit());
    let _legacy = test_support::rules(rules(RAIL_PRIOR_MASK, Some(legacy_table())));
    take_asked();
    let c = tunnel_city();
    let sim = &*c.sim;
    assert_eq!(sim.prior_policy(), PriorPolicy::from_legacy_mask(RAIL_PRIOR_MASK));
    assert_eq!(take_asked(), asked_at_mouths(&[3, 7, 8]), "each rebuild source is asked at both mouths");
    assert_eq!(words(sim, MOUTH_B.0, MOUTH_B.1, 2), OPEN, "monorail's words are kept through the tunnel");
    assert_eq!(words(sim, 5, 2, 2), WEST_TO_EAST_CLEARED, "the viaduct start on row 2");
    assert_eq!(words(sim, 5, 1, 2), WEST_TO_EAST_CLEARED, "the viaduct start on row 1");
    assert_eq!(words(sim, 5, 2, 0), OPEN, "no train piece builds group 0 there");
    assert_eq!(monorail_route(&c), (1, route_over_row(3)));

    // A pass in Gather A, a gather of our own begun and one finished, all under the legacy table.
    {
        let mut st = sim.trip_worker.borrow_mut();
        let (cursor, pending) = begin_gather(sim);
        (st.stage, st.phase, st.gather_a, st.pending) =
            (TripPassStage::GatheringA, Some(TripPhase::Full), cursor, pending);
    }
    let (mut cursor, mut pending) = begin_gather(sim);
    let (mut old_cursor, mut old_pending) = begin_gather(sim);
    let old_batch = finish_gather(sim, &mut old_cursor, &mut old_pending);

    let (epoch, rev) = (sim.world_epoch(), sim.prior_policy_rev());
    let _alternate = test_support::rules(rules(RAIL_PRIOR_MASK, Some(alternate_table())));
    assert!(sim.refresh_prior_policy());
    let alternate = PriorPolicy::from_table(RAIL_PRIOR_MASK, &alternate_table()).expect("valid");
    assert_eq!(sim.prior_policy(), alternate);
    assert_ne!(sim.prior_policy_rev(), rev);
    assert_ne!(sim.world_epoch(), epoch);
    {
        let st = sim.trip_worker.borrow();
        assert_eq!((st.stage, st.phase, st.gather_a.phase), (TripPassStage::Idle, None, None), "the pass is cancelled");
    }
    assert_eq!(take_asked(), asked_at_mouths(&[7]), "only light rail, group 0's source, is asked");
    assert_eq!(words(sim, MOUTH_B.0, MOUTH_B.1, 0), OPEN, "light rail's words are kept through the tunnel");
    assert_eq!(words(sim, 5, 2, 0), WEST_TO_EAST_CLEARED, "the light rail piece on row 2 starts there");
    assert_eq!(words(sim, 5, 3, 0), WEST_TO_EAST_CLEARED, "the light rail piece on row 3 starts there");
    assert_eq!(words(sim, 5, 1, 2), OPEN, "group 2 is nobody's now");
    assert_eq!(monorail_route(&c), (1, route_over_row(1)));

    let batch = finish_gather(sim, &mut cursor, &mut pending);
    assert_eq!(batch.mirror.tables.rules.prior, alternate);
    assert_eq!((batch.epoch, pending.prior_rev), (sim.world_epoch(), sim.prior_policy_rev()));
    let mirrored =
        batch.mirror.rail_prior.as_ref().expect("rail words in the mirror")[sim.cell_idx(5, 2).wrap::<usize>()];
    assert_eq!(mirrored[0], WEST_TO_EAST_CLEARED, "the words rebuilt under the new table, not the ones copied before");
    assert_eq!(batch_route(batch), (1, route_over_row(1)), "the worker routes as the main thread");
    assert_ne!(old_batch.epoch, sim.world_epoch(), "a batch gathered before the change never applies exact");

    let _rebuild = test_support::decider(rebuild_tunnel_words, Site::PriorRebuildCell.bit());
    assert!(sim.refresh_prior_policy(), "a new tunnel decision under a rebuilding table rebuilds");
    assert_eq!(take_asked(), asked_at_mouths(&[7]));
    assert_eq!(words(sim, MOUTH_B.0, MOUTH_B.1, 0), WEST_TO_EAST_CLEARED, "nothing at (2,2) meets the tunnel");
    assert_eq!(monorail_route(&c).0, 0, "the tunnel is blocked");
}
