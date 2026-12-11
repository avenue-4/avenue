//! The safe-list type and its iterator live in `av_iface::safe_list`, because the lot manager's safe-lot iterator getter and the traffic simulator's desired-insertion-point lookup pass the iterator across crate boundaries.
//! Re-exported here so the module keeps its previous path.

pub use av_iface::safe_list::*;
