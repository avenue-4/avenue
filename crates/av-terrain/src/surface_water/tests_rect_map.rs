//! Rectangular maps: a giant city may be wider than tall (640 x 384 cells) or taller than wide
//! (384 x 640). Every water helper that walks the vertex grid must stay inside it and cover all of
//! it, and on a square map it must walk exactly what it always walked.
use super::*;
use crate::terrain::TVertex;
use std::collections::BTreeSet;

/// A city of the given cell counts. Every cell is out of bounds, so a flat edge vertex is never
/// navigable and asks the neighbours simulator to delete the connection beyond it.
struct StubCity {
    cells: (i32, i32),
}
impl Object for StubCity {}
impl av_iface::FakeCityInterface for StubCity {
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
    fn cell_count_x(&self) -> i32 {
        self.cells.0
    }
    fn cell_count_z(&self) -> i32 {
        self.cells.1
    }
    fn get_established(&self) -> bool {
        false
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
    fn cell_is_in_bounds(&self, _x: i32, _z: i32) -> bool {
        false
    }
}

/// Records the cells beyond the map edge whose water connection was deleted or created.
#[derive(Default)]
struct Neighbors {
    deleted: RefCell<Vec<(i32, i32)>>,
    created: RefCell<Vec<(i32, i32)>>,
}
impl Object for Neighbors {}
impl av_iface::FakeNeighborsSimulatorInterface for Neighbors {
    fn delete_connection(&self, _t: NeighborsSimulator_ConnectionType, x: i32, z: i32) {
        self.deleted.borrow_mut().push((x, z));
    }
    fn has_connection(&self, _t: NeighborsSimulator_ConnectionType, _x: i32, _z: i32) -> bool {
        false
    }
    fn create_connection(&self, _t: NeighborsSimulator_ConnectionType, x: i32, z: i32, _dirty: bool) -> bool {
        self.created.borrow_mut().push((x, z));
        false
    }
}

/// A flat terrain of `ccx` x `ccz` cells at altitude 10, sea level 0: dry ground everywhere.
fn flat_terrain(ccx: i32, ccz: i32) -> Rc<Terrain> {
    let (vx, vz) = (ccx + 1, ccz + 1);
    let n = vx * vz;
    let t = Terrain::new_rc();
    t.cell_count_x.set(ccx);
    t.cell_count_z.set(ccz);
    t.vert_count_x.set(vx.cast_unsigned());
    t.vert_count_z.set(vz.cast_unsigned());
    t.vertex_count.set(n.cast_unsigned());
    t.sea_level.set(0.0);
    t.neighbor_offsets.set([-1, !vx, -vx, 1 - vx, 1, vx + 1, vx, vx - 1]);
    *t.vertices.borrow_mut() = vec![TVertex { altitude: 10.0, ..Default::default() }; n.cast_unsigned() as usize];
    t
}

/// Surface water initialised on a `ccx` x `ccz` terrain, with the city and the neighbours
/// simulator published. The caller clears the published services with [`unpublish`].
fn water_on(ccx: i32, ccz: i32) -> (Rc<SurfaceWater>, Rc<Terrain>, Rc<Neighbors>) {
    let ter = flat_terrain(ccx, ccz);
    let ns = Rc::new(Neighbors::default());
    ctx().set_city(Some(Rc::new(StubCity { cells: (ccx, ccz) }) as Rc<dyn CityInterface>));
    ctx().set_terrain(Some(ter.clone() as Rc<dyn TerrainInterface>));
    ctx().set_neighbors_sim(Some(ns.clone() as Rc<dyn NeighborsSimulatorInterface>));
    let sw = SurfaceWater::new();
    assert!(SurfaceWaterInterface::init(&*sw));
    (sw, ter, ns)
}

fn unpublish() {
    ctx().set_neighbors_sim(None);
    ctx().set_terrain(None);
    ctx().set_city(None);
}

/// Floods every vertex with flat water (positive depth, zero velocity).
fn flood_everything(sw: &SurfaceWater) {
    for e in sw.water.borrow_mut().iter_mut() {
        e.depth = 1.0;
    }
}

/// The out-of-map cells `update_neighbor_connections` visits on each edge, when every vertex holds
/// flat water: (top: x of z = -1, right: z of x = ccx, bottom: x of z = ccz, left: z of x = -1).
fn edge_cells(ns: &Neighbors, ccx: i32, ccz: i32) -> [BTreeSet<i32>; 4] {
    let mut edges: [BTreeSet<i32>; 4] = Default::default();
    for &(x, z) in ns.deleted.borrow().iter() {
        match (x, z) {
            (_, -1) => edges[0].insert(x),
            (x, _) if x == ccx => edges[1].insert(z),
            (_, z) if z == ccz => edges[2].insert(x),
            (-1, _) => edges[3].insert(z),
            _ => panic!("({x}, {z}) is not beyond an edge of a {ccx} x {ccz} map"),
        };
    }
    edges
}

/// Behaviour: on a map wider than tall, taller than wide, or square, the edge walk of
/// `update_neighbor_connections` stays inside the vertex grid and reaches the far corner of every
/// edge: the rows visit cells 1..CellCountX-1, the columns cells 1..CellCountZ-1.
/// Why: the original game only has square maps, where a row and a column hold the same number of
/// vertices, so it walks both with the vertex stride. A rectangular giant city needs the column to
/// use the vertex row count: with the stride, a 640 x 384 map indexes past the water list (a
/// panic) and a 384 x 640 map never checks the lower 256 cells of its left and right edges.
#[test]
fn neighbor_connections_walk_every_edge_of_a_rectangular_map() {
    for (ccx, ccz) in [(640, 384), (384, 640), (64, 64), (128, 128)] {
        let (sw, _ter, ns) = water_on(ccx, ccz);
        flood_everything(&sw);
        sw.update_neighbor_connections();
        let edges = edge_cells(&ns, ccx, ccz);
        let rows: BTreeSet<i32> = (1..ccx).collect();
        let cols: BTreeSet<i32> = (1..ccz).collect();
        assert_eq!(edges[0], rows, "{ccx} x {ccz}: top edge");
        assert_eq!(edges[1], cols, "{ccx} x {ccz}: right edge");
        assert_eq!(edges[2], rows, "{ccx} x {ccz}: bottom edge");
        assert_eq!(edges[3], cols, "{ccx} x {ccz}: left edge");
        // A flat run with no connection gets one every 64 steps, each beyond its own edge.
        assert!(!ns.created.borrow().is_empty(), "{ccx} x {ccz}: no water connection created");
        unpublish();
    }
}

/// Behaviour: on dry ground the edge walk touches no connection, and still does not leave the
/// vertex grid of a rectangular map.
/// Why: the vertex flatness test reads the water list at every edge vertex, wet or dry.
#[test]
fn neighbor_connections_on_dry_rectangular_ground_stay_inside_the_grid() {
    for (ccx, ccz) in [(640, 384), (384, 640)] {
        let (sw, _ter, ns) = water_on(ccx, ccz);
        sw.update_neighbor_connections();
        assert!(ns.deleted.borrow().is_empty());
        assert!(ns.created.borrow().is_empty());
        unpublish();
    }
}

/// Behaviour: on a rectangular map, initialisation sizes the water list to every vertex, resets all
/// of them to sea level, the flood map covers the whole vertex grid, two flood steps run over it,
/// and the cell depth reads the far corner cell.
/// Why: these all index the water list as z * (CellCountX + 1) + x over (CellCountX + 1) x
/// (CellCountZ + 1) vertices, which must hold for both orientations.
#[test]
fn water_helpers_cover_the_whole_rectangular_vertex_grid() {
    for (ccx, ccz) in [(640, 384), (384, 640)] {
        let (sw, ter, _ns) = water_on(ccx, ccz);
        let n = ((ccx + 1) * (ccz + 1)).cast_unsigned() as usize;
        assert_eq!(sw.water.borrow().len(), n);
        // Sea level 0 under ground at 10: every vertex, the far corner included, is 10 dry.
        assert!(sw.water.borrow().iter().all(|e| e.depth == -10.0));
        let r = sw.flood_cell_map.borrow().as_ref().unwrap().rect;
        assert_eq!((r.x1, r.y1, r.x2, r.y2), (0, 0, ccx, ccz));
        sw.update_flood_waters();
        sw.update_flood_waters();
        assert_eq!(sw.flood_cell_values.borrow().len(), (ccx * ccz).cast_unsigned() as usize);
        let far = ter.get_vert_index(ccx, ccz).cast_unsigned() as usize;
        sw.water.borrow_mut()[far].depth = 7.0;
        for i in [far - 1, far - (ccx + 1).cast_unsigned() as usize, far - (ccx + 2).cast_unsigned() as usize] {
            sw.water.borrow_mut()[i].depth = 7.0;
        }
        assert_eq!(SurfaceWaterInterface::get_water_depth_for_cell(&*sw, ccx - 1, ccz - 1), 7.0);
        unpublish();
    }
}
