//! Native mods: C-ABI libraries the launcher builds from source on the player's machine, listed in
//! [`NATIVE_INDEX_FILE`] with their hashes, checked and opened here. They never load in deterministic runs.

pub mod index;
pub mod instance;
pub mod loader;

pub use index::{
    Dropped, EntryProblem, IndexEntry, IndexError, NATIVE_ABI, NATIVE_INDEX_FILE, NATIVE_INDEX_FORMAT, NativeIndex,
    current_target_triple,
};
pub use instance::{AvBuf, DylibMod, NativeCallError, status};
pub use loader::{EXPORT_NATIVE_ABI, LoadError, load};
