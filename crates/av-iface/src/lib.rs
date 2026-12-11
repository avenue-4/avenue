//! av_iface: the old name of `av_api` (docs/ARCHITECTURE-TARGET.md §11.1, S1). Expand-then-contract:
//! every item, module and macro of av_api is re-exported here, so the crates that still write
//! `av_iface::...` compile unchanged. New code names `av_api`; the shim goes in S4.

pub use av_api::*;
