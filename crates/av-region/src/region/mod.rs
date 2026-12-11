//! Nation, region and regional-city data, plus the reader for region-view thumbnails.
//! This is the read path the region screen uses to show a region's cities without loading them in full.

pub mod nation;
#[allow(clippy::module_inception, reason = "the public path region::region is part of the crate's API")]
pub mod region;
pub mod regional_city;
pub mod thumbnail;
