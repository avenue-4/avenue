//! `RefPack` (QFS) compression and decompression. The coder is [`avenue_dbpf::refpack`]; this module keeps the
//! engine's path to it.

pub use avenue_dbpf::refpack::*;

#[cfg(test)]
mod tests;
