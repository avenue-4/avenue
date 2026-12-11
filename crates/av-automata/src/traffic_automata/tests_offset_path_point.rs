use super::*;

/// Uses the constants 1e-5, 0.3 and 0.1 for `SnapToPath`'s heading and `ReturnToDefaultSpeed`'s time.
/// A single-point path keeps the raw orientation and goes straight to `MoveTo`.
#[test]
fn t_automata_05_snap_heading_constants() {
    let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
    let o = v(3.0, 0.0, 4.0);
    let one = snap_heading(&[v(1.0, 1.0, 1.0)], o);
    assert_eq!((one.x, one.y, one.z), (3.0, 0.0, 4.0));
    let h = snap_heading(&[v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.000001), v(0.0, 0.0, 0.0000015)], o);
    assert_eq!((h.x, h.y, h.z), (0.6, 0.0, 0.8));
    let h = snap_heading(&[v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.000001), v(0.0, 2.0, 0.0)], o);
    assert_eq!((h.x, h.y, h.z), (0.0, 1.0, 0.0));
    assert_eq!(K_EPS_1E5, 1e-5);
    assert_eq!(K_EPS_1E4, 1e-4);
    assert_eq!(K_SQRT2, 2f32.sqrt());
}
