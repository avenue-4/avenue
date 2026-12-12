//! This exists only in Avenue: draws the data views the mods set (`av_mods::Mods::grid_overlays`) on the city's
//! ground, through the renderer's grid overlay layer (`av_terrain::ground_paint::GroundPaintLayer::GridOverlays`).
//! Render only: it reads the terrain and changes nothing of the city.
//!
//! Each overlay cell holding a palette index is a flat quad of its colour (the colour's alpha scaled by the overlay's
//! opacity), runs of equal cells in a row merged into one quad, laid on the terrain. Once per frame [`frame`]
//! compares the host's overlay revision: only when it moved is the set handed to the renderer again, and only the
//! overlays whose own revision moved are laid again. A frame with the same revision hands nothing over, so nothing is
//! uploaded again. The terrain under the overlays is checksummed a few times a second, and the overlays are laid
//! again when it moved. With no overlay the layer stays empty and the renderer draws no extra pass.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;
use av_mods::site;
use av_terrain::ground_paint::{
    self, DrapedShape, GroundPaintLayer, InputTri, InputVertex, MAX_DRAPED_VERTICES, PaintVertex, TerrainHeights,
    TerrainSurface, UvMap, drape_triangles,
};
use avenue_mod_api::GridOverlay;
use framework::cast::*;

#[cfg(test)]
mod pixel_tests;

/// How often the terrain under the overlays is checked for changes in live play.
const TERRAIN_CHECK: Duration = Duration::from_millis(250);
/// The most draped vertices of all overlays together; overlays past it are not drawn.
const MAX_OVERLAY_VERTICES: usize = MAX_DRAPED_VERTICES * 4;
/// The palette index that leaves a cell clear.
const CLEAR: u8 = u8::MAX;

/// One overlay as the host holds it.
#[derive(Clone, Copy)]
struct Source<'a> {
    mod_id: &'a str,
    id: u32,
    /// Moves whenever the content of the overlay changes.
    revision: u64,
    overlay: &'a GridOverlay,
}

/// An overlay already laid on the terrain.
struct Entry {
    revision: u64,
    vertices: Vec<PaintVertex>,
}

#[derive(Default)]
struct OverlaySync {
    revision: Option<u64>,
    entries: BTreeMap<(String, u32), Entry>,
    /// The checksum of the terrain when the overlays were laid.
    ground: u64,
}

/// The colour a palette index paints: the palette's colour, its alpha scaled by `opacity`; `None` for a clear cell.
fn colour(overlay: &GridOverlay, index: u8) -> Option<[u8; 4]> {
    if index == CLEAR {
        return None;
    }
    let [r, g, b, a] = *overlay.palette.get(usize::from(index))?;
    let alpha = (u16::from(a) * u16::from(overlay.opacity) + 127) / 255;
    let alpha = u8::try_from(alpha).unwrap_or(u8::MAX);
    (alpha > 0).then_some([r, g, b, alpha])
}

/// The flat triangles of an overlay on the map plane: one quad per run of equal cells in a row.
fn triangles(overlay: &GridOverlay, cell_size: f32) -> Vec<InputTri> {
    let width = usize::from(overlay.width);
    if width == 0 {
        return Vec::new();
    }
    let span = f64::from(overlay.cell_span);
    let size = f64::from(cell_size);
    // City cells to metres.
    let metres = |cell: f64| (cell * size).to_f32_lossy();
    let (origin_x, origin_z) = (f64::from(overlay.origin.x), f64::from(overlay.origin.z));
    let mut out = Vec::new();
    for (row, values) in (0_u16..).zip(overlay.values.chunks(width)) {
        let z0 = origin_z + f64::from(row) * span;
        let (top, bottom) = (metres(z0), metres(z0 + span));
        let mut column = 0;
        while column < values.len() {
            let value = values[column];
            let start = column;
            while column < values.len() && values[column] == value {
                column += 1;
            }
            let Some(rgba) = colour(overlay, value) else { continue };
            let cell = |at: usize| origin_x + f64::from(u16::try_from(at).unwrap_or(u16::MAX)) * span;
            let (left, right) = (metres(cell(start)), metres(cell(column)));
            let at = |x, z| InputVertex { x, z, rgba };
            let uv = UvMap::default();
            out.push(InputTri { vertices: [at(left, top), at(right, top), at(right, bottom)], uv });
            out.push(InputTri { vertices: [at(left, top), at(right, bottom), at(left, bottom)], uv });
        }
    }
    out
}

/// A checksum of the drawn surface of the whole city: the corner altitudes and the diagonal of every cell.
fn ground_checksum(terrain: &dyn TerrainHeights) -> u64 {
    let (count_x, count_z) = terrain.cell_count();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |value: u32| hash = (hash ^ u64::from(value)).wrapping_mul(0x0000_0100_0000_01b3);
    for z in 0..=count_z {
        for x in 0..=count_x {
            add(terrain.corner_altitude(x, z).to_bits());
            if x < count_x && z < count_z {
                add(u32::from(terrain.is_diagonal_flipped(x, z)));
            }
        }
    }
    hash
}

impl OverlaySync {
    /// The whole set to draw when the overlays (`revision`) or, with `check_terrain`, the ground changed; `None` when
    /// what is drawn is still right. `overlays` lists the mods in load order.
    fn update<'a>(
        &mut self,
        revision: u64,
        overlays: impl IntoIterator<Item = Source<'a>>,
        terrain: &dyn TerrainHeights,
        check_terrain: bool,
    ) -> Option<Vec<DrapedShape>> {
        let changed = self.revision != Some(revision);
        // The ground is read only while something lies on it.
        let ground = (!self.entries.is_empty() && (changed || check_terrain)).then(|| ground_checksum(terrain));
        let moved = ground.is_some_and(|ground| ground != self.ground);
        if !changed && !moved {
            return None;
        }
        self.revision = Some(revision);
        let mut old = std::mem::take(&mut self.entries);
        let mut order: Vec<(usize, i32, String, u32)> = Vec::new();
        let mut mods: Vec<&str> = Vec::new();
        for source in overlays {
            if mods.last() != Some(&source.mod_id) {
                mods.push(source.mod_id);
            }
            let key = (source.mod_id.to_owned(), source.id);
            let kept = old.remove(&key).filter(|entry| entry.revision == source.revision && !moved);
            let entry = kept.unwrap_or_else(|| Entry {
                revision: source.revision,
                vertices: drape_triangles(terrain, &triangles(source.overlay, terrain.cell_size())),
            });
            order.push((mods.len(), source.overlay.order, key.0.clone(), key.1));
            self.entries.insert(key, entry);
        }
        if !self.entries.is_empty() {
            self.ground = ground.unwrap_or_else(|| ground_checksum(terrain));
        }
        // The renderer sorts by one number: a later mod draws over an earlier one, then each mod's own order.
        order.sort_by_key(|(mod_rank, order, _, id)| (*mod_rank, *order, *id));
        let mut left = MAX_OVERLAY_VERTICES;
        let mut drawn = Vec::with_capacity(order.len());
        for (rank, (_, _, mod_id, id)) in (0..).zip(order) {
            let Some(entry) = self.entries.get(&(mod_id.clone(), id)) else { continue };
            if entry.vertices.is_empty() {
                continue;
            }
            let Some(rest) = left.checked_sub(entry.vertices.len()) else { continue };
            left = rest;
            drawn.push(DrapedShape {
                mod_id,
                shape_id: id,
                order: rank,
                texture: None,
                vertices: entry.vertices.clone(),
            });
        }
        Some(drawn)
    }
}

thread_local! {
    static SYNC: RefCell<OverlaySync> = RefCell::new(OverlaySync::default());
    /// The city the overlays were laid on (the address of its terrain), 0 with none.
    static DRAWN_CITY: Cell<usize> = const { Cell::new(0) };
    static CHECKED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Forgets everything laid and removes the overlays from the renderer.
fn reset() {
    SYNC.with_borrow_mut(|sync| *sync = OverlaySync::default());
    DRAWN_CITY.set(0);
    ground_paint::clear_layer(GroundPaintLayer::GridOverlays);
}

/// Once per drawn frame, outside any mod call. With no city open the overlays are removed; a changed set is handed
/// to the renderer, which redraws its cached view.
pub(super) fn frame() {
    let Some(terrain) = ctx().try_city().and_then(|city| city.get_terrain()) else {
        if DRAWN_CITY.get() != 0 {
            reset();
        }
        return;
    };
    let city = std::rc::Rc::as_ptr(&terrain).cast::<()>() as usize;
    if DRAWN_CITY.get() != city {
        reset();
        DRAWN_CITY.set(city);
    }
    let now = Instant::now();
    let check_terrain =
        framework::clock::deterministic() || CHECKED_AT.get().is_none_or(|at| now.duration_since(at) >= TERRAIN_CHECK);
    if check_terrain {
        CHECKED_AT.set(Some(now));
    }
    let surface = TerrainSurface(&*terrain);
    let changed = site::with_mods(|mods| {
        let overlays = mods.grid_overlays().map(|entry| Source {
            mod_id: entry.mod_id.as_str(),
            id: entry.id,
            revision: entry.revision,
            overlay: entry.overlay,
        });
        SYNC.with_borrow_mut(|sync| sync.update(mods.grid_overlay_revision(), overlays, &surface, check_terrain))
    });
    if let Some(shapes) = changed.flatten() {
        ground_paint::set_layer(GroundPaintLayer::GridOverlays, shapes);
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::CellXZ;

    use super::*;

    /// A 4x4 city, flat but for the vertex (3, 3), whose height the test can change.
    struct Ground(Cell<f32>);

    impl TerrainHeights for Ground {
        fn cell_count(&self) -> (i32, i32) {
            (4, 4)
        }
        fn cell_size(&self) -> f32 {
            16.0
        }
        fn corner_altitude(&self, vx: i32, vz: i32) -> f32 {
            if (vx, vz) == (3, 3) { self.0.get() } else { 0.0 }
        }
        fn is_diagonal_flipped(&self, _: i32, _: i32) -> bool {
            false
        }
    }

    fn overlay(origin: (i32, i32), width: u16, values: Vec<u8>, order: i32) -> GridOverlay {
        let height = u16::try_from(values.len()).expect("small") / width;
        GridOverlay {
            origin: CellXZ { x: origin.0, z: origin.1 },
            width,
            height,
            cell_span: 1,
            values,
            palette: vec![[200, 10, 20, 128], [1, 2, 3, 255]],
            opacity: 128,
            order,
        }
    }

    fn source<'a>(mod_id: &'a str, id: u32, revision: u64, overlay: &'a GridOverlay) -> Source<'a> {
        Source { mod_id, id, revision, overlay }
    }

    /// The map-plane rectangle `[x0, z0, x1, z1]` each quad covers, and its colour.
    fn quads(tris: &[InputTri]) -> Vec<([f32; 4], [u8; 4])> {
        tris.chunks_exact(2)
            .map(|q| {
                let v = q[0].vertices;
                ([v[0].x, v[0].z, v[2].x, v[2].z], v[0].rgba)
            })
            .collect()
    }

    /// Behaviour: a run of equal cells in a row is one quad of the palette colour, its alpha scaled by the opacity;
    /// a cell of 255 is left out; a span of 2 doubles every side; the origin shifts the whole overlay.
    /// Why: the values name cells of the city; a quad off by a cell or a wrong alpha misreports the data.
    #[test]
    fn runs_of_equal_cells_become_one_quad_each() {
        let rows = overlay((1, 2), 3, vec![0, 0, 1, 255, 255, 0], 0);
        let quads = quads(&triangles(&rows, 16.0));
        // 200 * 128 / 255 rounds to 64; 255 * 128 / 255 is 128.
        assert_eq!(
            quads,
            [
                ([16.0, 32.0, 48.0, 48.0], [200, 10, 20, 64]),
                ([48.0, 32.0, 64.0, 48.0], [1, 2, 3, 128]),
                ([48.0, 48.0, 64.0, 64.0], [200, 10, 20, 64]),
            ]
        );
        let wide = GridOverlay { cell_span: 2, ..overlay((0, 0), 1, vec![1], 0) };
        assert_eq!(super::tests::quads(&triangles(&wide, 16.0)), [([0.0, 0.0, 32.0, 32.0], [1, 2, 3, 128])]);
        let invisible = GridOverlay { opacity: 0, ..overlay((0, 0), 1, vec![1], 0) };
        assert!(triangles(&invisible, 16.0).is_empty());
    }

    /// Behaviour: overlays are drawn by mod load order, then their own order, then id.
    /// Why: a later mod's view goes over an earlier one's, as with the ground shapes.
    #[test]
    fn overlays_are_drawn_by_mod_load_order_then_their_own_order() {
        let (low, high) = (overlay((0, 0), 1, vec![0], 1), overlay((0, 0), 1, vec![0], 5));
        let mut sync = OverlaySync::default();
        let set = [source("z_first", 1, 1, &high), source("z_first", 2, 2, &low), source("a_later", 1, 3, &low)];
        let drawn = sync.update(3, set, &Ground(Cell::new(0.0)), false).expect("drawn");
        let ranked: Vec<(&str, u32, i32)> = drawn.iter().map(|s| (&*s.mod_id, s.shape_id, s.order)).collect();
        assert_eq!(ranked, [("z_first", 2, 0), ("z_first", 1, 1), ("a_later", 1, 2)]);
        assert!(drawn.iter().all(|s| s.texture.is_none() && !s.vertices.is_empty()));
    }

    /// Behaviour: with the revision unchanged nothing is handed over; when it moves, only the overlays whose own
    /// revision moved are laid again (the others keep their mesh), and a set emptied by the mods empties the layer.
    /// Why: laying a 256x256 view again every frame would cost the frame; a stale one would show old data.
    #[test]
    fn only_an_overlay_whose_revision_moved_is_laid_again() {
        let (first, second) = (overlay((0, 0), 1, vec![0], 0), overlay((1, 0), 1, vec![0], 0));
        let ground = Ground(Cell::new(0.0));
        let mut sync = OverlaySync::default();
        sync.update(2, [source("m", 1, 1, &first), source("m", 2, 2, &second)], &ground, true).expect("drawn");
        assert!(sync.update(2, [source("m", 1, 1, &first)], &ground, true).is_none(), "nothing changed");
        let moved = overlay((3, 3), 1, vec![0], 0);
        let drawn = sync.update(3, [source("m", 1, 1, &moved), source("m", 2, 3, &moved)], &ground, true);
        let drawn = drawn.expect("redrawn");
        assert!(drawn[0].vertices.iter().all(|v| v.x <= 16.0), "the kept mesh of overlay 1");
        assert!(drawn[1].vertices.iter().all(|v| v.x >= 48.0), "overlay 2 laid again");
        let drawn = sync.update(4, [], &ground, true).expect("emptied");
        assert!(drawn.is_empty() && sync.entries.is_empty());
    }

    /// Behaviour: when the ground moves the overlays are laid again on it, but only on a frame that checks it.
    /// Why: a data view must lie on the ground after terraforming, not float or sink.
    #[test]
    fn a_change_of_the_ground_lays_the_overlays_again() {
        let corner = overlay((2, 2), 1, vec![0], 0);
        let ground = Ground(Cell::new(0.0));
        let mut sync = OverlaySync::default();
        let highest = |s: &DrapedShape| s.vertices.iter().map(|v| v.y).fold(f32::MIN, f32::max);
        let drawn = sync.update(1, [source("m", 1, 1, &corner)], &ground, true).expect("drawn");
        assert_eq!(highest(&drawn[0]), 0.0);
        ground.0.set(16.0);
        assert!(sync.update(1, [source("m", 1, 1, &corner)], &ground, false).is_none(), "not checked this frame");
        let drawn = sync.update(1, [source("m", 1, 1, &corner)], &ground, true).expect("the ground moved");
        assert!(highest(&drawn[0]) > 0.0);
        assert!(sync.update(1, [source("m", 1, 1, &corner)], &ground, true).is_none());
    }

    /// Counts the reads of the ground.
    struct Counted(Cell<usize>);

    impl TerrainHeights for Counted {
        fn cell_count(&self) -> (i32, i32) {
            (4, 4)
        }
        fn cell_size(&self) -> f32 {
            16.0
        }
        fn corner_altitude(&self, _: i32, _: i32) -> f32 {
            self.0.set(self.0.get() + 1);
            0.0
        }
        fn is_diagonal_flipped(&self, _: i32, _: i32) -> bool {
            false
        }
    }

    /// Behaviour: with no overlay the ground is never read, on any frame, and the layer is handed an empty set once.
    /// Why: a session whose mods draw no data view must cost nothing per frame.
    #[test]
    fn with_no_overlay_the_ground_is_never_read() {
        let ground = Counted(Cell::new(0));
        let mut sync = OverlaySync::default();
        assert_eq!(sync.update(0, [], &ground, true), Some(Vec::new()));
        for _ in 0..3 {
            assert!(sync.update(0, [], &ground, true).is_none());
        }
        assert_eq!(ground.0.get(), 0);
    }

    /// Behaviour: with no city open a frame changes nothing and the layer stays empty.
    /// Why: vanilla, with no mod and no overlay, must draw no extra pass.
    #[test]
    fn with_no_city_a_frame_leaves_the_layer_empty() {
        frame();
        assert_eq!(ground_paint::layer_stats(GroundPaintLayer::GridOverlays), Default::default());
    }
}
