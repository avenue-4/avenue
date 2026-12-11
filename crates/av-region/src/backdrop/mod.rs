//! Read-only extraction of a neighbouring city's save into plain data, for drawing the world beyond the active
//! city's border.
//!
//! The extractor opens a `.sc4` file with ordinary buffered reads (never a memory map, because the game rewrites
//! saves in place), decompresses only the records it needs and returns a [`NeighborSnapshot`]. It touches no
//! global game state, so it can run on any background thread. Nothing in here assumes a city size: vertex counts
//! come from the terrain record and rectangles from the regional record, so 64, 128, 256 and 512 cell cities (and
//! mixed regions) all work.

mod bytes;
mod extract;
mod occupants;
mod sectors;
mod snapshot;
mod terrain;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_terrain;

pub(crate) use extract::object_header_len;
pub use extract::{ExtractError, ExtractOptions, extract_from_reader, extract_neighbor, extract_neighbor_cached};
pub use sectors::{CityRect, NeighborPlacement, Sector, group_into_sectors, select_neighbors};
pub use snapshot::{
    Building, ExemplarKey, Flora, LotBaseTexture, NeighborSnapshot, NetQuad, NetVertex, PrebuiltNet, Prop, RegionRect,
    TerrainGrid,
};
