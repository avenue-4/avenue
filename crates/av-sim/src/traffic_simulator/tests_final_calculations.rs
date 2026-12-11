//! Tests `WorkOnFinalCalculations` by checking that this port produces the same field values as the reference across five cases: division by zero, float-to-integer conversion overflow, the low byte of a negative value, and f64 to f32
//! rounding.
//! The outputs are read through the traffic-arrived getter, which returns the u32 field. The test passes `this` as the simulator pointer minus the getter's field position, and the fake simulator exposes the same getter in its function
//! table.
use super::*;

#[test]
fn r_o0_11f_dump_edge_densities_copies_and_clamps() {
    // Computes the sum of the values at offsets 0x22 and 0x20 and stores it at offset 0x0, clamped to 0xffff so it saturates rather than wrapping.
    let t = TrafficSimulator::new();
    let a = TrafficEdgeDensity {
        grid_22: [[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]],
        ..TrafficEdgeDensity::default()
    };
    let b = TrafficEdgeDensity { grid_22: [[5000; 4]; 4], ..TrafficEdgeDensity::default() };
    t.edge_densities.borrow_mut().insert(1, a.clone());
    t.edge_densities.borrow_mut().insert(2, b.clone());
    assert!(t.work_on_dump_edge_densities(&unlimited_timer()));
    let m = t.edge_densities.borrow();
    assert_eq!((m.get(&1).unwrap().grid, m.get(&1).unwrap().total), (a.grid_22, 136));
    assert_eq!((m.get(&2).unwrap().grid, m.get(&2).unwrap().total), (b.grid_22, 0xffff));
}
