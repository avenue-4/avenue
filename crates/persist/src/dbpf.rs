//! The strict DBPF reader. The reader is [`avenue_dbpf::dbpf`]; this module keeps the engine's path to it.
//!
//! [`DBPF::read`] needs the header at offset 0 and never scans the file for an embedded header. The community-fix
//! loading path, which only applies an extension filter and the offset-0 check, is
//! [`crate::resource::PersistResourceManager::load_plugin_from_path`].

pub use avenue_dbpf::dbpf::*;

#[cfg(test)]
mod tests;
