//! This exists only in Avenue: keeps the renderer's ground paint (`av_terrain::ground_paint`) in step with the shapes
//! the mods set (`av_mods::Mods::ground_shapes`). Render only: it reads the terrain and changes nothing of the city.
//!
//! Once per frame [`frame`] compares the host's revision. Only the shapes whose own revision moved are laid on the
//! terrain again; the others are reused. The terrain under the paint is checksummed a few times a second, and a shape
//! whose ground moved (terraforming, a building flattening its lot) is laid again too.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;
use av_mods::site;
use av_terrain::ground_paint::{
    self, DrapedShape, InputTri, InputVertex, MAX_DRAPED_VERTICES, PaintVertex, TerrainHeights, TerrainSurface, UvMap,
    drape_triangles,
};
use avenue_mod_api::GroundShape;
use framework::cast::FloatCast;

/// How often the terrain under the paint is checked for changes in live play.
const TERRAIN_CHECK: Duration = Duration::from_millis(250);
/// The most draped vertices of all shapes together; shapes past it are not painted.
const MAX_PAINT_VERTICES: usize = MAX_DRAPED_VERTICES * 4;

/// A rectangle of cells, `[x0, z0, x1, z1]`, both ends included.
type Cells = [i32; 4];

/// One shape as the host holds it.
#[derive(Clone, Copy)]
struct Source<'a> {
    mod_id: &'a str,
    id: u32,
    /// Moves whenever the content of the shape changes.
    revision: u64,
    shape: &'a GroundShape,
}

/// A shape already laid on the terrain.
struct Entry {
    revision: u64,
    texture: Option<(u32, u32, u32)>,
    vertices: Vec<PaintVertex>,
    /// The cells under the shape; `None` for a shape that misses the city.
    cells: Option<Cells>,
    /// The checksum of the terrain under `cells` when the shape was laid.
    ground: u64,
}

#[derive(Default)]
struct PaintSync {
    revision: Option<u64>,
    entries: BTreeMap<(String, u32), Entry>,
    /// The cells under all the shapes and their checksum.
    area: Option<Cells>,
    area_ground: u64,
}

/// The triangles of a shape as the draping takes them.
fn triangles(shape: &GroundShape) -> Vec<InputTri> {
    let uv = UvMap { scale_m: shape.uv.scale_m, turns: shape.uv.turns, offset: shape.uv.offset };
    let vertex =
        |index: u16| shape.vertices.get(usize::from(index)).map(|v| InputVertex { x: v.x, z: v.z, rgba: v.rgba });
    shape
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| Some(InputTri { vertices: [vertex(t[0])?, vertex(t[1])?, vertex(t[2])?], uv }))
        .collect()
}

/// The cells of the city under the bounding rectangle of a shape.
fn cells_under(shape: &GroundShape, terrain: &dyn TerrainHeights) -> Option<Cells> {
    let (count_x, count_z) = terrain.cell_count();
    let size = terrain.cell_size();
    if count_x <= 0 || count_z <= 0 || !(size > 0.0) {
        return None;
    }
    let first = shape.vertices.first()?;
    let (mut lo, mut hi) = ((first.x, first.z), (first.x, first.z));
    for v in &shape.vertices {
        lo = (lo.0.min(v.x), lo.1.min(v.z));
        hi = (hi.0.max(v.x), hi.1.max(v.z));
    }
    let cell = |at: f32| (at / size).floor().trunc_sat::<i32>();
    let cells = [cell(lo.0).max(0), cell(lo.1).max(0), cell(hi.0).min(count_x - 1), cell(hi.1).min(count_z - 1)];
    (cells[0] <= cells[2] && cells[1] <= cells[3]).then_some(cells)
}

fn union(a: Option<Cells>, b: Option<Cells>) -> Option<Cells> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        (a, b) => a.or(b),
    }
}

/// A checksum of the drawn surface of `cells`: the corner altitudes and the diagonal of every cell.
fn ground_checksum(terrain: &dyn TerrainHeights, cells: Option<Cells>) -> u64 {
    let Some([x0, z0, x1, z1]) = cells else { return 0 };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |value: u32| hash = (hash ^ u64::from(value)).wrapping_mul(0x0000_0100_0000_01b3);
    for z in z0..=z1 + 1 {
        for x in x0..=x1 + 1 {
            add(terrain.corner_altitude(x, z).to_bits());
            if x <= x1 && z <= z1 {
                add(u32::from(terrain.is_diagonal_flipped(x, z)));
            }
        }
    }
    hash
}

impl PaintSync {
    /// The whole set to paint when the shapes (`revision`) or, with `check_terrain`, the ground under them changed;
    /// `None` when what is painted is still right. `shapes` lists the mods in load order.
    fn update<'a>(
        &mut self,
        revision: u64,
        shapes: impl IntoIterator<Item = Source<'a>>,
        terrain: &dyn TerrainHeights,
        check_terrain: bool,
    ) -> Option<Vec<DrapedShape>> {
        let repainted = self.revision != Some(revision);
        let moved = (repainted || check_terrain) && ground_checksum(terrain, self.area) != self.area_ground;
        if !repainted && !moved {
            return None;
        }
        self.revision = Some(revision);
        let mut old = std::mem::take(&mut self.entries);
        let mut order: Vec<(usize, i32, String, u32)> = Vec::new();
        let mut mods: Vec<&str> = Vec::new();
        self.area = None;
        for source in shapes {
            if mods.last() != Some(&source.mod_id) {
                mods.push(source.mod_id);
            }
            let key = (source.mod_id.to_owned(), source.id);
            let kept = old.remove(&key).filter(|entry| {
                entry.revision == source.revision && (!moved || ground_checksum(terrain, entry.cells) == entry.ground)
            });
            let entry = kept.unwrap_or_else(|| {
                let cells = cells_under(source.shape, terrain);
                Entry {
                    revision: source.revision,
                    texture: source.shape.texture,
                    vertices: drape_triangles(terrain, &triangles(source.shape)),
                    cells,
                    ground: ground_checksum(terrain, cells),
                }
            });
            self.area = union(self.area, entry.cells);
            order.push((mods.len(), source.shape.order, key.0.clone(), key.1));
            self.entries.insert(key, entry);
        }
        self.area_ground = ground_checksum(terrain, self.area);
        // The renderer sorts by one number: a later mod paints over an earlier one, then each mod's own order.
        order.sort_by_key(|(mod_rank, order, _, id)| (*mod_rank, *order, *id));
        let mut left = MAX_PAINT_VERTICES;
        let mut painted = Vec::with_capacity(order.len());
        for (rank, (_, _, mod_id, shape_id)) in (0..).zip(order) {
            let Some(entry) = self.entries.get(&(mod_id.clone(), shape_id)) else { continue };
            let Some(rest) = left.checked_sub(entry.vertices.len()) else { continue };
            left = rest;
            painted.push(DrapedShape {
                mod_id,
                shape_id,
                order: rank,
                texture: entry.texture,
                vertices: entry.vertices.clone(),
            });
        }
        Some(painted)
    }
}

thread_local! {
    static SYNC: RefCell<PaintSync> = RefCell::new(PaintSync::default());
    /// The city the paint was laid on (the address of its terrain), 0 with none.
    static PAINTED_CITY: Cell<usize> = const { Cell::new(0) };
    static CHECKED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Forgets everything laid and removes the paint from the renderer.
fn reset() {
    SYNC.with_borrow_mut(|sync| *sync = PaintSync::default());
    PAINTED_CITY.set(0);
    ground_paint::clear();
}

/// Once per drawn frame, outside any mod call. With no city open the paint is removed; changed shapes are handed to
/// the renderer, which redraws its cached view.
pub(super) fn frame() {
    let Some(terrain) = ctx().try_city().and_then(|city| city.get_terrain()) else {
        if PAINTED_CITY.get() != 0 {
            reset();
        }
        return;
    };
    let city = std::rc::Rc::as_ptr(&terrain).cast::<()>() as usize;
    if PAINTED_CITY.get() != city {
        reset();
        PAINTED_CITY.set(city);
    }
    let now = Instant::now();
    let check_terrain =
        framework::clock::deterministic() || CHECKED_AT.get().is_none_or(|at| now.duration_since(at) >= TERRAIN_CHECK);
    if check_terrain {
        CHECKED_AT.set(Some(now));
    }
    let surface = TerrainSurface(&*terrain);
    let changed = site::with_mods(|mods| {
        let shapes = mods.ground_shapes().map(|entry| Source {
            mod_id: entry.mod_id.as_str(),
            id: entry.id,
            revision: entry.revision,
            shape: entry.shape,
        });
        SYNC.with_borrow_mut(|sync| sync.update(mods.ground_revision(), shapes, &surface, check_terrain))
    });
    if let Some(shapes) = changed.flatten() {
        ground_paint::set_shapes(shapes);
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::GroundVertex;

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

    /// A triangle inside the cell whose lower corner is (`at`, `at`).
    fn shape(at: f32, order: i32) -> GroundShape {
        let vertex = |x, z| GroundVertex { x, z, rgba: [10, 20, 30, 40] };
        GroundShape {
            order,
            texture: None,
            uv: avenue_mod_api::UvMap { scale_m: 8.0, turns: 0.25, offset: [0.5, 0.0] },
            vertices: vec![vertex(at + 1.0, at + 1.0), vertex(at + 9.0, at + 1.0), vertex(at + 9.0, at + 9.0)],
            indices: vec![0, 1, 2],
        }
    }

    fn source<'a>(mod_id: &'a str, id: u32, revision: u64, shape: &'a GroundShape) -> Source<'a> {
        Source { mod_id, id, revision, shape }
    }

    fn highest(shape: &DrapedShape) -> f32 {
        shape.vertices.iter().map(|v| v.y).fold(f32::MIN, f32::max)
    }

    #[test]
    fn a_shape_converts_to_triangles_with_its_winding_colours_and_mapping() {
        let tris = triangles(&shape(0.0, 0));
        assert_eq!(tris.len(), 1);
        let corners = tris[0].vertices.map(|v| (v.x, v.z));
        assert_eq!(corners, [(1.0, 1.0), (9.0, 1.0), (9.0, 9.0)]);
        assert_eq!(tris[0].vertices[0].rgba, [10, 20, 30, 40]);
        assert_eq!(tris[0].uv, UvMap { scale_m: 8.0, turns: 0.25, offset: [0.5, 0.0] });
        let broken = GroundShape { indices: vec![0, 1, 7], ..shape(0.0, 0) };
        assert!(triangles(&broken).is_empty());
    }

    #[test]
    fn shapes_are_painted_by_mod_load_order_then_their_own_order() {
        let (low, high) = (shape(0.0, 1), shape(0.0, 5));
        let mut sync = PaintSync::default();
        let shapes = [source("z_first", 1, 1, &high), source("z_first", 2, 2, &low), source("a_later", 1, 3, &low)];
        let painted = sync.update(3, shapes, &Ground(Cell::new(0.0)), false).expect("painted");
        let ranked: Vec<(&str, u32, i32)> = painted.iter().map(|s| (&*s.mod_id, s.shape_id, s.order)).collect();
        assert_eq!(ranked, [("z_first", 2, 0), ("z_first", 1, 1), ("a_later", 1, 2)]);
    }

    #[test]
    fn only_a_shape_whose_revision_moved_is_laid_again() {
        let (first, second) = (shape(0.0, 0), shape(16.0, 0));
        let ground = Ground(Cell::new(0.0));
        let mut sync = PaintSync::default();
        sync.update(2, [source("m", 1, 1, &first), source("m", 2, 2, &second)], &ground, true).expect("painted");
        assert!(sync.update(2, [], &ground, true).is_none(), "nothing changed");
        // The first keeps its revision, so the cached mesh is used even though the data handed in differs.
        let moved = shape(32.0, 0);
        let shapes = [source("m", 1, 1, &moved), source("m", 2, 3, &moved)];
        let painted = sync.update(3, shapes, &ground, true).expect("repainted");
        assert!(painted[0].vertices.iter().all(|v| v.x < 16.0));
        assert!(painted[1].vertices.iter().all(|v| v.x > 32.0));
        let painted = sync.update(4, [], &ground, true).expect("emptied");
        assert!(painted.is_empty() && sync.entries.is_empty());
    }

    #[test]
    fn a_change_of_the_ground_under_a_shape_lays_it_again() {
        let near = shape(32.0, 0);
        let ground = Ground(Cell::new(0.0));
        let mut sync = PaintSync::default();
        let painted = sync.update(1, [source("m", 1, 1, &near)], &ground, true).expect("painted");
        assert_eq!(highest(&painted[0]), 0.0);
        ground.0.set(16.0);
        assert!(sync.update(1, [source("m", 1, 1, &near)], &ground, false).is_none(), "not checked this frame");
        let painted = sync.update(1, [source("m", 1, 1, &near)], &ground, true).expect("the ground moved");
        assert!(highest(&painted[0]) > 0.0);
        assert!(sync.update(1, [source("m", 1, 1, &near)], &ground, true).is_none());
    }

    #[test]
    fn with_no_city_a_frame_does_nothing() {
        frame();
        assert!(ground_paint::is_empty());
    }
}
