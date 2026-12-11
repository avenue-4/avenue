//! The network cells of a city file, for a mod's prepare step. The engine knows how to read a city file; `av-mods`
//! does not and must not (it stays clear of the game's classes). So the engine hands the runtime a
//! [`CityFileReader`], and the runtime asks it for the cells of a city named by a path inside the region sandbox,
//! on the main thread, before a long job starts. The job then gets the cells in its input
//! ([`CityNetworkCell`] is `Wire`).

use std::path::Path;

use avenue_mod_api::Wire;
use avenue_mod_api::wire::WireError;

use super::region_files::{RegionFileError, RegionFileService, RegionRoot};

/// The most cells one city may give: a city of the engine's largest side (1024) has this many cells.
pub const CITY_NETWORK_CELLS_MAX: usize = 1024 * 1024;

/// One cell of a city's transport network, in neutral terms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CityNetworkCell {
    /// The cell, in city cells from the north-west corner.
    pub x: u32,
    pub z: u32,
    /// The network kind, as the game numbers it (road, rail, street, ...).
    pub network: u8,
    /// The cell's connections: bit 0 west, 1 north, 2 east, 3 south.
    pub edges: u8,
}

impl Wire for CityNetworkCell {
    fn encode(&self, out: &mut Vec<u8>) {
        self.x.encode(out);
        self.z.encode(out);
        self.network.encode(out);
        self.edges.encode(out);
    }

    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        Ok(CityNetworkCell {
            x: u32::decode(input)?,
            z: u32::decode(input)?,
            network: u8::decode(input)?,
            edges: u8::decode(input)?,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CityFileError {
    #[error("the city path is refused: {0}")]
    Path(#[from] RegionFileError),
    #[error("the city file could not be read: {0}")]
    Read(String),
    #[error("the city gave {cells} network cells, over the cap of {cap}")]
    TooMany { cells: usize, cap: usize },
}

/// What the engine supplies to read a city file's network.
pub trait CityFileReader {
    /// The network cells of the city file at `city` (an existing plain file inside the region).
    ///
    /// # Errors
    /// [`CityFileError::Read`] when the file is not a city file the engine can read.
    fn network_cells(&self, city: &Path) -> Result<Vec<CityNetworkCell>, CityFileError>;
}

/// The network cells of the region's city file `city` (a path relative to the region folder), read by `reader`
/// after the path passed the sandbox's checks; at most [`CITY_NETWORK_CELLS_MAX`].
///
/// # Errors
/// A refused path, a reader error, or more cells than the cap.
pub fn network_cells_for(
    service: &RegionFileService,
    reader: &dyn CityFileReader,
    city: &str,
) -> Result<Vec<CityNetworkCell>, CityFileError> {
    let path = service.checked_file(RegionRoot::Region, city)?;
    let cells = reader.network_cells(&path)?;
    if cells.len() > CITY_NETWORK_CELLS_MAX {
        return Err(CityFileError::TooMany { cells: cells.len(), cap: CITY_NETWORK_CELLS_MAX });
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use super::*;

    /// A reader that answers fixed cells and remembers which paths it was asked for.
    struct Cells {
        cells: Vec<CityNetworkCell>,
        asked: RefCell<Vec<PathBuf>>,
    }

    impl CityFileReader for Cells {
        fn network_cells(&self, city: &Path) -> Result<Vec<CityNetworkCell>, CityFileError> {
            self.asked.borrow_mut().push(city.to_path_buf());
            Ok(self.cells.clone())
        }
    }

    /// Behaviour: the engine's reader gets the checked path of a city file inside the region and its cells come
    /// back; a path out of the region, a missing file or a folder never reaches the reader, and too many cells are
    /// refused. The cells go into a job's input and come back the same.
    #[test]
    fn city_cells_come_from_a_checked_city_file() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let region = dir.path().join("region");
        std::fs::create_dir_all(region.join("maps")).expect("the region");
        std::fs::write(region.join("City - A.sc4"), b"city").expect("a city file");
        let service = RegionFileService::new(&region, &dir.path().join("staging"), 1 << 20).expect("the service");
        let cell = CityNetworkCell { x: 3, z: 4, network: 1, edges: 0b0101 };
        let reader = Cells { cells: vec![cell; 2], asked: RefCell::new(Vec::new()) };
        assert_eq!(network_cells_for(&service, &reader, "City - A.sc4").expect("read"), vec![cell; 2]);
        let canonical = region.canonicalize().expect("canonical").join("City - A.sc4");
        assert_eq!(*reader.asked.borrow(), vec![canonical]);
        for refused in ["../City - A.sc4", "/City - A.sc4", "missing.sc4", "maps"] {
            assert!(network_cells_for(&service, &reader, refused).is_err(), "{refused}");
        }
        assert_eq!(reader.asked.borrow().len(), 1, "no refused path reached the reader");

        let many = Cells { cells: vec![cell; CITY_NETWORK_CELLS_MAX + 1], asked: RefCell::new(Vec::new()) };
        assert!(matches!(
            network_cells_for(&service, &many, "City - A.sc4"),
            Err(CityFileError::TooMany { cap: CITY_NETWORK_CELLS_MAX, .. })
        ));

        let bytes = avenue_mod_api::wire::to_bytes(&vec![cell, CityNetworkCell::default()]);
        let mut input = bytes.as_slice();
        assert_eq!(Vec::<CityNetworkCell>::decode(&mut input), Ok(vec![cell, CityNetworkCell::default()]));
        assert!(input.is_empty());
    }
}
