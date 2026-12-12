//! The projection tests' city: 40 x 40 cells (cell shift 8, so pages are `tx << 4 | tz` and the map spans pages
//! 0..=2 on each axis), a two-way car road along row [`ROW`] from x = 2 to x = 37 crossing the tile boundaries at
//! x = 15/16 and 31/32, a transit switch on the road, and a tunnel mouth on it. Its mirror comes from the real gather
//! and its world is the worker's `SnapshotWorld`, so costs are the search's.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::types::ResponseCurve_ResponseCurveData;
use av_iface::{CityInterface, DepartmentBudgetInterface, Percentage};
use av_testkit::FakeCity;
use av_testkit::api::FakeDepartmentBudgetInterface;
use framework::object::Object;

use super::super::gather::{GatherACursor, PendingBatch, gather_a_slice};
use super::super::snapshot::SnapshotWorld;
use super::super::{CONGESTION_TO_INVERSE_SPEED_CURVE, NetworkInfo, TrafficSimulator, TransitSwitch, TunnelInfo};
use super::journal::Marks;
use crate::aura_simulator::tests_support::{grid, put};
use crate::thread_state::THREAD_STATE;

/// Cells per side.
pub(super) const SIDE: i32 = 40;
/// The road's row and its first and last cell.
pub(super) const ROW: i32 = 20;
pub(super) const ROAD: (i32, i32) = (2, 37);
/// The transit switch's cell and id.
pub(super) const SWITCH: (i32, i32) = (24, ROW);
pub(super) const SWITCH_ID: u32 = 3;
/// The tunnel mouth's cell and the cell of its other end.
pub(super) const TUNNEL: (i32, i32) = (5, ROW);
pub(super) const TUNNEL_OTHER: (i32, i32) = (34, ROW);
/// The car travel type, on transit network 1.
pub(super) const CAR: usize = 1;
/// Car mask of a two-way east-west road cell: from -x to +x (bit 2 + 0 * 4) and from +x to -x (bit 0 + 2 * 4).
pub(super) const EAST_WEST: u16 = 1 << 2 | 1 << 8;

/// The mass transit department, with a funding percentage the test sets.
pub(super) struct Budget(pub Cell<f32>);
impl Object for Budget {}
impl FakeDepartmentBudgetInterface for Budget {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.0.get())
    }
}

/// A curve point.
pub(super) fn point(x: f32, y: f32) -> ResponseCurve_ResponseCurveData {
    ResponseCurve_ResponseCurveData { x, y, ..Default::default() }
}

/// The page of cell (x, z) in a cell-shift-8 city.
pub(super) fn page(x: i32, z: i32) -> u32 {
    ((x >> 4) << 4 | (z >> 4)).cast_unsigned()
}

/// The cell key of (x, z).
pub(super) fn key(x: i32, z: i32) -> u32 {
    (x << 8 | z).cast_unsigned()
}

/// Puts a car road record on (x, z) with `mask`.
pub(super) fn road_cell(sim: &TrafficSimulator, x: i32, z: i32, mask: u16) {
    sim.rec_mut(sim.cell_idx(x, z), |r| r.connection_masks[CAR] = mask);
    let info = NetworkInfo { transit_network: 1, connection_count: 2, capacity_inverse: 1.0, ..NetworkInfo::default() };
    sim.network_info_grid.borrow_mut()[x as usize][z as usize] = Some(Rc::new(std::cell::RefCell::new(info)));
}

/// The city, with its projection journal attached.
pub(super) fn city() -> (Rc<TrafficSimulator>, Rc<Budget>) {
    let sim = TrafficSimulator::new();
    let last = SIDE - 1;
    sim.put_cell_count_x(SIDE);
    sim.put_cell_count_z(SIDE);
    sim.max_cell_x_2f0.set(last);
    sim.max_cell_z_2f4.set(last);
    sim.put_max_cell_x(last);
    sim.put_max_cell_z(last);
    sim.alloc_cell_records();
    let side = SIDE as usize;
    *sim.network_info_grid.borrow_mut() = vec![vec![None; side]; side];
    let keys = grid::<u32>(1, SIDE, 0);
    put(&keys, SWITCH.0 as usize, SWITCH.1 as usize, SWITCH_ID);
    *sim.transit_switch_key_grid.borrow_mut() = Some(keys);
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(SIDE as f32 * 16.0, SIDE as f32 * 16.0).rc();
    *sim.city.borrow_mut() = Some(city);
    let budget = Rc::new(Budget(Cell::new(0.5)));
    *sim.mass_transit_budget.borrow_mut() = Some(budget.clone() as Rc<dyn DepartmentBudgetInterface>);
    sim.entry_cost_curve.borrow_mut().data = vec![point(0.0, 2.0)];
    sim.put_transit_switch_entry_cost_value(2.0);
    for x in ROAD.0..=ROAD.1 {
        road_cell(&sim, x, ROW, EAST_WEST);
    }
    let switch = TransitSwitch {
        traffic_load_bits: 1.0f32.to_bits(),
        capacity: 10.0,
        entry_cost_factor: 1.5,
        ..TransitSwitch::default()
    };
    sim.transit_switches.borrow_mut().insert(SWITCH_ID, switch);
    let tunnel = TunnelInfo {
        other_x: TUNNEL_OTHER.0 as u16,
        other_z: TUNNEL_OTHER.1 as u16,
        travel_type_mask: 1 << CAR,
        ..TunnelInfo::default()
    };
    sim.tunnels.borrow_mut().insert(key(TUNNEL.0, TUNNEL.1), tunnel);
    THREAD_STATE.with(|tls| {
        tls.inverse_maximum_speed.borrow_mut()[CAR] = [0.25; 13];
        tls.travel_type_affected_by_traffic.borrow_mut()[CAR] = true;
    });
    // A rising congestion curve over a uniform traffic of 4, so a cell's cost follows its capacity.
    CONGESTION_TO_INVERSE_SPEED_CURVE.with(|curve| {
        curve.borrow_mut().data = vec![point(0.0, 1.0), point(10.0, 3.0)];
    });
    *sim.traffic_grids.borrow_mut() = (0..6).map(|_| grid::<f32>(1, SIDE, 4.0)).collect();
    sim.inverse_max_speed_by_network.borrow_mut()[0] = 0.5;
    sim.projection_journal.borrow_mut().attach();
    (sim, budget)
}

/// A pass's start as the simulator is now: the real gather run to the end, giving the worker's world and the marks
/// the gather drained from the journal.
pub(super) fn gather(sim: &TrafficSimulator) -> (SnapshotWorld, Marks) {
    let mut cursor = GatherACursor::default();
    let mut pending = PendingBatch::default();
    loop {
        if let Some(batch) = gather_a_slice(sim, &mut cursor, &mut pending, &mut || false) {
            return (SnapshotWorld::new(batch), std::mem::take(&mut pending.marks));
        }
    }
}
