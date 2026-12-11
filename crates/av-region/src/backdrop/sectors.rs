//! Choosing the neighbours around the active city and grouping them into eight directional sectors.

use std::path::PathBuf;

/// A city's rectangle in region cells, with the save it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CityRect {
    pub path: PathBuf,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The eight compass sectors; north is the smaller region y.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sector {
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NorthWest,
}

impl Sector {
    pub const ALL: [Sector; 8] = [
        Sector::North,
        Sector::NorthEast,
        Sector::East,
        Sector::SouthEast,
        Sector::South,
        Sector::SouthWest,
        Sector::West,
        Sector::NorthWest,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// A selected neighbour: its city, where its origin sits relative to the active city's origin, and its sector.
#[derive(Clone, Debug, PartialEq)]
pub struct NeighborPlacement {
    pub city: CityRect,
    /// World offset in metres `(x, z)`; one region cell is 1024 m and north is z = 0.
    pub offset: [f32; 2],
    pub sector: Sector,
}

fn overlaps(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// The sector of the direction from the active city's centre to a neighbour's centre (both in region cells).
fn sector_of(dx: f32, dy: f32) -> Sector {
    // Angle clockwise from north (north = -y).
    let angle = dx.atan2(-dy).to_degrees();
    let idx = ((angle / 45.0).round() as i32).rem_euclid(8) as usize;
    Sector::ALL[idx]
}

/// Every city of any size whose rectangle touches the active rectangle grown by `ring` region cells, except the
/// active city itself (anything overlapping the active rectangle).
pub fn select_neighbors(active: (i32, i32, i32, i32), ring: i32, cities: &[CityRect]) -> Vec<NeighborPlacement> {
    let (ax, ay, aw, ah) = active;
    let grown = (ax - ring, ay - ring, aw + 2 * ring, ah + 2 * ring);
    let (acx, acy) = (ax as f32 + aw as f32 * 0.5, ay as f32 + ah as f32 * 0.5);
    cities
        .iter()
        .filter(|c| c.w > 0 && c.h > 0)
        .filter(|c| !overlaps(active, (c.x, c.y, c.w, c.h)))
        .filter(|c| overlaps(grown, (c.x, c.y, c.w, c.h)))
        .map(|c| {
            let (ccx, ccy) = (c.x as f32 + c.w as f32 * 0.5, c.y as f32 + c.h as f32 * 0.5);
            NeighborPlacement {
                city: c.clone(),
                offset: [(c.x - ax) as f32 * 1024.0, (c.y - ay) as f32 * 1024.0],
                sector: sector_of(ccx - acx, ccy - acy),
            }
        })
        .collect()
}

/// Buckets placements by sector (indexed by [`Sector::index`]).
pub fn group_into_sectors(placements: Vec<NeighborPlacement>) -> [Vec<NeighborPlacement>; 8] {
    let mut out: [Vec<NeighborPlacement>; 8] = Default::default();
    for p in placements {
        out[p.sector.index()].push(p);
    }
    out
}
