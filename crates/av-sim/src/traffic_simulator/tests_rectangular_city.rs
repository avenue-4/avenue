//! A rectangular city (a `large_city` block such as 640x384, or its transpose 384x640). The original game only has
//! square cities, so one side served for both axes; these tests pin that the neighbour edges, the intersection
//! search and the traffic map's tracts each keep X and Z apart.
use super::*;
use ::av_lib::property::PropertyHolder;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use ::av_networks::fakes::{FakeDemandInterface, FakeDemandSimulatorInterface, FakeNeighborsSimulatorInterface, Val};

/// The two orientations of the giant city the end-to-end test converts: wide and tall.
const SIZES: [(i32, i32); 2] = [(640, 384), (384, 640)];

/// Cell counts for sizing a grid of one cell per tract.
struct Cells(i32, i32);
impl SimGridCity for Cells {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.1
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A traffic simulator for a city of `x` by `z` cells, with the bounds and the neighbour edges init gives it: the
/// west and east edges (0 and 2) hold one entry per Z cell, the north and south edges (1 and 3) one per X cell.
fn sim_of(x: i32, z: i32) -> Rc<TrafficSimulator> {
    let s = TrafficSimulator::new();
    s.put_cell_count_x(x);
    s.put_cell_count_z(z);
    s.put_min_cell_x(0);
    s.put_min_cell_z(0);
    s.put_max_cell_x(x - 1);
    s.put_max_cell_z(z - 1);
    s.max_cell_x_2f0.set(x - 1);
    s.max_cell_z_2f4.set(z - 1);
    for (v, n) in s.neighbor_edges.iter().zip([z, x, z, x]) {
        *v.borrow_mut() = vec![NeighborEdgeEntry::default(); n.wrap::<usize>()];
    }
    s
}

/// Behaviour: the neighbour capacity pass scans every edge of a rectangular city without leaving it.
/// Why: the west and east edges hold one entry per Z cell; scanning them up to the last X cell indexed past the end
/// of a wide city's edges and stopped short on a tall one.
#[test]
fn the_capacity_pass_stays_on_each_edge() {
    let d = FakeDemandInterface::new("d");
    d.ret("QueryDemandValue", 100.0f32);
    let ds = FakeDemandSimulatorInterface::new("ds");
    ds.ret("GetDemand", Val::obj(d as Rc<dyn DemandInterface>));
    let ns = FakeNeighborsSimulatorInterface::new("ns");
    ns.on("GetConnectedCities", |_| {});
    ctx().set_demand_sim(Some(ds));
    ctx().set_neighbors_sim(Some(ns));
    for (x, z) in SIZES {
        let s = sim_of(x, z);
        *s.common_pool_holder.borrow_mut() = Some(PropertyHolder::new().into_rc());
        s.recalculate_neighbor_connection_capacities();
    }
}

/// Behaviour: a pool keyed on the west edge near the south end, and one on the north edge near the east end, both
/// survive the clean-up of unused pools. Why: the clean-up collects each edge's keys over that edge's own length;
/// with the X length for every edge, a tall city lost the pools of its lower west and east edges.
#[test]
fn pools_along_the_long_edges_are_kept() {
    for (x, z) in SIZES {
        let s = sim_of(x, z);
        s.neighbor_edges[0].borrow_mut()[(z - 2).wrap::<usize>()].pool_key = 7;
        s.neighbor_edges[1].borrow_mut()[(x - 2).wrap::<usize>()].pool_key = 9;
        for key in [7, 9] {
            s.neighbor_pool_holders.borrow_mut().insert(key, PropertyHolder::new().into_rc());
        }
        s.remove_unused_pools();
        let kept: Vec<u16> = s.neighbor_pool_holders.borrow().keys().copied().collect();
        assert_eq!(kept, [7, 9], "{x}x{z}");
    }
}

/// Behaviour: the intersection search from a road on the last row of a wide city does not follow a link off the
/// south edge. Why: the neighbour is inside the map only while its Z is below the Z count; bounding Z by the X count
/// stepped onto row 384 of a 384-row city and read past its grids.
#[test]
fn the_intersection_search_stops_at_the_south_edge() {
    let (x, z) = SIZES[0];
    let s = sim_of(x, z);
    s.alloc_cell_records();
    let (cx, cz) = (10, z - 1);
    let mut grid: Vec<Vec<Option<NetworkInfoRef>>> = vec![vec![None; z.wrap::<usize>()]; x.wrap::<usize>()];
    let road = NetworkInfo { transit_network: 1, connection_count: 2, ..NetworkInfo::default() };
    grid[cx.wrap::<usize>()][cz.wrap::<usize>()] = Some(Rc::new(RefCell::new(road)));
    *s.network_info_grid.borrow_mut() = grid;
    // The road's record links it across the south edge (edge 3, one cell down in Z).
    s.rec_mut(s.cell_idx(cx, cz), |r| r.connection_masks[1] = 1 << 3);
    let keys = SimGrid::<u32>::new();
    keys.set_tract_size_on(1, &Cells(x, z));
    *s.transit_switch_key_grid.borrow_mut() = Some(keys);
    s.update_intersection_data(cx, cz, cx, cz);
}

/// Behaviour: a cell on the south border of its tract marks the tract below only when that tract is inside the map,
/// judged by the Z tract count; the east border likewise by the X tract count. Why: the traffic map of a wide city has
/// fewer tracts down than across, so bounding both by the X count marked tract row 96 of a 96-row grid, and a tall
/// city never marked the tracts below row 96.
#[test]
fn border_cells_mark_the_next_tract_inside_the_map() {
    // Tract counts of a 640x384 city and of its transpose, four cells per tract.
    let (wide, tall) = ((159, 95), (95, 159));
    // (west, north, south, east) for the cell in the south-east corner of tract (5, 95).
    assert_eq!(border_tracts(23, 383, wide.0, wide.1), (false, false, false, true));
    assert_eq!(border_tracts(23, 383, tall.0, tall.1), (false, false, true, true));
    // The last tract across of a wide city has no tract to its east; the first row has none to its north.
    assert_eq!(border_tracts(639, 0, wide.0, wide.1), (false, false, false, false));
    assert_eq!(border_tracts(380, 4, wide.0, wide.1), (true, true, false, false));
}
