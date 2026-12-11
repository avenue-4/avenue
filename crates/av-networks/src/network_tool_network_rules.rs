//! The module's load-time initialiser builds, in order:
//! 1. the shared header constants that every translation unit rebuilds (`L::k_zero/k_one`, the `L::kColor`* and kColorARGB8* colors, kPercentage*). These belong to their owning modules (av_scene3d, `av_iface::types`) and are not repeated here.
//! 2. `sAllMixedTypeSolutions`: an empty `std::map<std::pair<eNetworkType, eNetworkType>, std::unordered_map<...>>`, with its destructor registered to run at exit.
//!    Rust runs nothing at load time: the map is an empty `Default` static declared with the network tool type elsewhere, and its destructor is the drop glue.
