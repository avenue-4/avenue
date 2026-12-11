//! This exists only in Avenue: how the cities of the region meet along their shared edges.
//!
//! Every city's save holds its own copy of the vertices on each edge it shares with a neighbour. Where the copies
//! agree within [`SEAM_MATCH_EPS_M`](av_terrain::ste_terrain::SEAM_MATCH_EPS_M) they are one vertex: the seam's owner keeps its altitude and the other city
//! takes it, so the two meshes meet exactly; and each side's apron holds the other city's first vertex row past the
//! seam, so both light the seam as one terrain would. The open city owns every seam it touches (its altitudes are
//! never changed); between two other cities the one with the smaller region `(y, x)` owns it. Where the copies
//! disagree, the two saves really differ: nothing is moved or blended there, and the step stays as saved.

use av_terrain::terrain::{TerrainApron, connected_beyond_row, seam_connects};

/// Metres between two vertices of a city's grid.
const CELL_M: f32 = 16.0;

/// One city's vertex altitudes, placed in the open city's world.
#[derive(Clone, Copy, Debug)]
pub struct CityHeights<'a> {
    /// The city's origin in the open city's world, metres along X and Z.
    pub origin_m: [f32; 2],
    /// Vertices along X and Z.
    pub vx: u32,
    pub vz: u32,
    /// One altitude per vertex, row by row (`vx * z + x`).
    pub altitudes: &'a [f32],
    /// Whether this is the open city, which owns every seam it touches.
    pub active: bool,
}

impl CityHeights<'_> {
    /// The city's origin in vertices of the open city's world.
    fn origin(&self) -> [i64; 2] {
        self.origin_m.map(|m| (m / CELL_M).round() as i64)
    }

    /// The altitude of world vertex `(gx, gz)` when the city holds that vertex.
    fn at(&self, gx: i64, gz: i64) -> Option<f32> {
        let [ox, oz] = self.origin();
        let (x, z) = (gx - ox, gz - oz);
        if !(0..i64::from(self.vx)).contains(&x) || !(0..i64::from(self.vz)).contains(&z) {
            return None;
        }
        self.altitudes.get(usize::try_from(z * i64::from(self.vx) + x).ok()?).copied()
    }

    /// The city's rank as a seam owner, lowest first: the open city, then the smaller region `(y, x)`.
    fn owner_rank(&self) -> (bool, i64, i64) {
        let [ox, oz] = self.origin();
        (!self.active, oz, ox)
    }

    /// Whether the two cities' grids share at least one vertex (an edge or a corner).
    #[must_use]
    pub fn touches(&self, other: &CityHeights<'_>) -> bool {
        let ([ax, az], [bx, bz]) = (self.origin(), other.origin());
        let overlap = |a: i64, an: u32, b: i64, bn: u32| a <= b + i64::from(bn) - 1 && b <= a + i64::from(an) - 1;
        overlap(ax, self.vx, bx, other.vx) && overlap(az, self.vz, bz, other.vz)
    }
}

/// A neighbouring city's grid as the seam code needs it: the four sides of a terrain, each with the world position
/// of its `i`-th seam vertex and of the vertex one step outside.
struct Side {
    /// The seam vertex `i` in local grid coordinates.
    seam: fn(i64, i64, i64) -> (i64, i64),
    /// The step from a seam vertex to the vertex just outside.
    out: (i64, i64),
    /// How many vertices the side has: along Z for west and east, along X for north and south.
    along_x: bool,
}

/// The sides in [`TerrainApron`] field order: west, north, east, south.
const SIDES: [Side; 4] = [
    Side { seam: |i, _, _| (0, i), out: (-1, 0), along_x: false },
    Side { seam: |i, _, _| (i, 0), out: (0, -1), along_x: true },
    Side { seam: |i, vx, _| (vx - 1, i), out: (1, 0), along_x: false },
    Side { seam: |i, _, vz| (i, vz - 1), out: (0, 1), along_x: true },
];

/// The apron of `city` from `others`: per side, the first vertex row of the neighbour across past the seam, kept
/// where the two copies of the seam vertex connect. `None` when no side has anything usable.
#[must_use]
pub fn apron(city: &CityHeights<'_>, others: &[CityHeights<'_>]) -> Option<TerrainApron> {
    let [ox, oz] = city.origin();
    let (vx, vz) = (i64::from(city.vx), i64::from(city.vz));
    let mut neighbours: Vec<&CityHeights<'_>> = others.iter().filter(|o| city.touches(o)).collect();
    neighbours.sort_by_key(|o| o.owner_rank());
    let rows: Vec<Vec<f32>> = SIDES
        .iter()
        .map(|side| {
            let n = if side.along_x { vx } else { vz };
            let (mut own, mut seam, mut beyond) = (Vec::new(), Vec::new(), Vec::new());
            for i in 0..n {
                let (x, z) = (side.seam)(i, vx, vz);
                let (gx, gz) = (ox + x, oz + z);
                let (bx, bz) = (gx + side.out.0, gz + side.out.1);
                let across = neighbours.iter().find_map(|o| Some((o.at(gx, gz)?, o.at(bx, bz)?)));
                own.push(city.at(gx, gz).unwrap_or(f32::NAN));
                seam.push(across.map_or(f32::NAN, |(s, _)| s));
                beyond.push(across.map_or(f32::NAN, |(_, b)| b));
            }
            connected_beyond_row(&own, &seam, &beyond)
        })
        .collect();
    let [west, north, east, south] = <[Vec<f32>; 4]>::try_from(rows).ok()?;
    let apron = TerrainApron { west, north, east, south };
    (!apron.is_empty()).then_some(apron)
}

/// `tile`'s altitudes with every edge vertex it shares with a higher-ranked owner set to the owner's altitude where
/// the two copies connect (the open city's first, then the smaller region `(y, x)`); everything else as saved.
/// Answers the altitudes and how many vertices moved (each by at most [`SEAM_MATCH_EPS_M`](av_terrain::ste_terrain::SEAM_MATCH_EPS_M)).
#[must_use]
pub fn register_to_owners(tile: &CityHeights<'_>, others: &[CityHeights<'_>]) -> (Vec<f32>, usize) {
    let mut altitudes = tile.altitudes.to_vec();
    let mut owners: Vec<&CityHeights<'_>> =
        others.iter().filter(|o| tile.touches(o) && o.owner_rank() < tile.owner_rank()).collect();
    owners.sort_by_key(|o| o.owner_rank());
    let [ox, oz] = tile.origin();
    let (vx, vz) = (i64::from(tile.vx), i64::from(tile.vz));
    let mut moved = 0;
    for z in 0..vz {
        for x in 0..vx {
            if x != 0 && x != vx - 1 && z != 0 && z != vz - 1 {
                continue;
            }
            let Ok(i) = usize::try_from(z * vx + x) else { continue };
            let Some(&own) = altitudes.get(i) else { continue };
            let owner = owners.iter().find_map(|o| o.at(ox + x, oz + z).filter(|&h| seam_connects(own, h)));
            if let Some(h) = owner.filter(|h| h.to_bits() != own.to_bits()) {
                altitudes[i] = h;
                moved += 1;
            }
        }
    }
    (altitudes, moved)
}

/// Per side of `city`, in the terrain view's walk order (0 south with X rising, 1 east with Z falling, 2 north with
/// X falling, 3 west with Z rising), one bit per walk cell (64 to a word) where `city`'s edge stands above the city
/// across by more than the seam tolerance at either end of the cell: there the two saves really differ, and `city`
/// draws its cross-section wall so the step shows its face. The lower side draws nothing; a connected cell, and a
/// cell with no city across, has no bit.
#[must_use]
pub fn step_walls(city: &CityHeights<'_>, others: &[CityHeights<'_>]) -> [Vec<u64>; 4] {
    let [ox, oz] = city.origin();
    let (vx, vz) = (i64::from(city.vx), i64::from(city.vz));
    let neighbours: Vec<&CityHeights<'_>> = others.iter().filter(|o| city.touches(o)).collect();
    std::array::from_fn(|side| {
        let (count, walk, out): (i64, &dyn Fn(i64) -> (i64, i64), (i64, i64)) = match side {
            0 => (vx, &|i| (i, vz - 1), (0, 1)),
            1 => (vz, &|i| (vx - 1, vz - 1 - i), (1, 0)),
            2 => (vx, &|i| (vx - 1 - i, 0), (0, -1)),
            _ => (vz, &|i| (0, i), (-1, 0)),
        };
        let stepped_down: Vec<bool> = (0..count)
            .map(|i| {
                let (x, z) = walk(i);
                let (gx, gz) = (ox + x, oz + z);
                let Some(own) = city.at(gx, gz) else { return false };
                neighbours.iter().any(|o| {
                    o.at(gx + out.0, gz + out.1).is_some()
                        && o.at(gx, gz).is_some_and(|theirs| own > theirs && !seam_connects(own, theirs))
                })
            })
            .collect();
        let cells = usize::try_from(count - 1).unwrap_or(0);
        let mut bits = vec![0u64; cells.div_ceil(64)];
        for cell in (0..cells).filter(|&c| stepped_down[c] || stepped_down[c + 1]) {
            bits[cell / 64] |= 1u64 << (cell % 64);
        }
        if bits.iter().all(|&w| w == 0) { Vec::new() } else { bits }
    })
}

/// A neighbouring city ready to be built: its altitudes registered to the seams' owners, its apron and the cells
/// where it steps down to a city across ([`step_walls`]).
pub struct Stitched {
    pub altitudes: Vec<f32>,
    pub apron: Option<TerrainApron>,
    pub step_walls: [Vec<u64>; 4],
}

/// Stitches `tile` to every city in `others` it touches (the open city among them when it is drawn):
/// [`register_to_owners`], then the [`apron`] and the [`step_walls`] of the registered tile.
#[must_use]
pub fn stitch_tile(tile: &CityHeights<'_>, others: &[CityHeights<'_>]) -> Stitched {
    let (altitudes, _) = register_to_owners(tile, others);
    let registered = CityHeights { altitudes: &altitudes, ..*tile };
    let apron = apron(&registered, others);
    let step_walls = step_walls(&registered, others);
    Stitched { altitudes, apron, step_walls }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `vx` x `vz` city at `origin` (vertices of the open city's world) with `f(gx, gz)` at each world vertex.
    fn grid(origin: [i64; 2], vx: u32, vz: u32, f: &dyn Fn(i64, i64) -> f32) -> Vec<f32> {
        (0..i64::from(vz))
            .flat_map(|z| (0..i64::from(vx)).map(move |x| (x, z)))
            .map(|(x, z)| f(origin[0] + x, origin[1] + z))
            .collect()
    }

    fn land(gx: i64, gz: i64) -> f32 {
        250.0 + (gx as f32 * 0.37).sin() * 9.0 + (gz as f32 * 0.21).cos() * 5.0
    }

    fn city(origin: [i64; 2], vx: u32, vz: u32, altitudes: &[f32], active: bool) -> CityHeights<'_> {
        CityHeights { origin_m: [origin[0] as f32 * CELL_M, origin[1] as f32 * CELL_M], vx, vz, altitudes, active }
    }

    /// Behaviour: a neighbour whose edge agrees with the open city's within the seam tolerance ends up with exactly
    /// the open city's altitudes along their shared edge; a vertex where the two saves really differ keeps its own
    /// altitude, and the open city's altitudes are never touched. Why: an edge that agrees is one vertex and must meet
    /// without pinholes or spikes, while a real step between two saves is drawn as it is, never bent.
    #[test]
    fn connected_edge_heights_equal_the_active_city() {
        let active = grid([0, 0], 9, 9, &land);
        let mut east = grid([8, 0], 9, 9, &|x, z| land(x, z) + if x == 8 { 0.06 } else { 0.0 });
        east[4 * 9] += 3.0;
        let a = city([0, 0], 9, 9, &active, true);
        let t = city([8, 0], 9, 9, &east, false);
        let (registered, moved) = register_to_owners(&t, &[a]);
        assert_eq!(moved, 8);
        for z in 0..9usize {
            let own = registered[z * 9];
            if z == 4 {
                assert_eq!(own.to_bits(), east[4 * 9].to_bits(), "the real step stays");
            } else {
                assert_eq!(own.to_bits(), active[z * 9 + 8].to_bits(), "edge vertex z={z}");
            }
        }
        assert_eq!(registered[9 + 1].to_bits(), east[9 + 1].to_bits(), "inner vertices stay");
        let (unchanged, moved) = register_to_owners(&a, &[t]);
        assert_eq!((moved, unchanged), (0, active.clone()), "the open city owns its edges");
    }

    /// Behaviour: between two neighbours the one with the smaller region `(y, x)` owns the seam, also when the open
    /// city is not among them. Why: both sides must agree on one altitude without knowing the order they arrive in.
    #[test]
    fn neighbour_seam_owner_is_the_smaller_y_x() {
        let north = grid([0, -8], 9, 9, &land);
        let south = grid([0, 0], 9, 9, &|x, z| land(x, z) + if z == 0 { -0.04 } else { 0.0 });
        let n = city([0, -8], 9, 9, &north, false);
        let s = city([0, 0], 9, 9, &south, false);
        let (south_registered, moved) = register_to_owners(&s, &[n]);
        assert_eq!(moved, 9);
        assert_eq!(&south_registered[..9], &north[8 * 9..]);
        assert_eq!(register_to_owners(&n, &[s]).1, 0);
    }

    /// Behaviour: each side's apron holds the neighbour's vertex row just past the seam where the seam connects, and
    /// nothing where it steps or where no city lies across; both cities of a seam build the apron the other's grid
    /// implies. Why: the edge normals blend only across seams that really are one landscape.
    #[test]
    fn apron_rows_come_from_the_city_across() {
        let active = grid([0, 0], 9, 9, &land);
        let mut west = grid([-8, 0], 9, 9, &land);
        west[2 * 9 + 8] += 5.0;
        let a = city([0, 0], 9, 9, &active, true);
        let w = city([-8, 0], 9, 9, &west, false);
        let apron = apron(&a, &[w]).expect("the west seam connects");
        assert!(apron.north.iter().chain(&apron.east).chain(&apron.south).all(|h| h.is_nan()));
        for z in 0..9 {
            let want = if z == 2 { f32::NAN } else { land(-1, z) };
            assert_eq!(apron.west[z as usize].to_bits(), want.to_bits(), "west z={z}");
        }
        let stitched = stitch_tile(&w, &[a]);
        let east = stitched.apron.expect("the tile sees the open city").east;
        for z in 0..9 {
            let want = if z == 2 { f32::NAN } else { land(1, z) };
            assert_eq!(east[z as usize].to_bits(), want.to_bits(), "east z={z}");
        }
        assert!(super::apron(&a, &[]).is_none());
    }

    /// Behaviour: along an edge two cities share, where the west city's save stands 6 m above the east city's on
    /// part of the edge, the west city walls exactly the cells touching a stepped vertex on its east side (walked
    /// with Z falling), the lower east city walls none, and edges with no city across or that connect have no bit.
    /// Why: a real step between two saves is shown as it is, with the higher city's cliff face, never as a crack to
    /// the void below and never by bending either save.
    #[test]
    fn a_real_step_gets_a_wall_on_the_higher_side_only() {
        let (vx, vz) = (9u32, 9u32);
        let west_alt =
            grid([0, 0], vx, vz, &|gx, gz| if gx == 8 && gz >= 5 { land(gx, gz) + 6.0 } else { land(gx, gz) });
        let east_alt = grid([8, 0], vx, vz, &land);
        let west = city([0, 0], vx, vz, &west_alt, true);
        let east = city([8, 0], vx, vz, &east_alt, false);
        let walls = step_walls(&west, &[east]);
        // East side walk i is z = 8 - i: z = 5..=8 are stepped, so walk vertices 0..=3 and the cells 0..=3 that
        // touch them.
        assert_eq!(walls[1], vec![0b1111]);
        assert!(walls[0].is_empty() && walls[2].is_empty() && walls[3].is_empty());
        let lower = step_walls(&east, &[west]);
        assert!(lower.iter().all(Vec::is_empty), "the lower side draws no wall: {lower:?}");
        let flat = grid([0, 0], vx, vz, &land);
        let joined = step_walls(&city([0, 0], vx, vz, &flat, true), &[east]);
        assert!(joined.iter().all(Vec::is_empty), "a connected edge has no wall");
        assert_eq!(stitch_tile(&east, &[west]).step_walls, lower);
    }
}
