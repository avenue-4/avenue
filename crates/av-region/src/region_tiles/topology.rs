//! How the cities of a region touch each other: which edge segments are the outer boundary of the whole region
//! (they get a cross-section wall) and which are seams between two cities (they get none).

use std::collections::HashMap;

use crate::backdrop::CityRect;

/// Index of a tile in [`RegionTopology::tiles`].
pub type TileId = usize;

/// Metres per region cell.
const REGION_CELL_M: f32 = 1024.0;

/// One city of the region as seen from the active city.
#[derive(Clone, Debug, PartialEq)]
pub struct Neighbor {
    pub tile: TileId,
    /// World offset `(x, z)` in metres of this city's origin relative to the active city's origin.
    pub offset_m: [f32; 2],
    /// Where the city's texture mapping continues the active city's: the same point as `offset_m`.
    pub uv_shift: [f32; 2],
    /// Per side of the active city (same side order as the wall mask), the segments this city covers across the
    /// seam. All zero when it does not touch the active city.
    pub active_contact: [u64; 4],
    /// Distance in region cells between the two city centres; the load order is ascending in this.
    pub distance: f32,
}

/// The shape of a whole region: every city (established or not), the cell each one covers, and the outer bounds.
///
/// Sides are numbered as the terrain view numbers them: 0 south (walk x ascending), 1 east (z descending),
/// 2 north (x descending), 3 west (z ascending). Bit `k` of a side's mask is the `k`-th 64-cell segment, which is
/// the `k`-th region cell along the side in walk order.
#[derive(Clone, Debug)]
pub struct RegionTopology {
    pub active: TileId,
    pub tiles: Vec<CityRect>,
    cover: HashMap<(i32, i32), TileId>,
    /// `(x, y, w, h)` in region cells of the smallest rectangle holding every city.
    pub bounds: (i32, i32, i32, i32),
}

impl RegionTopology {
    /// Builds the topology from every city of the region and the active city's rectangle `(x, y, w, h)`.
    /// Cities with an empty rectangle are ignored. If no city has exactly the active rectangle, the active city is
    /// added as a tile with an empty path.
    pub fn new(cities: &[CityRect], active: (i32, i32, i32, i32)) -> Self {
        let mut tiles: Vec<CityRect> = cities.iter().filter(|c| c.w > 0 && c.h > 0).cloned().collect();
        let active_id = match tiles.iter().position(|c| (c.x, c.y, c.w, c.h) == active) {
            Some(i) => i,
            None => {
                tiles.push(CityRect { path: Default::default(), x: active.0, y: active.1, w: active.2, h: active.3 });
                tiles.len() - 1
            }
        };
        let mut cover = HashMap::new();
        for (id, t) in tiles.iter().enumerate() {
            for cy in t.y..t.y + t.h {
                for cx in t.x..t.x + t.w {
                    cover.entry((cx, cy)).or_insert(id);
                }
            }
        }
        let min_x = tiles.iter().map(|t| t.x).min().unwrap_or(0);
        let min_y = tiles.iter().map(|t| t.y).min().unwrap_or(0);
        let max_x = tiles.iter().map(|t| t.x + t.w).max().unwrap_or(0);
        let max_y = tiles.iter().map(|t| t.y + t.h).max().unwrap_or(0);
        Self { active: active_id, tiles, cover, bounds: (min_x, min_y, max_x - min_x, max_y - min_y) }
    }

    /// The region cell across side `side` of tile `t` at segment `k`, in walk order.
    fn across(&self, t: TileId, side: usize, k: i32) -> (i32, i32) {
        let r = &self.tiles[t];
        match side {
            0 => (r.x + k, r.y + r.h),
            1 => (r.x + r.w, r.y + r.h - 1 - k),
            2 => (r.x + r.w - 1 - k, r.y - 1),
            _ => (r.x - 1, r.y + k),
        }
    }

    /// How many segments side `side` of tile `t` has.
    fn segments(&self, t: TileId, side: usize) -> i32 {
        let r = &self.tiles[t];
        if side % 2 == 0 { r.w } else { r.h }
    }

    /// Segment bits per side: set where no city of the region lies across the segment, so the cross-section wall
    /// is drawn there. Clear where another city borders it, so the seam is open. Same layout as the terrain
    /// view's wall mask (`EdgeWallMask::segments`).
    pub fn edge_mask(&self, t: TileId) -> [u64; 4] {
        let mut out = [0u64; 4];
        for (side, bits) in out.iter_mut().enumerate() {
            for k in 0..self.segments(t, side).min(64) {
                if !self.cover.contains_key(&self.across(t, side, k)) {
                    *bits |= 1 << k;
                }
            }
        }
        out
    }

    /// Offset in metres `(x, z)` of tile `t`'s origin from the active city's origin.
    pub fn offset_m(&self, t: TileId) -> [f32; 2] {
        let (a, r) = (&self.tiles[self.active], &self.tiles[t]);
        [(r.x - a.x) as f32 * REGION_CELL_M, (r.y - a.y) as f32 * REGION_CELL_M]
    }

    /// Whole region bounds in metres relative to the active origin: `[min_x, min_z, max_x, max_z]`.
    pub fn bounds_m(&self) -> [f32; 4] {
        let a = &self.tiles[self.active];
        let (x, y, w, h) = self.bounds;
        [
            (x - a.x) as f32 * REGION_CELL_M,
            (y - a.y) as f32 * REGION_CELL_M,
            (x + w - a.x) as f32 * REGION_CELL_M,
            (y + h - a.y) as f32 * REGION_CELL_M,
        ]
    }

    /// Every city except the active one, closest centre first (ties by `(y, x)`). The whole region is eligible.
    pub fn neighbors(&self) -> Vec<Neighbor> {
        let a = &self.tiles[self.active];
        let centre = |r: &CityRect| (r.x as f32 + r.w as f32 * 0.5, r.y as f32 + r.h as f32 * 0.5);
        let (acx, acy) = centre(a);
        let mut contact = vec![[0u64; 4]; self.tiles.len()];
        for side in 0..4 {
            for k in 0..self.segments(self.active, side).min(64) {
                if let Some(&id) = self.cover.get(&self.across(self.active, side, k)) {
                    contact[id][side] |= 1 << k;
                }
            }
        }
        let mut out: Vec<Neighbor> = self
            .tiles
            .iter()
            .enumerate()
            .filter(|(id, _)| *id != self.active)
            .map(|(id, r)| {
                let (cx, cy) = centre(r);
                let offset_m = self.offset_m(id);
                Neighbor {
                    tile: id,
                    offset_m,
                    uv_shift: offset_m,
                    active_contact: contact[id],
                    distance: ((cx - acx).powi(2) + (cy - acy).powi(2)).sqrt(),
                }
            })
            .collect();
        out.sort_by(|p, q| {
            p.distance.total_cmp(&q.distance).then_with(|| {
                (self.tiles[p.tile].y, self.tiles[p.tile].x).cmp(&(self.tiles[q.tile].y, self.tiles[q.tile].x))
            })
        });
        out
    }

    /// The tile covering region cell `(x, y)`, if any.
    pub fn tile_at(&self, x: i32, y: i32) -> Option<TileId> {
        self.cover.get(&(x, y)).copied()
    }

    /// Which of two touching tiles owns their shared seam: the active city first, then the smaller `(y, x)`.
    pub fn edge_owner(&self, a: TileId, b: TileId) -> TileId {
        if a == self.active || b == self.active {
            return self.active;
        }
        let key = |t: TileId| (self.tiles[t].y, self.tiles[t].x);
        if key(a) <= key(b) { a } else { b }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn city(x: i32, y: i32, w: i32, h: i32) -> CityRect {
        CityRect { path: format!("c{x}_{y}.sc4").into(), x, y, w, h }
    }

    fn bits(n: u32) -> u64 {
        (1u64 << n) - 1
    }

    /// Behaviour: only the outer boundary of the whole region is walled. Why: an internal seam must read as
    /// continuous landscape, and the region edge must keep the cross-section the original draws.
    #[test]
    fn topology_edge_masks() {
        // 3x3 large (4x4 region cells each).
        let cities: Vec<CityRect> = (0..3).flat_map(|j| (0..3).map(move |i| city(i * 4, j * 4, 4, 4))).collect();
        let centre = cities.iter().position(|c| (c.x, c.y) == (4, 4)).unwrap();
        let corner = cities.iter().position(|c| (c.x, c.y) == (0, 0)).unwrap();
        let topo = RegionTopology::new(&cities, (4, 4, 4, 4));
        assert_eq!(topo.active, centre);
        assert_eq!(topo.edge_mask(centre), [0; 4]);
        // The north-west corner: north (side 2) and west (side 3) are outer; south and east border cities.
        assert_eq!(topo.edge_mask(corner), [0, 0, bits(4), bits(4)]);
        assert_eq!(topo.bounds, (0, 0, 12, 12));

        // A large city with one medium (2 cells) on its east side and the other medium missing.
        let cities = [city(0, 0, 4, 4), city(4, 0, 2, 2)];
        let topo = RegionTopology::new(&cities, (0, 0, 4, 4));
        let east = topo.edge_mask(0)[1];
        // East walks z descending: segments 0,1 are rows 3,2 (uncovered), 2,3 are rows 1,0 (covered).
        assert_eq!(east, 0b0011);

        // A single isolated city is walled on all four sides.
        let topo = RegionTopology::new(&[city(7, 3, 2, 2)], (7, 3, 2, 2));
        assert_eq!(topo.edge_mask(0), [bits(2); 4]);
    }

    /// Behaviour: unestablished and distant tiles are all neighbours, closest first, with metre offsets. Why:
    /// the whole region is drawn, so nothing is capped to a ring.
    #[test]
    fn neighbours_cover_the_whole_region_closest_first() {
        let cities = [city(0, 0, 1, 1), city(1, 0, 1, 1), city(5, 0, 1, 1), city(0, 2, 1, 1)];
        let topo = RegionTopology::new(&cities, (0, 0, 1, 1));
        let n = topo.neighbors();
        assert_eq!(n.iter().map(|n| n.tile).collect::<Vec<_>>(), vec![1, 3, 2]);
        assert_eq!(n[0].offset_m, [1024.0, 0.0]);
        assert_eq!(n[0].uv_shift, n[0].offset_m);
        assert_eq!(n[0].active_contact, [0, 1, 0, 0]);
        assert_eq!(n[1].active_contact, [0; 4]);
        assert_eq!(topo.bounds_m(), [0.0, 0.0, 6144.0, 3072.0]);
    }

    #[test]
    fn missing_active_city_is_added_and_owner_prefers_active() {
        let topo = RegionTopology::new(&[city(1, 0, 1, 1), city(2, 0, 1, 1)], (0, 0, 1, 1));
        assert_eq!(topo.tiles.len(), 3);
        assert_eq!(topo.active, 2);
        assert_eq!(topo.edge_owner(0, 1), 0);
        assert_eq!(topo.edge_owner(1, 2), 2);
        assert_eq!(topo.tile_at(1, 0), Some(0));
    }
}
