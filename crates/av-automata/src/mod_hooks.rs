//! This module exists only in Avenue: the values the traffic automata's mod hooks hand to mods
//! (docs/ARCHITECTURE.md, "Mods").
//! Each call site is one line `av_mods::site::<hook>(|| ...)`; the closures call the builders below
//! only when a mod is loaded, and the builders only read (no RNG draw, no state change), so with no
//! mod the original's code runs unchanged, and with a mod only its answer changes anything.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::Vector3;
use av_iface::{
    AutomatonInterface, NetworkManager_eNetworkType, NetworkOccupantInterface, PathInfoPathType,
    TrafficNetworkMapInterface,
};
use avenue_mod_api::{
    CarInstance, CellRect, CellXZ, Edge, ReleaseReason, RoadKind, RoadTile, TrafficFrameEvent, TrafficNetworkEvent,
    VehicleDespawnEvent, VehicleId, VehiclePathEvent, VehicleReleaseEvent,
};
use framework::cast::*;

use crate::thread_state::THREAD_STATE;
use crate::traffic_automata::{TrafficAutomatonClass, traffic_ops};

/// The side of a city cell in metres (City cell size, 16.0).
const CELL_METRES: f32 = 16.0;

/// The cell under a world position.
pub fn cell_at(p: &Vector3) -> CellXZ {
    CellXZ { x: (p.x / CELL_METRES).floor().trunc_sat::<i32>(), z: (p.z / CELL_METRES).floor().trunc_sat::<i32>() }
}

fn cell_of(a: &dyn AutomatonInterface) -> CellXZ {
    let mut p = [0.0f32; 3];
    a.get_position(&mut p);
    cell_at(&Vector3 { x: p[0], y: p[1], z: p[2] })
}

/// A vehicle's identity while it lives: the address of the automaton object (the leaf class, the
/// same object behind `&dyn TrafficAutomatonClass` and `Rc<dyn AutomatonInterface>`).
pub fn vehicle_id<T: ?Sized>(a: *const T) -> VehicleId {
    VehicleId(a.cast::<()>() as usize as u64)
}

/// The path type of a path key (`key >> 24 & 0xf`, as `GetRandomPathWildcard` takes it).
pub fn key_path_type(key: u32) -> u32 {
    key >> 24 & 0xf
}

/// The edge of a path key's entry byte (`key >> 8`, edges 0 west .. 3 south).
pub fn key_entry_edge(key: u32) -> Edge {
    Edge::from_index((key >> 8 & 0xff) as usize).unwrap_or(Edge::West)
}

/// The vehicle about to choose a random path.
pub fn path(this: &dyn TrafficAutomatonClass, position: Vector3, key: u32) -> VehiclePathEvent {
    VehiclePathEvent {
        vehicle: vehicle_id(this),
        cell: cell_at(&position),
        path_type: key_path_type(key),
        entry: key_entry_edge(key),
        key,
    }
}

/// The exit byte of a [`VehiclePathEvent::key`] that asks the mod to choose the exit edge.
pub const ANY_EXIT: u32 = 0xff;

/// The vehicle about to choose the exit edge of the next tile of its lookahead (`occ`, entered across `entry`); the key's exit byte is [`ANY_EXIT`].
pub fn lookahead_path(
    this: &dyn TrafficAutomatonClass,
    occ: &dyn NetworkOccupantInterface,
    path_type: u32,
    entry: u8,
) -> VehiclePathEvent {
    let (mut x, mut z) = (0u32, 0u32);
    occ.get_occupied_cell(&mut x, &mut z);
    VehiclePathEvent {
        vehicle: vehicle_id(this),
        cell: CellXZ { x: x.cast_signed(), z: z.cast_signed() },
        path_type,
        entry: Edge::from_index(usize::from(entry & 3)).unwrap_or(Edge::West),
        key: lookahead_key(path_type, entry),
    }
}

/// The key of a lookahead choice: the path type, the entry edge and [`ANY_EXIT`]; a mod answers it
/// with the exit edge in the low byte (`type << 24 | entry << 8 | exit`, the key the original
/// stores in the node).
pub fn lookahead_key(path_type: u32, entry: u8) -> u32 {
    path_type << 24 | u32::from(entry) << 8 | ANY_EXIT
}

/// The vehicle path site of the lookahead choice: the exit edge a mod answered for the tile, when the tile has a car path from `entry` to it (a read of the tile's car paths); counted in [`paths_guided`]. `None` (no mod, no answer, no such path): the built-in density choice runs.
pub fn lookahead_exit(
    this: &dyn TrafficAutomatonClass,
    occ: &Rc<dyn NetworkOccupantInterface>,
    path_type: u32,
    entry: u8,
) -> Option<u8> {
    let key = av_mods::site::vehicle_path(|| lookahead_path(this, &**occ, path_type, entry))?;
    let exit = u8::try_from(key & 0xff).ok().filter(|&e| e < 4)?;
    if occ.path_connection_exists(PathInfoPathType(path_type), entry, exit) == 0 {
        return None;
    }
    THREAD_STATE.with(|tls| tls.paths_guided.set(tls.paths_guided.get() + 1));
    Some(exit)
}

/// The `VehicleKeepAlive` site (`ShouldKeepAlive` and `RecallAutomatonFromNetwork`): true when a
/// mod keeps the vehicle, counted in [`keep_alives`].
pub fn kept_alive(event: impl FnOnce() -> VehicleReleaseEvent) -> bool {
    let keep = av_mods::site::vehicle_keep_alive(event);
    if keep {
        THREAD_STATE.with(|tls| tls.keep_alives.set(tls.keep_alives.get() + 1));
    }
    keep
}

/// Lookahead exits a mod chose on this thread (tests and tools).
pub fn paths_guided() -> u64 {
    THREAD_STATE.with(|tls| Cell::get(&tls.paths_guided))
}

/// Releases a mod cancelled on this thread (tests and tools).
pub fn keep_alives() -> u64 {
    THREAD_STATE.with(|tls| Cell::get(&tls.keep_alives))
}

/// Where the built-in check would answer false.
pub fn lifespan(this: &dyn TrafficAutomatonClass, position: Vector3, layer: u32, key: u32) -> VehicleReleaseEvent {
    VehicleReleaseEvent {
        vehicle: vehicle_id(this),
        cell: cell_at(&position),
        layer,
        path_type: key_path_type(key),
        reason: ReleaseReason::Lifespan,
    }
}

/// A candidate the built-in logic would fade out.
pub fn recall(a: &Rc<dyn AutomatonInterface>, layer: u32, path_type: u32) -> VehicleReleaseEvent {
    VehicleReleaseEvent {
        vehicle: vehicle_id(Rc::as_ptr(a)),
        cell: cell_of(&**a),
        layer,
        path_type,
        reason: ReleaseReason::Recall,
    }
}

/// The share of the manager's maximum that off-screen keeps may fill: a quarter stays free so spawning (count over the maximum: no spawn for a priority-0 car) keeps producing cars in view. Added for mods; no built-in equivalent.
const OFFSCREEN_SHARE_NUM: i32 = 3;
const OFFSCREEN_SHARE_DEN: i32 = 4;

/// The keep-alive check in the animation tick: when the frustum cull finds an automaton off-screen and would remove it, the mods are asked first. Only a traffic automaton not already fading out is offered, and only while `count` is under 3/4 of `max`. With no mod loaded the first check (one relaxed atomic load) returns false and the normal removal proceeds.
pub fn offscreen_kept(a: &Rc<dyn AutomatonInterface>, marked_for_remove: bool, count: i32, max: i32) -> bool {
    if !av_mods::site::active() || marked_for_remove || !offscreen_room(count, max) {
        return false;
    }
    let Some(t) = crate::automata::automaton_class_of(a).and_then(|c| c.as_traffic_automaton()) else { return false };
    kept_alive(|| VehicleReleaseEvent {
        vehicle: vehicle_id(Rc::as_ptr(a)),
        cell: cell_of(&**a),
        layer: t.traffic().populate_layer.get(),
        path_type: key_path_type(t.get_path_key()),
        reason: ReleaseReason::Offscreen,
    })
}

/// True while off-screen keeps leave a quarter of the manager's maximum free for new spawns.
pub fn offscreen_room(count: i32, max: i32) -> bool {
    i64::from(count) * i64::from(OFFSCREEN_SHARE_DEN) < i64::from(max) * i64::from(OFFSCREEN_SHARE_NUM)
}

/// The vehicle leaving.
pub fn despawn(a: &Rc<dyn AutomatonInterface>, immediate: bool) -> VehicleDespawnEvent {
    let path_type = traffic_ops(a).map_or(0, |t| key_path_type(t.get_path_key()));
    VehicleDespawnEvent { vehicle: vehicle_id(Rc::as_ptr(a)), cell: cell_of(&**a), path_type, immediate }
}

/// Path type 1: the car paths.
const CAR_PATHS: PathInfoPathType = PathInfoPathType(1);

/// The road kind of a network occupant (read from its network type), or `None` for a network cars do not drive (rail, pipes, power, subway, ...). A highway piece that is also a road, avenue or one-way road is a ramp.
pub fn road_kind(occ: &dyn NetworkOccupantInterface) -> Option<RoadKind> {
    use NetworkManager_eNetworkType as T;
    let is = |t: T| occ.is_of_type(t);
    let ground = is(T::ROAD) || is(T::AVENUE) || is(T::ONE_WAY_ROAD) || is(T::STREET) || is(T::DIRT_ROAD);
    Some(if is(T::HIGHWAY) && ground {
        RoadKind::Ramp
    } else if is(T::HIGHWAY) {
        RoadKind::Highway
    } else if is(T::GROUND_HIGHWAY) {
        RoadKind::GroundHighway
    } else if is(T::AVENUE) {
        RoadKind::Avenue
    } else if is(T::ONE_WAY_ROAD) {
        RoadKind::OneWay
    } else if is(T::ROAD) {
        RoadKind::Road
    } else if is(T::STREET) || is(T::DIRT_ROAD) {
        RoadKind::Street
    } else {
        return None;
    })
}

/// One road tile for traffic mods: the occupant's kind and its car paths, entry edge to exit edge. Edges are numbered 0 west, 1 north, 2 east, 3 south. `None` without a road kind or a car path.
pub fn road_tile(occ: &dyn NetworkOccupantInterface, cell: CellXZ) -> Option<RoadTile> {
    let kind = road_kind(occ)?;
    let turns: [u8; 4] = std::array::from_fn(|e_in| {
        (0..4u8)
            .filter(|&e_out| occ.path_connection_exists(CAR_PATHS, e_in.trunc::<u8>(), e_out) != 0)
            .fold(0, |m, e| m | 1 << e)
    });
    if turns == [0; 4] {
        return None;
    }
    let elevated = matches!(kind, RoadKind::Highway | RoadKind::Ramp);
    Some(RoadTile { cell, kind, turns, elevated })
}

/// Every road tile of a `cells_x` x `cells_z` city (the `TileInfo` chain of each cell; the first road of a cell), and the map-edge cells whose car paths cross the map's border (the neighbour connections).
pub fn road_tiles(
    net: &dyn TrafficNetworkMapInterface,
    cells_x: i32,
    cells_z: i32,
    tiles: &mut Vec<RoadTile>,
    connections: &mut Vec<CellXZ>,
) {
    use av_iface::TrafficTileInfo;
    tiles.clear();
    connections.clear();
    for z in 0..cells_z {
        for x in 0..cells_x {
            let mut t = net.get_tile_info_at_cell(x, z).map(|t| t as std::rc::Rc<dyn TrafficTileInfo>);
            while let Some(info) = t {
                if let Some(tile) = info.network_occupant().and_then(|o| road_tile(&*o, CellXZ { x, z })) {
                    tiles.push(tile);
                    break;
                }
                t = info.next();
            }
        }
    }
    connections.extend(tiles.iter().filter(|t| crosses_border(t, cells_x, cells_z)).map(|t| t.cell));
}

/// A tile on the map edge with a car path across the border.
pub fn crosses_border(t: &RoadTile, cells_x: i32, cells_z: i32) -> bool {
    let border = [t.cell.x == 0, t.cell.z == 0, t.cell.x == cells_x - 1, t.cell.z == cells_z - 1];
    (0..4).any(|e| border[e] && t.edges() >> e & 1 != 0)
}

/// The city's road network for traffic mods (`av_mods::site::traffic_network`): the call site is
/// `site::traffic_network(|| crate::mod_hooks::road_network(&*net, x, z))`.
pub fn road_network(net: &dyn TrafficNetworkMapInterface, cells_x: i32, cells_z: i32) -> TrafficNetworkEvent {
    let (mut tiles, mut connections) = (Vec::new(), Vec::new());
    road_tiles(net, cells_x, cells_z, &mut tiles, &mut connections);
    TrafficNetworkEvent { cells: (cells_x.max(0).cast_unsigned(), cells_z.max(0).cast_unsigned()), tiles, connections }
}

/// One frame for traffic mods: the time since the last one and the visible cells. `elapsed_ms` is the animation tick's float, in milliseconds (about 16 at 60 frames a second); the event carries seconds (0 while paused, the caller's choice).
pub fn traffic_frame(net: &dyn TrafficNetworkMapInterface, elapsed_ms: f32) -> TrafficFrameEvent {
    TrafficFrameEvent { seconds: frame_seconds(elapsed_ms), view: visible_cells(net) }
}

/// `DoAnimationTick`'s milliseconds as the seconds of `TrafficFrameEvent`.
pub fn frame_seconds(elapsed_ms: f32) -> f32 {
    elapsed_ms * 0.001
}

/// The cells currently visible on the traffic network map.
pub fn visible_cells(net: &dyn TrafficNetworkMapInterface) -> CellRect {
    let r = net.get_visible_cell_rect();
    CellRect { x0: r.x1, z0: r.y1, x1: r.x2, z1: r.y2 }
}

thread_local! {
    /// Set when a network occupant is inserted or removed; the next animation tick hands the mods the new network and clears it.
    static NETWORK_DIRTY: Cell<bool> = const { Cell::new(false) };
}

/// The vehicle spawn site of the traffic spawns: true when a mod cancels the spawn, counted in [`spawns_cancelled`].
pub fn spawn_cancelled(event: impl FnOnce() -> avenue_mod_api::VehicleSpawnEvent) -> bool {
    let cancel = av_mods::site::vehicle_spawn(event) == avenue_mod_api::Flow::Cancel;
    if cancel {
        THREAD_STATE.with(|tls| tls.spawns_cancelled.set(tls.spawns_cancelled.get() + 1));
    }
    cancel
}

/// Traffic spawns the mods cancelled on this thread (tests and tools).
pub fn spawns_cancelled() -> u64 {
    THREAD_STATE.with(|tls| Cell::get(&tls.spawns_cancelled))
}

/// Marks the traffic network as changed (a flag store; behaviour does not change).
pub fn network_changed() {
    NETWORK_DIRTY.with(|d| d.set(true));
}

/// True once after each [`network_changed`].
pub fn take_network_dirty() -> bool {
    NETWORK_DIRTY.with(|d| d.replace(false))
}

/// Runs `f` on this frame's mod car buffer (cleared by the caller at the frame's start).
pub fn with_mod_cars<R>(f: impl FnOnce(&mut Vec<CarInstance>) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.mod_cars.borrow_mut()))
}

/// Takes the mod cars of the frame.
pub fn take_mod_cars() -> Vec<CarInstance> {
    THREAD_STATE.with(|tls| std::mem::take(&mut *tls.mod_cars.borrow_mut()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_16_metres_and_floor_negative_positions() {
        assert_eq!(cell_at(&Vector3 { x: 0.0, y: 5.0, z: 15.9 }), CellXZ { x: 0, z: 0 });
        assert_eq!(cell_at(&Vector3 { x: 16.0, y: 0.0, z: 33.0 }), CellXZ { x: 1, z: 2 });
        assert_eq!(cell_at(&Vector3 { x: -0.5, y: 0.0, z: 0.0 }), CellXZ { x: -1, z: 0 });
    }

    /// Behaviour: the frame event carries seconds. Why: `DoAnimationTick`'s float is milliseconds
    /// (about 16 a frame at 60 Hz, seen in a game run) and `TrafficFrameEvent::seconds` is seconds; given
    /// the milliseconds, a traffic mod would run 1000 times too much time per frame.
    #[test]
    fn frame_milliseconds_become_seconds() {
        assert!((frame_seconds(16.0) - 0.016).abs() < 1e-7);
        assert_eq!(frame_seconds(0.0), 0.0);
    }

    /// Behaviour: a lookahead choice asks with the exit byte 0xff and the node key's layout. Why: the lookahead key stores `type << 24 | entry << 8 | exit`; a mod answers the exit in the low byte, and 0xff tells it apart from the random-path choice's full key.
    #[test]
    fn a_lookahead_choice_asks_for_any_exit() {
        let k = lookahead_key(1, 3);
        assert_eq!(k, 0x0100_03ff);
        assert_eq!((key_path_type(k), key_entry_edge(k), k & 0xff), (1, Edge::South, ANY_EXIT));
    }

    /// Behaviour: with no mod, nothing is kept alive and nothing is counted. Why: the keep-alive and recall checks answer false when no mod answers them.
    #[test]
    fn with_no_mod_nothing_is_kept_alive() {
        let before = keep_alives();
        let keep = kept_alive(|| unreachable!("no mod: the event is never built"));
        assert!(!keep);
        assert_eq!(keep_alives(), before);
    }

    /// Behaviour: with no mod, the frustum cull is never cancelled. Why: without a mod, every automaton outside the view is removed.
    #[test]
    fn with_no_mod_the_offscreen_cull_runs() {
        let before = keep_alives();
        let a: Rc<dyn AutomatonInterface> = Rc::new(Car);
        assert!(!offscreen_kept(&a, false, 0, 250));
        assert_eq!(keep_alives(), before);
    }

    /// Behaviour: off-screen keeps stop at 3/4 of the manager's maximum. Why: spawning refuses a priority-0 car once the count is over the maximum, so kept cars out of view must not starve the spawns in view.
    #[test]
    fn offscreen_keeps_leave_a_quarter_free() {
        assert!(offscreen_room(0, 250));
        assert!(offscreen_room(187, 250));
        assert!(!offscreen_room(188, 250));
        assert!(!offscreen_room(5, 0));
    }

    #[test]
    fn path_type_is_the_key_nibble() {
        assert_eq!(key_path_type(0x0100_0200), 1);
        assert_eq!(key_path_type(0x1300_0000), 3);
    }

    use av_iface::*;

    /// An automaton that is only ever passed along.
    struct Car;
    impl Object for Car {}
    impl FakeAutomatonInterface for Car {}

    /// A road occupant of `types` (eNetworkType values) whose car paths are `paths` (entry, exit).
    struct Road {
        types: &'static [u32],
        paths: &'static [(u8, u8)],
    }
    impl Object for Road {}
    impl FakeNetworkOccupantInterface for Road {
        fn is_of_type(&self, ty: NetworkManager_eNetworkType) -> bool {
            self.types.contains(&ty.0)
        }
        fn path_connection_exists(&self, path_type: PathInfoPathType, a: u8, b: u8) -> i32 {
            i32::from(path_type.0 == 1 && self.paths.contains(&(a, b)))
        }
    }

    fn occupant(types: &'static [u32], paths: &'static [(u8, u8)]) -> Road {
        Road { types, paths }
    }

    #[test]
    fn a_road_tile_has_its_kind_and_car_paths_by_edge() {
        // A one-way road west -> east: one path, from edge 0 to edge 2.
        let o = occupant(&[10], &[(0, 2)]);
        let t = road_tile(&o, CellXZ { x: 3, z: 4 }).unwrap();
        assert_eq!((t.kind, t.turns, t.elevated), (RoadKind::OneWay, [0b0100, 0, 0, 0], false));
        // An elevated highway piece that is also a road: a ramp, above the ground.
        let r = road_tile(&occupant(&[2, 0], &[(1, 3), (3, 1)]), CellXZ::default()).unwrap();
        assert_eq!((r.kind, r.elevated), (RoadKind::Ramp, true));
        // Rail: no road kind; a road with no car path: nothing to drive.
        assert!(road_tile(&occupant(&[1], &[(0, 2)]), CellXZ::default()).is_none());
        assert!(road_tile(&occupant(&[0], &[]), CellXZ::default()).is_none());
    }

    #[test]
    fn a_neighbour_connection_is_a_car_path_across_the_map_edge() {
        let along_x = RoadTile {
            cell: CellXZ { x: 0, z: 5 },
            kind: RoadKind::Road,
            turns: [0b0100, 0, 0b0001, 0],
            elevated: false,
        };
        assert!(crosses_border(&along_x, 64, 64), "west edge of cell x = 0");
        let along_z = RoadTile { cell: CellXZ { x: 0, z: 5 }, turns: [0, 0b1000, 0, 0b0010], ..along_x };
        assert!(!crosses_border(&along_z, 64, 64), "runs along the border, not across it");
        let inner = RoadTile { cell: CellXZ { x: 5, z: 5 }, ..along_x };
        assert!(!crosses_border(&inner, 64, 64));
    }
}
