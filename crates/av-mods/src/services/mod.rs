//! Engine services a mod reaches through narrow, checked doors: the files of the open region (sandboxed to the
//! region folder and the mod's staging folder) and the network cells of a city file, read for a mod's prepare step.

pub mod city_file;
pub mod region_files;

pub use city_file::{CITY_NETWORK_CELLS_MAX, CityFileError, CityFileReader, CityNetworkCell, network_cells_for};
pub use region_files::{
    BackupId, FileEntry, REGION_FILE_BYTES, RegionFileError, RegionFileService, RegionRoot, check_relative,
};
