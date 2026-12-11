//! The parts of `FreeType` 2.0.4 that decide how the game's glyphs look,
//! ported from its sources and checked against the copy linked into the
//! executable (`orig_runner`). `FreeType` 2.13 (freetype-rs) only parses
//! Type 1 font programs.

pub mod calc;
pub mod face;
pub mod grays;
pub mod outline;
mod psnames;
pub mod qsort;
pub mod raster;
pub mod truetype;
pub mod type1;

pub use face::{BitmapGlyph, Face, Glyph, glyph_to_bitmap};
pub use outline::{BBox, Matrix, Outline, Vector};
