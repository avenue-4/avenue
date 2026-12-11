//! Exercises `Update` with a recording draw context, a fake traffic map (`GetVisibleCellRect`, `GetTileInfoAtCell`), and network occupants and path infos with one path each.
use super::*;
use av_iface::prelude::ctx;
use framework::libcxx::UnorderedMap;
use std::cell::RefCell;

/// Network occupant double: serves one path info and a fixed altitude, counting both queries.
struct NetOcc {
    path_info: Option<Rc<dyn PathInfoInterface>>,
    altitude: f32,
    path_info_calls: Cell<u32>,
    altitude_calls: Cell<u32>,
}
impl Object for NetOcc {}
impl FakeNetworkOccupantInterface for NetOcc {
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.path_info_calls.set(self.path_info_calls.get() + 1);
        self.path_info.clone()
    }
    fn get_altitude(&self, _value: f32, _value2: f32) -> f32 {
        self.altitude_calls.set(self.altitude_calls.get() + 1);
        self.altitude
    }
}

/// Traffic map double: a fixed visible rect and a queue of tiles handed out one per lookup.
struct Net {
    rect: GridRect<i32>,
    tiles: RefCell<std::collections::VecDeque<Rc<dyn TrafficTileInfo>>>,
    lookups: Cell<u32>,
}
impl Net {
    fn new(rect: GridRect<i32>, tiles: Vec<Rc<dyn TrafficTileInfo>>) -> Rc<Net> {
        Rc::new(Net { rect, tiles: RefCell::new(tiles.into()), lookups: Cell::new(0) })
    }
}
impl Object for Net {}
impl FakeTrafficNetworkMapInterface for Net {
    fn get_tile_info_at_cell(&self, _x: i32, _z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.lookups.set(self.lookups.get() + 1);
        self.tiles.borrow_mut().pop_front()
    }
    fn get_visible_cell_rect(&self) -> GridRect<i32> {
        self.rect
    }
}

/// City double that serves an optional traffic network.
struct City {
    net: RefCell<Option<Rc<dyn TrafficNetworkMapInterface>>>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        self.net.borrow().clone()
    }
}

#[derive(Default)]
struct Rec {
    log: Vec<String>,
    draws: Vec<(u32, u32, Vec<PathInfoVertex>)>,
}
impl PathInfoDrawContext for Rec {
    fn reset_model_view_transform(&mut self) {
        self.log.push("reset".into());
    }
    fn set_render_state(&mut self, _state: &PackedRenderStateBits) {
        self.log.push("rs".into());
    }
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &PathInfoVertices) {
        self.draws.push((prim, format, verts[..count as usize].to_vec()));
    }
}

struct Pi {
    map: RefCell<Option<UnorderedMap<u32, PathInfoPath>>>,
    elev: bool,
    calls: Cell<u32>,
}
impl Object for Pi {}
impl PathInfoInterface for Pi {
    fn get_path(
        &self,
        _p0: PathInfoPathType,
        _p1: u8,
        _p2: u8,
        _p3: u8,
        _p4: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        unreachable!("get_path")
    }
    fn get_path_by_key(&self, _p0: u32, _p1: Option<&mut f32>) -> Option<PathInfoPath> {
        unreachable!("get_path_by_key")
    }
    fn get_best_path(
        &self,
        _p0: PathInfoPathType,
        _p1: u8,
        _p2: u8,
        _p3: &Vector3,
        _p4: Option<&mut u32>,
        _p5: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        unreachable!("get_best_path")
    }
    fn get_paths_near_start_point(&self, _p0: PathInfoPathType, _p1: &Vector3, _p2: u8, _p3: u8, _p4: f32) -> Vec<u32> {
        unreachable!("get_paths_near_start_point")
    }
    fn get_paths_near_end_point(&self, _p0: PathInfoPathType, _p1: &Vector3, _p2: u8, _p3: u8, _p4: f32) -> Vec<u32> {
        unreachable!("get_paths_near_end_point")
    }
    fn get_random_path(
        &self,
        _p0: PathInfoPathType,
        _p1: u8,
        _p2: u8,
        _p3: &mut RandomSuper,
        _p4: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        unreachable!("get_random_path")
    }
    fn get_random_path_wildcard(
        &self,
        _p0: PathInfoPathType,
        _p1: u8,
        _p2: u8,
        _p3: &mut RandomSuper,
        _p4: Option<&mut u32>,
        _p5: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        unreachable!("get_random_path_wildcard")
    }
    fn get_path_length(&self, _p0: PathInfoPathType, _p1: u8, _p2: u8, _p3: u8) -> f32 {
        unreachable!("get_path_length")
    }
    fn get_path_length_by_key(&self, _p0: u32) -> f32 {
        unreachable!("get_path_length_by_key")
    }
    fn get_lane_count(&self, _p0: PathInfoPathType, _p1: u8, _p2: u8) -> i32 {
        unreachable!("get_lane_count")
    }
    fn is_intersection(&self, _p0: PathInfoPathType) -> bool {
        unreachable!("is_intersection")
    }
    fn get_paths_from_entry_edge(&self, _p0: PathInfoPathType, _p1: u8, _p2: &mut Vec<u32>) -> i32 {
        unreachable!("get_paths_from_entry_edge")
    }
    fn get_paths_to_exit_edge(&self, _p0: PathInfoPathType, _p1: u8, _p2: &mut Vec<u32>) -> i32 {
        unreachable!("get_paths_to_exit_edge")
    }
    fn use_elevation(&self) -> bool {
        self.calls.set(self.calls.get() + 1);
        self.elev
    }
    fn set_use_elevation_flag(&self, _p0: bool) {
        unreachable!("set_use_elevation_flag")
    }
    fn get_destination_point(&self, _p0: Option<&[Vector3]>, _p1: &Vector3, _p2: &mut Vector3, _p3: &mut i32) -> bool {
        unreachable!("get_destination_point")
    }
    fn snap_point_to_path(&self, _p0: &mut Vector3, _p1: Option<&[Vector3]>) -> i32 {
        unreachable!("snap_point_to_path")
    }
    fn snap_point_to_any_path(&self, _p0: &mut Vector3, _p1: PathInfoPathType, _p2: Option<&mut u32>) -> i32 {
        unreachable!("snap_point_to_any_path")
    }
    fn get_dispatch_destination(
        &self,
        _p0: PathInfoPathType,
        _p1: &Vector3,
        _p2: &mut Vector3,
        _p3: Option<&mut u32>,
    ) -> bool {
        unreachable!("get_dispatch_destination")
    }
    fn get_path_midpoint(&self, _p0: Option<&[Vector3]>, _p1: &mut Vector3) -> bool {
        unreachable!("get_path_midpoint")
    }
    fn get_random_path_point(&self, _p0: u32, _p1: &mut Vector3) -> bool {
        unreachable!("get_random_path_point")
    }
    fn clone_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        unreachable!("clone_path_info")
    }
    fn create_transformed_copy(
        &self,
        _p0: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> Option<Rc<dyn PathInfoInterface>> {
        unreachable!("create_transformed_copy")
    }
    fn remove_wrong_way_paths(&self, _p0: Option<&Rc<dyn NetworkOccupantInterface>>) {
        unreachable!("remove_wrong_way_paths")
    }
    fn initialize_network_connection_bitmap(&self, _p0: Option<&Rc<dyn NetworkOccupantInterface>>) {
        unreachable!("initialize_network_connection_bitmap")
    }
    fn offset_by(&self, _p0: f32, _p1: f32, _p2: f32) {
        unreachable!("offset_by")
    }
    fn offset_and_scissor(
        &self,
        _p0: f32,
        _p1: f32,
        _p2: f32,
        _p3: &GridRect<f32>,
    ) -> Option<Rc<dyn PathInfoInterface>> {
        unreachable!("offset_and_scissor")
    }
    fn get_path_map(&self) -> framework::libcxx::UnorderedMap<u32, PathInfoPath> {
        self.map.borrow_mut().take().expect("GetPathMap once")
    }
    fn copy_paths(&self, _p0: u8, _p1: PathInfoPathType, _p2: PathInfoPathType, _p3: bool) -> i32 {
        unreachable!("copy_paths")
    }
    fn make_tunnel_paths(
        &self,
        _p0: Option<&Rc<dyn NetworkOccupantInterface>>,
        _p1: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) {
        unreachable!("make_tunnel_paths")
    }
    fn get_stop_point_count(&self, _p0: PathInfoPathType, _p1: u8, _p2: u8, _p3: u8) -> i32 {
        unreachable!("get_stop_point_count")
    }
    fn get_stop_point_count_2(&self, _p0: u32) -> i32 {
        unreachable!("get_stop_point_count_2")
    }
    fn get_stop_point(&self, _p0: &mut Vector3, _p1: PathInfoPathType, _p2: u8, _p3: u8, _p4: u8) -> bool {
        unreachable!("get_stop_point")
    }
    fn get_stop_point_2(&self, _p0: &mut Vector3, _p1: u32) -> bool {
        unreachable!("get_stop_point_2")
    }
    fn get_center_lane(&self, _p0: PathInfoPathType, _p1: u8, _p2: u8) -> i32 {
        unreachable!("get_center_lane")
    }
    fn get_junction_keys(&self, _p0: PathInfoPathType, _p1: u8, _p2: &mut Vec<u32>) -> bool {
        unreachable!("get_junction_keys")
    }
    fn get_path_intersection(
        &self,
        _p0: u32,
        _p1: &Vector3,
        _p2: &Vector3,
        _p3: f32,
        _p4: &mut Vector3,
        _p5: &mut u32,
        _p6: &mut i32,
    ) -> bool {
        unreachable!("get_path_intersection")
    }
    fn verify_path_edges(&self, _p0: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unreachable!("verify_path_edges")
    }
}

struct Tile {
    occ: Rc<dyn NetworkOccupantInterface>,
    next: Option<Rc<dyn TrafficTileInfo>>,
}
impl TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Some(self.occ.clone())
    }
    fn automata(&self) -> Vec<Rc<TrafficAutomaton>> {
        unreachable!("automata")
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!("trip_edge_density")
    }
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        self.next.clone()
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!("occupancy_masks")
    }
}

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}
fn occ_with(key: u32, path: PathInfoPath, elev: bool, altitude: f32) -> (Rc<NetOcc>, Rc<Pi>) {
    let mut map = UnorderedMap::new();
    map.insert(key, path);
    let pi = Rc::new(Pi { map: RefCell::new(Some(map)), elev, calls: Cell::new(0) });
    let o = Rc::new(NetOcc {
        path_info: Some(pi.clone() as Rc<dyn PathInfoInterface>),
        altitude,
        path_info_calls: Cell::new(0),
        altitude_calls: Cell::new(0),
    });
    (o, pi)
}
fn vx(x: f32, y: f32, z: f32, color: [u8; 4]) -> PathInfoVertex {
    PathInfoVertex { x, y, z, color }
}

#[test]
fn update_draws_strips_arrows_bars_and_crosses() {
    set_bad_edge_col(0xff);
    let path = |pts: Vec<Vector3>, flags| PathInfoPath { points: pts, length: 0.0, flags };
    // Cell (0, 0): path A (type 1, starts on the tile edge 0xff) and the point B; cell (1, 0):
    // path C (flag 2, ends on 0xff), and an occupant without path info.
    let (oa, pa) =
        occ_with(0x0100_ff02, path(vec![v3(0.0, 0.0, 0.0), v3(10.0, 0.0, 0.0), v3(20.0, 0.0, 0.0)], 0), true, 0.0);
    let (ob, pb) = occ_with(0x1000_0000, path(vec![v3(5.0, 1.0, 7.0)], 0), false, 4.0);
    let (oc, _pc) =
        occ_with(0x0700_00ff, path(vec![v3(0.0, 2.0, 0.0), v3(0.0, 2.0, 0.0), v3(0.0, 2.0, 4.0)], 2), true, 0.0);
    let od =
        Rc::new(NetOcc { path_info: None, altitude: 0.0, path_info_calls: Cell::new(0), altitude_calls: Cell::new(0) });
    let tb: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: ob.clone(), next: None });
    let ta: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: oa.clone(), next: Some(tb) });
    let td: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: od.clone(), next: None });
    let tc: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: oc.clone(), next: Some(td) });
    let net = Net::new(GridRect { x1: 0, y1: 0, x2: 1, y2: 0 }, vec![ta, tc]);
    let city = Rc::new(City { net: RefCell::new(Some(net.clone() as Rc<dyn TrafficNetworkMapInterface>)) });
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));

    let view = PathInfoView::new();
    let mut rec = Rec::default();
    assert!(view.update_with(&mut rec));
    assert_eq!(bad_edge_col(), 0);
    assert_eq!(rec.log, ["reset", "rs"]);
    assert_eq!(net.lookups.get(), 2);
    assert_eq!(od.path_info_calls.get(), 1);
    let d: Vec<Vec<PathInfoVertex>> = rec
        .draws
        .iter()
        .map(|(p, f, v)| {
            assert_eq!((*p, *f), (5, 1));
            v.clone()
        })
        .collect();
    assert_eq!(d.len(), 3 + 2 + 3);
    // A: the strip (type 1 -> (0x80, 0xff, 0x80), alpha 200, heights + 0.5).
    let ca = [0x80, 0xff, 0x80, 200];
    assert_eq!(d[0], vec![vx(0.0, 0.5, 0.0, ca), vx(10.0, 0.5, 0.0, ca), vx(20.0, 0.5, 0.0, ca)]);
    assert_eq!(pa.calls.get(), 3);
    // The arrowhead at (20, 0, 0) back along x: 3 * 0.70710677 sideways.
    let k = -0.707_106_77 * 3.0;
    assert_eq!(
        d[1],
        vec![
            vx(k + 20.0, 0.5, ((0.0 - -0.707_106_77f32) + 0.0) * 3.0, ca),
            vx(20.0, 0.5, 0.0, ca),
            vx(k + 20.0, 0.5, k, ca)
        ]
    );
    // The start bar across (0, 0, 0): red, the points' own height, the strip's alpha.
    let red = [0xff, 0, 0, 200];
    assert_eq!(d[2], vec![vx(0.0, 0.0, -3.0, red), vx(0.0, 0.0, 3.0, red)]);
    // B: the cross at (5, 1, 7) with GetAltitude 4 (+0.5).
    let cr = [0xff, 0, 0, 0xff];
    assert_eq!(d[3], vec![vx(3.0, 4.5, 7.0, cr), vx(7.0, 4.5, 7.0, cr)]);
    assert_eq!(d[4], vec![vx(5.0, 4.5, 5.0, cr), vx(5.0, 4.5, 9.0, cr)]);
    assert_eq!(ob.altitude_calls.get(), 4);
    assert_eq!(pb.calls.get(), 4);
    // C: flag 2 -> (0xff, bad, bad) with bad = 0 after 0xff; the last segment is used.
    let cc = [0xff, 0, 0, 200];
    assert_eq!(d[5], vec![vx(0.0, 2.5, 0.0, cc), vx(0.0, 2.5, 0.0, cc), vx(0.0, 2.5, 4.0, cc)]);
    assert_eq!(d[6][1], vx(0.0, 2.5, 4.0, cc));
    // The end bar across (0, 2, 4) along z: ox = 3, oz = 0.
    assert_eq!(d[7], vec![vx(3.0, 2.0, 4.0, red), vx(-3.0, 2.0, 4.0, red)]);

    // The network filter: no path has byte 2 = 5, so nothing is drawn.
    let (oe, _pe) = occ_with(0x0100_0002, path(vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0)], 0), true, 0.0);
    let te: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: oe.clone(), next: None });
    net.tiles.borrow_mut().push_back(te);
    view.network_filter.set(5);
    let mut rec = Rec::default();
    assert!(view.update_with(&mut rec));
    assert!(rec.draws.is_empty());
    assert_eq!(bad_edge_col(), 5);

    // Without a traffic network: true, nothing else.
    *city.net.borrow_mut() = None;
    let mut rec = Rec::default();
    assert!(view.update_with(&mut rec));
    assert!(rec.log.is_empty());
}

/// The arrowhead searches back past zero-length segments (< 0.001) for its direction; a
/// one-point path draws only its strip.
#[test]
fn update_arrow_skips_short_segments() {
    let path = |pts: Vec<Vector3>| PathInfoPath { points: pts, length: 0.0, flags: 0 };
    let (oa, _pa) =
        occ_with(0x0300_0102, path(vec![v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 4.0), v3(0.0, 0.0, 4.0005)]), true, 0.0);
    let (ob, _pb) = occ_with(0x0300_0102, path(vec![v3(1.0, 1.0, 1.0)]), true, 0.0);
    let tb: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: ob.clone(), next: None });
    let ta: Rc<dyn TrafficTileInfo> = Rc::new(Tile { occ: oa.clone(), next: Some(tb) });
    let net = Net::new(GridRect { x1: 3, y1: 3, x2: 3, y2: 3 }, vec![ta]);
    let city = Rc::new(City { net: RefCell::new(Some(net as Rc<dyn TrafficNetworkMapInterface>)) });
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    let view = PathInfoView::new();
    let mut rec = Rec::default();
    view.update_with(&mut rec);
    assert_eq!(rec.draws.len(), 3);
    let arrow = &rec.draws[1].2;
    let last = v3(0.0, 0.0, 4.0005);
    let (dx, dy, dz) = (0.0f32 - last.x, 0.0f32 - last.y, 0.0f32 - last.z);
    let len = ((dx * dx) + (dy * dy) + (dz * dz)).sqrt();
    let inv = 1.0 / len;
    let bz = (dz * inv) * 0.707_106_77;
    let t = bz + ((dx * inv) * 0.707_106_77 + (dy * inv) * 0.0);
    assert_eq!(
        (arrow[0].x, arrow[0].z),
        ((t * 3.0) + last.x, (((dy * inv) * 0.0 - (dx * inv) * 0.707_106_77) + bz) * 3.0 + last.z)
    );
    assert_eq!((arrow[1].x, arrow[1].z), (last.x, last.z));
    assert_eq!(rec.draws[2].2.len(), 1);
}

/// The colors of the line strip by path type (key >> 24).
#[test]
fn path_colors() {
    assert_eq!(path_color(0x0100_0000), [0x80, 0xff, 0x80]);
    assert_eq!(path_color(0x0200_0000), [0x00, 0x00, 0xff]);
    assert_eq!(path_color(0x0600_0000), [0xff, 0x00, 0xff]);
    assert_eq!(path_color(0x0700_0000), [0xff, 0x00, 0xff]);
    assert_eq!(path_color(0x0400_0000), [0xff, 0xff, 0x00]);
    assert_eq!(path_color(0x0300_0000), [0xff, 0x80, 0x80]);
    assert_eq!(path_color(0x0000_0000), [0xff, 0x80, 0x80]);
}
