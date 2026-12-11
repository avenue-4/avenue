//! The controller tract grid on a giant city: wider or deeper than the original's 256 cells, not square, or with a
//! tract count that is not a power of two.
use super::*;
use std::collections::BTreeSet;

/// A city of `x` x `z` metres that only knows its size.
struct SizedCity(f32, f32);
impl Object for SizedCity {}
impl FakeCityInterface for SizedCity {
    fn size_x(&self) -> f32 {
        self.0
    }
    fn size_z(&self) -> f32 {
        self.1
    }
}

/// The grid of a city of `cx` x `cz` cells.
fn grid(cx: i32, cz: i32) -> ControllerGrid {
    let mut g = ControllerGrid::default();
    assert!(g.init_from(cx, || cz));
    g
}

/// The middle of tract `(tx, tz)` in world metres.
fn tract_middle(tx: u32, tz: u32) -> (f32, f32) {
    (tx as f32 * 128.0 + 64.0, tz as f32 * 128.0 + 64.0)
}

/// Behaviour: the original's cities (64, 128 and 256 cells square) keep the grid they always had: the tract count on
/// both axes, its log2 as the row shift, and one list per tract.
/// Why: the tract lists are walked in order when automata pick a controller; any change of layout on these cities
/// would change deterministic runs.
#[test]
fn original_city_sizes_keep_their_grid() {
    for (cells, tracts, shift) in [(64, 8u8, 3u8), (128, 16, 4), (256, 32, 5)] {
        let g = grid(cells, cells);
        assert_eq!((g.tract_count_x, g.tract_count_z, g.tract_shift), (tracts, tracts, shift), "{cells} cells");
        assert_eq!(g.tracts.len(), usize::from(tracts) * usize::from(tracts), "{cells} cells");
        let (x, z) = tract_middle(3, 5);
        assert_eq!(g.get_tract_by_world_pos(x, z), (5 << shift) + 3, "{cells} cells");
    }
}

/// Behaviour: on every giant size, wide, deep or square, each tract of the city has its own list: no two tracts
/// share an index, and every index is inside the grid.
/// Why: the grid took the x tract count for both axes, so a city deeper than wide had no tract past its x count and
/// filed every controller there under the last row; and a tract count that is not a power of two (48, 80, 96 tracts)
/// left the row shift at 32, which shifts by nothing, so tract (1, 0) and tract (0, 1) shared one list.
#[test]
fn every_tract_of_a_large_city_has_its_own_list() {
    for (cx, cz) in [(640, 384), (384, 640), (768, 512), (640, 640), (1024, 1024), (1024, 512)] {
        let g = grid(cx, cz);
        let (tx_n, tz_n) = ((cx / 8) as u32, (cz / 8) as u32);
        assert_eq!((u32::from(g.tract_count_x), u32::from(g.tract_count_z)), (tx_n, tz_n), "{cx}x{cz}");
        let mut seen = BTreeSet::new();
        for tz in 0..tz_n {
            for tx in 0..tx_n {
                let (x, z) = tract_middle(tx, tz);
                let i = g.get_tract_by_world_pos(x, z);
                assert!(i < g.tracts.len(), "{cx}x{cz}: tract ({tx}, {tz}) at {i} of {}", g.tracts.len());
                assert!(seen.insert(i), "{cx}x{cz}: tract ({tx}, {tz}) shares list {i}");
            }
        }
    }
}

/// Behaviour: the exclusion search around a point deep in a city deeper than wide covers the tract rows around the
/// point.
/// Why: the search clipped z to the city's x size, so on a 384 x 640 city a point at z = 9000 m searched nothing (or
/// only the row at z = 6144 m) and a generator's exclusion radius never saw its neighbours there.
#[test]
fn the_exclusion_search_reaches_the_far_rows_of_a_deep_city() {
    let g = grid(384, 640);
    ctx().set_city(Some(Rc::new(SizedCity(384.0 * 16.0, 640.0 * 16.0)) as Rc<dyn CityInterface>));
    let mut rect = GridRect::<u8>::default();
    g.get_grid_bounds(&Vector3 { x: 1000.0, y: 0.0, z: 9000.0 }, 100.0, &mut rect);
    ctx().set_city(None);
    assert_eq!((rect.x1, rect.x2), (7, 8));
    assert_eq!((rect.y1, rect.y2), (69, 71));
}

/// Behaviour: the exclusion check reads, for every tract of a giant city, an index inside the grid, the list of
/// that very tract; on the original's square cities it keeps reading the tract mirrored across the diagonal.
/// Why: the check builds its index as `(x << shift) + z`, the transpose of every other index of the grid. Harmless
/// in bounds on a square grid (and kept there), on a 768 x 512 city it would read past the grid's 64 rows.
#[test]
fn the_exclusion_check_reads_the_tract_itself_on_a_large_city() {
    let g = grid(768, 512);
    for (tx, tz) in [(0u8, 0u8), (95, 0), (0, 63), (95, 63), (40, 20)] {
        let (x, z) = tract_middle(u32::from(tx), u32::from(tz));
        assert_eq!(g.exclusion_tract_index(tx, tz), g.get_tract_by_world_pos(x, z), "tract ({tx}, {tz})");
    }
    let g = grid(256, 256);
    assert_eq!(g.exclusion_tract_index(3, 5), (3 << 5) + 5);
    assert_eq!(g.exclusion_tract_index(200, 200), (31 << 5) + 31);
}
