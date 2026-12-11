//! Tests bridge-cable plotting: the grid cuts, the piece lookup by the stretch midpoint, the sag scale and its clamp, and the early return. Expected values are worked out by hand from the formulas.
use super::*;

fn row(cells: &[(u32, u32)]) -> Vec<BridgePiece> {
    cells.iter().map(|&(x, z)| BridgePiece { x, z, ..Default::default() }).collect()
}
fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

#[test]
fn ends_too_close_do_nothing() {
    let mut p = row(&[(5, 10), (6, 10)]);
    NetworkTool::plot_bridge_cable(&mut p, 2, 1, &v(3.0, 0.0, 8.0), &v(3.005, 50.0, 8.001), 7, 0.5);
    assert!(p.iter().all(|q| q.cables.is_empty()));
}

#[test]
fn cuts_at_grid_lines_and_assigns_by_midpoint() {
    // Bridge along +x from cell (5, 10): frame origin (80, 160), world = (80 + x, 160 + z).
    let mut p = row(&[(5, 10), (6, 10), (7, 10)]);
    NetworkTool::plot_bridge_cable(&mut p, 3, 1, &v(0.0, 10.0, 8.0), &v(40.0, 20.0, 8.0), 0x55, 1.0);
    // Cuts at x = 80, 96, 112 (t 0, 0.4, 0.8) plus 0 and 1: four stretches, the first empty.
    let sag = (1700f32).sqrt() / 40.0;
    let c = |s: [f32; 3], e: [f32; 3]| BridgeCablePiece { start: s, end: e, sag, flags: 0x55 };
    assert_eq!(
        p[0].cables,
        vec![c([80.0, 10.0, 168.0], [80.0, 10.0, 168.0]), c([80.0, 10.0, 168.0], [96.0, 14.0, 168.0])]
    );
    assert_eq!(p[1].cables, vec![c([96.0, 14.0, 168.0], [112.0, 18.0, 168.0])]);
    assert_eq!(p[2].cables, vec![c([112.0, 18.0, 168.0], [120.0, 20.0, 168.0])]);
}

#[test]
fn stretch_without_piece_is_dropped_and_sag_clamps() {
    // Only rows * cols = 2 pieces are searched: the stretch over cell 7 finds none.
    let mut p = row(&[(5, 10), (6, 10), (7, 10)]);
    NetworkTool::plot_bridge_cable(&mut p, 2, 1, &v(0.0, 0.0, 8.0), &v(40.0, 200.0, 8.0), 1, 0.25);
    assert_eq!(p[0].cables.len(), 2);
    assert_eq!(p[1].cables.len(), 1);
    assert!(p[2].cables.is_empty());
    // len3d / len2d = sqrt(40000 + 1600) / 40 > 4: the scale is 4.
    assert!(p[0].cables.iter().chain(p[1].cables.iter()).all(|c| c.sag == 1.0));
}

#[test]
fn negative_direction_moves_the_frame_origin() {
    // Bridge along -z from cell (4, 9) to (4, 8): dz = -1, so only z starts +16.
    let mut p = row(&[(4, 9), (4, 8)]);
    NetworkTool::plot_bridge_cable(&mut p, 2, 1, &v(0.0, 0.0, 8.0), &v(20.0, 0.0, 8.0), 0, 0.0);
    // world x = 64 + x * 0 - z * -1 = 72; world z = (160 + x * -1) + z * 0 = 160 - x.
    // Cut at the z line 144 (t = 0.8). The empty stretch at z = 160 has its midpoint in cell
    // z 10 (exact: no rounding down), which no piece holds: dropped.
    assert_eq!(
        p[0].cables.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![([72.0, 0.0, 160.0], [72.0, 0.0, 144.0])]
    );
    assert_eq!(
        p[1].cables.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![([72.0, 0.0, 144.0], [72.0, 0.0, 140.0])]
    );
}
