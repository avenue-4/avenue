//! The region as the same engine draws it: which cities exist and how they touch ([`topology`]), and the raw
//! records a background thread reads from each city's save so the game thread can build a render-only tile from
//! them ([`source`]).

pub mod source;
pub mod topology;

pub use source::{
    ClassStream, MoistureGrid, TileSourceData, TileSourceError, read_tile_source, read_tile_source_cached,
};
pub use topology::{Neighbor, RegionTopology, TileId};
