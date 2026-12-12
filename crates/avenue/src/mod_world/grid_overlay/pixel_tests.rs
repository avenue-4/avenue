//! The grid overlays drawn by the real renderer, read back pixel by pixel: the overlay set goes through
//! [`OverlaySync`], the renderer's grid overlay layer (`ground_paint`), the driver's paint vertex format and a
//! headless `wgpu` renderer, seen from straight above. One GPU test at a time: run with `--test-threads=1`.

use std::sync::Arc;

use av_terrain::ground_paint::{self, GroundPaintLayer, PaintVertex, TerrainHeights};
use avenue_mod_api::{CellXZ, GridOverlay};
use graphic::simgl_help::vertex_format::vf;
use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::vertex::{CanonicalVertex, copy_to_vertex_buffer};

use super::{OverlaySync, Source};

/// The city: `CELLS` x `CELLS` cells of 16 m, flat at altitude 0.
const CELLS: i32 = 4;
/// The city's side, metres.
const CITY_M: f32 = 64.0;
/// Pixels per cell side on screen.
const CELL_PX: u32 = 8;
/// The target's side: the whole city, seen from above.
const SIDE: u32 = CELLS.unsigned_abs() * CELL_PX;
const CLEAR: [u8; 4] = [26, 51, 77, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

struct Flat;

impl TerrainHeights for Flat {
    fn cell_count(&self) -> (i32, i32) {
        (CELLS, CELLS)
    }
    fn cell_size(&self) -> f32 {
        16.0
    }
    fn corner_altitude(&self, _: i32, _: i32) -> f32 {
        0.0
    }
    fn is_diagonal_flipped(&self, cx: i32, cz: i32) -> bool {
        (cx + cz) % 2 == 1
    }
}

/// An overlay of single-cell values with a one-colour palette, fully opaque.
fn overlay(origin: (i32, i32), width: u16, values: Vec<u8>, colour: [u8; 4]) -> GridOverlay {
    let height = u16::try_from(values.len()).expect("small") / width;
    GridOverlay {
        origin: CellXZ { x: origin.0, z: origin.1 },
        width,
        height,
        cell_span: 1,
        values,
        palette: vec![colour],
        opacity: 255,
        order: 0,
    }
}

/// Clears the target, then draws what the grid overlay layer holds now with the paint state of the ground paint
/// (vertex colours, source-alpha blending, no depth test), the map plane projected straight down: x to the right,
/// z downwards, one cell `CELL_PX` pixels.
// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn frame(r: &mut Renderer) -> Vec<u8> {
    let side = SIDE.cast_signed();
    let mut st = GlState::new(side, side);
    RenderSink::clear(r, &st, Some(CLEAR.map(|c| f32::from(c) / 255.0)), Some(1.0));
    let paint: Vec<PaintVertex> = ground_paint::layer_vertices(GroundPaintLayer::GridOverlays);
    if !paint.is_empty() {
        let bytes: Vec<u8> = paint
            .iter()
            .flat_map(|v| {
                [v.x.to_bits(), v.y.to_bits(), v.z.to_bits(), v.diffuse, v.u.to_bits(), v.v.to_bits()]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
            })
            .collect();
        let mut vertices = vec![CanonicalVertex::default(); paint.len()];
        copy_to_vertex_buffer(vf::V3F_C4UB_T2F, 24, paint.len(), &bytes, &mut vertices);
        let metres = 2.0 / CITY_M;
        // Column-major: x' = x * metres - 1, y' = 1 - z * metres, z' = 0.
        st.projection = [metres, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -metres, 0.0, 0.0, -1.0, 1.0, 0.0, 1.0];
        st.blend = true;
        st.blend_src = gl::SRC_ALPHA;
        st.blend_dst = gl::ONE_MINUS_SRC_ALPHA;
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLES, vertices, indices: None });
    }
    r.read_presented_pixels()
}

fn pixel(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIDE + x) * 4) as usize;
    [img[at], img[at + 1], img[at + 2], img[at + 3]]
}

/// Every pixel: `want(cell x, cell z)` gives the colour of the cell, `None` for the clear colour.
fn assert_cells(img: &[u8], what: &str, want: impl Fn(u32, u32) -> Option<[u8; 4]>) {
    for y in 0..SIDE {
        for x in 0..SIDE {
            let expected = want(x / CELL_PX, y / CELL_PX).unwrap_or(CLEAR);
            assert_eq!(pixel(img, x, y), expected, "{what}: pixel ({x}, {y})");
        }
    }
}

fn hand_over(sync: &mut OverlaySync, revision: u64, overlays: &[(u32, u64, &GridOverlay)]) -> bool {
    let sources = overlays.iter().map(|&(id, revision, overlay)| Source { mod_id: "viewer", id, revision, overlay });
    match sync.update(revision, sources, &Flat, false) {
        Some(shapes) => {
            ground_paint::set_layer(GroundPaintLayer::GridOverlays, shapes);
            true
        }
        None => false,
    }
}

/// Behaviour: palette index 0, opaque red, over the 2x2 cells (1, 1)..(2, 2) turns exactly those cells' pixels red
/// and leaves every other pixel as it was; the value 255 leaves its cells untouched.
/// Why: a data view must paint the cells it names and nothing else.
#[test]
fn an_opaque_overlay_paints_exactly_its_cells() {
    let mut r = Renderer::new_headless(SIDE, SIDE).expect("a wgpu adapter");
    let base = frame(&mut r);
    assert_cells(&base, "no overlay", |_, _| None);
    let mut sync = OverlaySync::default();
    let square = overlay((1, 1), 2, vec![0; 4], RED);
    assert!(hand_over(&mut sync, 1, &[(1, 1, &square)]));
    let red_cell = |cx, cz| ((1..=2).contains(&cx) && (1..=2).contains(&cz)).then_some(RED);
    assert_cells(&frame(&mut r), "red square", red_cell);
    // A diagonal: the cells holding 255 stay clear.
    let diagonal = overlay((1, 1), 2, vec![0, 255, 255, 0], RED);
    assert!(hand_over(&mut sync, 2, &[(1, 2, &diagonal)]));
    assert_cells(&frame(&mut r), "diagonal", |cx, cz| ((cx, cz) == (1, 1) || (cx, cz) == (2, 2)).then_some(RED));
    let clear = overlay((1, 1), 2, vec![255; 4], RED);
    assert!(hand_over(&mut sync, 3, &[(1, 3, &clear)]));
    assert_eq!(frame(&mut r), base, "an overlay of 255 only draws nothing");
    ground_paint::clear_layer(GroundPaintLayer::GridOverlays);
}

/// Behaviour: a new overlay revision is drawn in the next frame; a frame with the revision unchanged hands nothing
/// to the renderer and draws the same pixels; inside a read-back the overlay is not drawn at all.
/// Why: a stale data view misleads the player, a re-upload every frame wastes the frame, and read-back frames (saved
/// images, thumbnails, the deterministic comparisons) must look as the game without mods.
#[test]
fn a_revision_change_redraws_and_readbacks_never_see_the_overlay() {
    let mut r = Renderer::new_headless(SIDE, SIDE).expect("a wgpu adapter");
    let base = frame(&mut r);
    let mut sync = OverlaySync::default();
    let red = overlay((1, 1), 2, vec![0; 4], RED);
    assert!(hand_over(&mut sync, 1, &[(7, 1, &red)]));
    let first = frame(&mut r);
    assert_cells(&first, "first revision", |cx, cz| ((1..=2).contains(&cx) && (1..=2).contains(&cz)).then_some(RED));
    assert!(!hand_over(&mut sync, 1, &[(7, 1, &red)]), "the same revision hands nothing over");
    assert_eq!(frame(&mut r), first);
    // The same overlay id, moved to the corner and recoloured: the old cells clear, the new ones turn green.
    let green = overlay((0, 0), 1, vec![0], GREEN);
    assert!(hand_over(&mut sync, 2, &[(7, 2, &green)]));
    assert_cells(&frame(&mut r), "second revision", |cx, cz| ((cx, cz) == (0, 0)).then_some(GREEN));
    {
        let _readback = framework::extension::render_scope::ReadbackScope::enter();
        assert_eq!(frame(&mut r), base, "a read-back frame shows no overlay");
    }
    ground_paint::clear_layer(GroundPaintLayer::GridOverlays);
}
