//! Hill shadows on a city that is not square.
use super::*;

/// The vertices in shadow (their shadow height above the ground) after sweeping a `vx` by `vz` terrain at
/// `rotation`, as (x, z) of the terrain, for a sun along the grid's rows.
fn shadowed(rotation: i32, vx: usize, vz: usize, spike: (usize, usize)) -> Vec<(usize, usize)> {
    let (fx, fz) = (vx.trunc::<u32>().to_f32_lossy(), vz.trunc::<u32>().to_f32_lossy());
    let layout = hill_layout(rotation, fx, fz).expect("rotation");
    let mut dense = vec![0.0f32; vx * vz];
    dense[spike.1 * vx + spike.0] = 100.0;
    let mut heights = vec![0.0f32; vx * vz];
    scatter_hill_heights(&dense, fx, fz, layout, &mut heights);
    let mut shadow = vec![0.0f32; vx * vz];
    let sun = Vector3 { x: 1.0, y: -1.0, z: 0.0 };
    assert!(sweep_hill_shadows_in_layout(sun, 16.0, fx, fz, layout, &heights, &mut shadow, &mut Vec::new()).is_some());
    // Each terrain vertex's place in the grid, as the layout puts it.
    let place = |x: usize, z: usize| {
        let (sx, sz, off) = (i64::from(layout.0.cast_signed()), i64::from(layout.1.cast_signed()), i64::from(layout.2));
        (off + z.trunc::<i64>() * sz + x.trunc::<i64>() * sx).wrap::<usize>()
    };
    let mut out = Vec::new();
    for z in 0..vz {
        for x in 0..vx {
            let i = place(x, z);
            if shadow[i] > heights[i] {
                out.push((x, z));
            }
        }
    }
    out
}

/// A spike's shadow runs straight down the grid's rows, so on a terrain 6 vertices by 4 every shadowed vertex lies
/// on the spike's own line, at every rotation. At rotations 1 and 3 the grid's rows run along z, each as long as the
/// terrain is wide; sweeping them as rows along x mixed the rows and scattered the shadow across the terrain.
#[test]
fn hill_shadows_follow_the_spike_at_every_rotation_of_a_rectangular_city() {
    let (vx, vz) = (6, 4);
    for rotation in 0..4 {
        let along_x = rotation % 2 == 0;
        let spike = (2, 1);
        let got = shadowed(rotation, vx, vz, spike);
        assert!(!got.is_empty(), "rotation {rotation}: no shadow");
        for &(x, z) in &got {
            if along_x {
                assert_eq!(z, spike.1, "rotation {rotation}: ({x}, {z}) is off the spike's line");
            } else {
                assert_eq!(x, spike.0, "rotation {rotation}: ({x}, {z}) is off the spike's line");
            }
        }
    }
}
