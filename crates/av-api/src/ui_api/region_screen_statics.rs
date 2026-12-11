//! Tunable values written by `ReadTunableValues` in the region screen and read by other modules: its erosion counts, read by the terrain erosion step (`DoErosion`), and `sBaseTerrainTypeHeight`, read by `GetBaseTerrainHeight`.
//! They start zeroed and are kept as shared statics so the writer and the readers in different crates see the same values. The game runs them on one thread.

use std::cell::Cell;

/// `mbReadTunables`, `kNumWaterErosionIterationsPerPlayerClick`, `kNumFlowStepsForGlobalWaterErosion` and `kNumSmoothingIterationsAfterWaterErosion` on the region screen, plus the two ints of `sBaseTerrainTypeHeight` that `ReadTunableValues` fills in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionScreenStatics {
    pub read_tunables: bool,
    pub erosion: [u32; 3],
    pub base_terrain_type_height: [i32; 2],
}

thread_local! {
    static STATICS: Cell<RegionScreenStatics> = const {
        Cell::new(RegionScreenStatics { read_tunables: false, erosion: [0; 3], base_terrain_type_height: [0; 2] })
    };
}

/// The statics as they are now.
pub fn region_screen_statics() -> RegionScreenStatics {
    STATICS.with(std::cell::Cell::get)
}

/// Stores the statics (`ReadTunableValues`' writes).
pub fn set_region_screen_statics(statics: RegionScreenStatics) {
    STATICS.with(|c| c.set(statics));
}
