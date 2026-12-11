//! Frustum culling of the city's spatial tiles: the per-frame test of every tile's bounding box
//! against the draw frustum that decides what the renderer submits, through the view utilities the
//! renderer asks.

use std::hint::black_box;

use av_render::free_camera::{FreeCameraPose, FreeCameraState, FreeFrustum};
use av_render::view_utilities::ViewUtilities;

use super::Lcg;
use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};

/// The city side in metres, and the tile side: 64 x 64 tiles.
const CITY_SIZE: f32 = 4096.0;
const TILE: f32 = 64.0;
const TILES_PER_SIDE: usize = 64;
/// Camera poses per iteration: one frame each, panning and turning over the city.
const FRAMES: usize = 8;

pub fn specs() -> Vec<BenchSpec> {
    vec![BenchSpec {
        name: "retained_frustum_cull/draw_frustum_64x64_tiles",
        ops_per_iter: (FRAMES * TILES_PER_SIDE * TILES_PER_SIDE) as u64,
        build: cull,
    }]
}

/// The bounding boxes of the city's tiles, each as tall as the tallest building on it.
pub(crate) fn tiles() -> Vec<([f32; 3], [f32; 3])> {
    let mut rng = Lcg(0x711e);
    let mut out = Vec::with_capacity(TILES_PER_SIDE * TILES_PER_SIDE);
    for ix in 0..TILES_PER_SIDE {
        for iz in 0..TILES_PER_SIDE {
            let (x, z) = (index_metres(ix) * TILE, index_metres(iz) * TILE);
            let ground = index_metres(rng.below(40) as usize);
            let top = ground + index_metres(rng.below(200) as usize);
            out.push(([x, ground, z], [x + TILE, top, z + TILE]));
        }
    }
    out
}

/// The view utilities of each frame: a perspective camera over the city at varied targets,
/// distances and headings, with the free-camera frustum the renderer culls against.
pub(crate) fn frames() -> Vec<ViewUtilities> {
    (0..FRAMES)
        .map(|i| {
            let step = index_metres(i);
            let mut camera = FreeCameraState::default();
            let pose = FreeCameraPose {
                target: [CITY_SIZE * (0.2 + 0.08 * step), 0.0, CITY_SIZE * (0.7 - 0.05 * step)],
                distance: 600.0 + 150.0 * step,
                yaw: 0.6 + 0.7 * step,
                ..FreeCameraPose::default()
            };
            assert!(camera.set_pose(pose), "frame {i}: the pose is valid");
            let mut view = ViewUtilities::new();
            view.set_free_frustum(Some(FreeFrustum::from_view_proj(&camera.view_proj(), camera.basis())));
            view
        })
        .collect()
}

// Tile and frame indices are small whole numbers, exact in f32.
#[allow(clippy::cast_precision_loss)]
fn index_metres(i: usize) -> f32 {
    i as f32
}

fn cull() -> Iteration {
    let tiles = tiles();
    let frames = frames();
    Box::new(move || {
        let mut hash = FOLD_SEED;
        for view in &frames {
            let mut visible = 0u64;
            let mut first = u64::MAX;
            for (i, (min, max)) in tiles.iter().enumerate() {
                if view.is_bounding_box_in_draw_frustum(black_box(min), black_box(max)) {
                    visible += 1;
                    first = first.min(i as u64);
                }
            }
            hash = fold(fold(hash, visible), first);
        }
        hash
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: every frame sees part of the city but not all of it.
    /// Why: a frustum that keeps or rejects everything would not measure the per-plane test.
    #[test]
    fn every_frame_culls_some_tiles_and_keeps_others() {
        let tiles = tiles();
        for (i, view) in frames().iter().enumerate() {
            let visible = tiles.iter().filter(|(min, max)| view.is_bounding_box_in_draw_frustum(min, max)).count();
            assert!(visible > 0 && visible < tiles.len(), "frame {i}: {visible} of {} visible", tiles.len());
        }
    }
}
