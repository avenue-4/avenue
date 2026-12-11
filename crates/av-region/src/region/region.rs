//! Holds the region's settings from region.ini and the cached regional city records.
//! `init` loads the `[Regional Settings]` keys and reads one regional city record per `*.sc4` file, with the files sorted by name.
//! Also loads the city locations from `config.bmp` (falling back to the built-in default bitmap), checks overlaps when inserting a city, and answers `get_city_locations` and `get_bounding_rect`.
//! Cities that do not fit the location layout are moved to the download directory, except cities stamped as needing a mod, which stay in place.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::fs::File;
use std::io::BufReader;
use std::rc::Rc;

use persist::DBPF;

use super::regional_city::RegionalCity;

pub mod config_bitmap;
use config_bitmap::CityLocation;

/// The RegionalCity record type in a city save (the "region view"
/// subfile; group 0xca027ee1, instance 0 in the saves read by the test).
pub const REGIONAL_CITY_TYPE: u32 = 0xca027edb;
/// Group ID of regional city records, as a signed 32-bit value (-905806111).
pub const REGIONAL_CITY_GROUP: u32 = 0xca027ee1;

#[derive(Default)]
pub struct RegionData {
    pub directory: String,
    /// region.ini `[Regional Settings]` key/value pairs, in file order.
    pub settings: Vec<(String, String)>,
    pub cities: Vec<(String, Rc<RegionalCity>)>,
}

pub struct Region {
    pub data: RefCell<RegionData>,
}

/// Reads the regional-city record of the save at `path`.
pub fn read_regional_city(path: &str) -> Option<Rc<RegionalCity>> {
    let mut r = BufReader::new(File::open(path).ok()?);
    let dbpf = DBPF::read(&mut r).ok()?;
    let e = dbpf.entries.iter().find(|e| e.tgi.type_id == REGIONAL_CITY_TYPE)?.clone();
    let bytes = dbpf.read_entry(&mut r, &e).ok()?;
    let c = RegionalCity::new();
    c.read(&bytes).then_some(c)
}

impl Region {
    /// `new RegionImpl` from the nation.
    pub fn new() -> Rc<Region> {
        Rc::new(Region { data: RefCell::new(RegionData::default()) })
    }

    /// Loads the region from `directory`: reads the config first, then the cities.
    pub fn init(&self, directory: &str) -> bool {
        let ini = std::path::Path::new(directory).join("region.ini");
        let Ok(text) = std::fs::read_to_string(&ini) else { return false };
        let mut d = RegionData { directory: directory.to_string(), ..Default::default() };
        let mut in_section = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_section = line.eq_ignore_ascii_case("[Regional Settings]");
            } else if in_section && let Some((k, v)) = line.split_once('=') {
                d.settings.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let mut files: Vec<String> = std::fs::read_dir(directory).map_or_default(|it| {
            it.filter_map(std::result::Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sc4")))
                .filter_map(|p| p.to_str().map(str::to_string))
                .collect()
        });
        files.sort();
        for f in files {
            if let Some(c) = read_regional_city(&f) {
                d.cities.push((f, c));
            }
        }
        *self.data.borrow_mut() = d;
        true
    }

    /// region.ini `Name` (a string or `#0x...` text key).
    pub fn name(&self) -> Option<String> {
        self.data.borrow().settings.iter().find(|(k, _)| k == "Name").map(|(_, v)| v.clone())
    }

    /// The region's cities (RegionalCityInterface), in the port's load order.
    pub fn cities(&self) -> Vec<Rc<RegionalCity>> {
        self.data.borrow().cities.iter().map(|(_, c)| c.clone()).collect()
    }

    /// The save path of each city, parallel to `cities()`.
    pub fn city_paths(&self) -> Vec<String> {
        self.data.borrow().cities.iter().map(|(p, _)| p.clone()).collect()
    }
}

// Lives here rather than as `src/region.rs`, which would clash with `region/mod.rs`.

/// Salt `XORed` into `sRandom`'s seed. It is used alone when the julian day is 0.
pub const RANDOM_SEED_XOR: u32 = 0xac35_7af9;

/// `sRandom`: this module's random generator, seeded by the static initializer with the local time XOR [`RANDOM_SEED_XOR`].
/// Unlike the original game, if nothing seeded it, the first use seeds it from the wall clock. The seed is clock-based either
/// way.
static RANDOM: std::sync::Mutex<Option<framework::random::Random>> = std::sync::Mutex::new(None);

fn s_random_from_clock() -> framework::random::Random {
    framework::random::Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
        ::av_lib::lot_base_texture_occupant::local_now(),
        RANDOM_SEED_XOR,
    ))
    .game_static()
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut framework::random::Random) -> R) -> R {
    let mut g = RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(s_random_from_clock))
}

/// Replaces `sRandom` (tests fix the seed with it).
pub fn set_s_random(r: framework::random::Random) {
    *RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r.game_static());
}

/// Static initializer: seeds `sRandom` from the local time.
/// The date is built from month + 1, day, and year + 1900. A julian day of 0 gives the salt alone. Otherwise the seed is the seconds since julian day 0, as for any program-start generator ((julian day * 86400) + hour * 3600 + minute * 60 + second, in u32), XOR the salt.
pub fn region_static_init() {
    set_s_random(s_random_from_clock());
}

// ---------------------------------------------------------------------------------------------
// RegionImpl, the COM class (sheet R7-O0-05). `Region` above stays the read path the region
// view uses until LoadCityLocations/LoadCities/MoveOverflowCitiesToDownloadDirectory are ported.
// ---------------------------------------------------------------------------------------------

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::thread_state::THREAD_STATE;
use av_iface::*;
use framework::cast::*;
use framework::directory::DirectoryListing;
use framework::ini::IniFile;
use framework::libcxx::{LibcxxHash, UnorderedMap};

/// Name of the region config file.
pub const K_REGION_INI_FILENAME: &str = "region.ini";
/// Section name of the region settings in region.ini.
pub const K_REGION_KEY_SETTINGS: &str = "Regional Settings";
/// Key for the region's name entry.
pub const K_REGION_ENTRY_NAME: &str = "Name";
/// Key for the terrain type entry.
pub const K_REGION_ENTRY_TYPE: &str = "Terrain type";
/// Key for the water minimum entry.
pub const K_REGION_ENTRY_WATER_MIN: &str = "Water Min";
/// Key for the water maximum entry.
pub const K_REGION_ENTRY_WATER_MAX: &str = "Water Max";
/// File name of the region's config bitmap.
pub const K_REGION_CONFIG_BITMAP_FILENAME: &str = "config.bmp";
/// The default config bitmap instance `LoadCityLocations` falls back to (706675318).
pub const DEFAULT_CONFIG_BITMAP_INSTANCE: u32 = 0x2a1f_0276;
/// The color type `LoadCityLocations` asks the cSLBuffer (9).
pub const CONFIG_BITMAP_COLOR_TYPE: u32 = 9;
/// Localized-text group for region names written as `#hex`.
pub const REGION_NAME_TEXT_GROUP: u32 = 0x6a23_1eaa;
/// Type ID of the starter config.bmp records. Their group ID is 0x6a1eed2c.
pub const CONFIG_BITMAP_TYPE: u32 = 0x856d_dbac;
pub const CONFIG_BITMAP_GROUP: u32 = 0x6a1e_ed2c;
/// First instance ID of the starter config.bmp records.
pub const CONFIG_BITMAP_FIRST_INSTANCE: u32 = 0x6c35_68c4;
/// Tutorial city save record: type and group (`ResetTutorialCity`, 0x6a5b7b576a5b7bf5 at -0x88).
pub const TUTORIAL_CITY_TYPE: u32 = 0x6a5b_7bf5;
pub const TUTORIAL_CITY_GROUP: u32 = 0x6a5b_7b57;

/// Set by the first `init` call to record that static setup has run.
static STATIC_INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Cell hash: `((x & 0xf) << 4) | (y & 0xf)`, zero-extended to 32 bits. Used by `find`.
pub struct RegionalCellHashFunction;
impl LibcxxHash<GridPoint<i32>> for RegionalCellHashFunction {
    fn hash(p: &GridPoint<i32>) -> usize {
        ((((p.x & 0xf) << 4) | (p.y & 0xf)).cast_unsigned()) as usize
    }
}

/// A `AutoRefCount<RegionalCityInterface>*` of the cell map: `InsertCity` allocates one per city
/// and every cell of the city points to it (`ReloadCity` swaps the city for all of them).
pub type RegionalCityRef = Rc<RefCell<Option<Rc<dyn RegionalCityInterface>>>>;

/// Parses a hex `u32`: skips leading spaces, accepts an optional `0x`, and reads up to 8 hex digits.
/// A copy of `net::command_generator::rz_atou32_hex`, duplicated because this crate does not depend on `net`.
fn atou32_hex(s: &[u8]) -> u32 {
    let at = |i: usize| -> u8 { s.get(i).copied().unwrap_or(0) };
    let mut p = 0;
    while matches!(at(p), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    let skip = if at(p) == b'0' && (at(p + 1) | 0x20) == b'x' { 2 } else { 0 };
    let mut v = 0u32;
    let mut k = 0;
    loop {
        let c = at(p + skip + k);
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        v = v.wrapping_mul(16).wrapping_add(u32::from(d));
        k += 1;
        if skip + k >= (skip | 8) {
            break;
        }
    }
    v
}

/// Returns true if the file can be stat'ed and has the owner-write bit (`S_IWUSR`, 0x80) set.
/// The framework has no attribute API. This is the only attribute Shutdown needs.
fn file_user_writable(path: &str) -> bool {
    framework::os::user_writable(std::path::Path::new(path))
}

/// Sets the file's mode to 0600 (owner read and write) if the file exists. Group and other bits are dropped, so a region.ini at 0444 becomes 0600.
fn file_set_user_writable(path: &str) {
    if std::fs::metadata(path).is_ok() {
        framework::os::set_user_writable(std::path::Path::new(path));
    }
}

/// The nation's region directory, as a string: the app's nation (`get_nation`), then its region
/// directory.
fn nation_region_directory() -> String {
    let app = ctx().sc4();
    let nation = app.get_nation().expect("cISC4App::GetNation");
    nation.get_region_directory().as_str().to_string()
}

/// Deletes the region's files, region.ini and config.bmp, then removes the directory recursively.
/// The framework's directory removal is not recursive. A stray file such as macOS's .`DS_Store` would keep the directory, Shutdown would write region.ini back into it, and the deleted region would come back empty.
fn remove_region_files(dir: &str) {
    let ini = format!("{dir}{K_REGION_INI_FILENAME}");
    let bmp = format!("{dir}{K_REGION_CONFIG_BITMAP_FILENAME}");
    let _ = framework::file::DiskFile::delete(&ini);
    let _ = framework::file::DiskFile::delete(&bmp);
    super::nation::remove_directory_recursive(dir);
}

/// Region state: settings from region.ini and the cached city records.
pub struct RegionImpl {
    /// Whether initialization has finished. Cleared by shutdown.
    initialized: Cell<bool>,
    ref_count: framework::refcount::RefCount,
    /// The region's name, as a string.
    name: RefCell<EngineString>,
    /// The directory name, as a string, under the nation's region directory.
    directory_name: RefCell<EngineString>,
    /// The base terrain type, either 0 or 1 after `LoadConfig`.
    base_terrain_type: Cell<u32>,
    /// Lower water bound: `LoadConfig` and Shutdown use 4 bytes, `GetWaterPrefs` the low byte.
    water_min: Cell<u32>,
    /// Upper water bound, with the same widths as `water_min`.
    water_max: Cell<u32>,
    /// A list of regional cities, each held by a counted reference. Shutdown shuts them down.
    pub city_list: RefCell<Vec<Rc<dyn RegionalCityInterface>>>,
    /// City locations, as a vector of location records.
    locations: RefCell<Vec<Region_cLocation>>,
    /// This exists only in Avenue: the true extent of every giant location (a rule-raised size limit), whose size class in
    /// `locations` cannot say it. Empty with the mod off.
    giant_locations: RefCell<Vec<CityLocation>>,
    /// A map keyed by `GridPoint`<int>, with values that are counted references to regional cities,
    /// hashed with `RegionalCellHashFunction`, and a maximum load factor of 1.0.
    cells: RefCell<UnorderedMap<GridPoint<i32>, RegionalCityRef, RegionalCellHashFunction>>,
}

framework::concrete_slot!(RegionImpl);

/// Seam for reading regional city records. The class-object lookup for regional cities has no registered factory here, so it fails and the fallback is used: this crate's `RegionalCity` takes its place.
/// Installed once at app startup by the SL setup (see `avenue::sl`), together with the packed-file base hook for DB segments.
pub fn install_regional_city_class() {
    fn none() -> Option<Rc<dyn RegionalCityInterface>> {
        None
    }
    fn new_city() -> Rc<dyn RegionalCityInterface> {
        RegionalCity::new()
    }
    ::av_lib::load_save_help_extra::set_regional_city_class(Some(::av_lib::load_save_help_extra::RegionalCityClass {
        get_class_object: none,
        new_city,
    }));
}

/// Loads the cities of a directory into the given list.
type LoadCitiesFromDirectoryFn = fn(&RegionImpl, &mut Vec<Rc<dyn RegionalCityInterface>>, &str) -> bool;

/// Hooks for the free functions the region calls, from the load/save helpers and the framework's file helpers, plus the two calls `MoveCity` makes through the region's own dispatch (Shutdown and Init). Tests replace them.
#[derive(Clone, Copy)]
pub struct RegionSeams {
    /// Reads a regional city record from a path into the output. Returns success.
    pub read_regional_city: fn(&EngineString) -> Option<Rc<dyn RegionalCityInterface>>,
    /// Writes a regional city record to a path. Returns success.
    pub write_regional_city: fn(&EngineString, &Rc<dyn RegionalCityInterface>) -> bool,
    /// Creates a new city serial number.
    pub create_city_serial_number: fn() -> u32,
    /// Builds a city's save path from its name and a number, into the output string.
    pub save_path_for_city: fn(&EngineString, u32, &mut EngineString),
    /// Builds a city's save path from a name, a second string, and a number, into the output string.
    pub save_path_for_city_in: fn(&EngineString, &EngineString, u32, &mut EngineString),
    /// Replacement for the directory city loader. `load_cities` uses it when set.
    pub load_cities_from_directory: Option<LoadCitiesFromDirectoryFn>,
    /// Replaces the region's shutdown call in `MoveCity` when set (a subclass override).
    pub virtual_shutdown: Option<fn(&RegionImpl) -> bool>,
    /// Replaces the region's init call in `MoveCity` when set (a subclass override).
    pub virtual_init: Option<fn(&RegionImpl) -> bool>,
}

impl RegionSeams {
    /// The original's callees.
    pub const DEFAULT: RegionSeams = RegionSeams {
        read_regional_city: ::av_lib::load_save_help_extra::read_regional_city_path,
        write_regional_city: ::av_lib::load_save_help_extra::write_regional_city,
        create_city_serial_number: ::av_lib::load_save_help_extra::create_city_serial_number,
        save_path_for_city: ::av_lib::load_save_help_extra::create_save_path_for_city,
        save_path_for_city_in: ::av_lib::load_save_help_extra::create_save_path_for_city_in,
        load_cities_from_directory: None,
        virtual_shutdown: None,
        virtual_init: None,
    };
}

/// The seams in use on this thread.
pub fn region_seams() -> RegionSeams {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.region_seams))
}

/// Swaps the seams on this thread (tests).
pub fn set_region_seams(s: RegionSeams) {
    THREAD_STATE.with(|tls| tls.region_seams.set(s));
}

/// The record type of the mod records a city save carries (group 0, instance = the record key).
const MOD_RECORD_TYPE: u32 = 0x5c40_d001;
/// The record key of the compatibility stamp: the rotate-xor hash of `"avenue.compat"`.
const COMPAT_STAMP_KEY: u32 = {
    let name = b"avenue.compat";
    let mut key = 0u32;
    let mut i = 0;
    while i < name.len() {
        key = key.rotate_left(5) ^ name[i] as u32;
        i += 1;
    }
    key
};

/// True if the city save at `path` carries the compatibility stamp, meaning it was saved with a mod that changes the
/// save (for instance a custom city size) and must not be treated as a plain vanilla city.
/// An unreadable or malformed file has no stamp.
pub fn city_file_has_compat_stamp(path: &str) -> bool {
    let Ok(file) = File::open(path) else { return false };
    let Ok(dbpf) = DBPF::read(&mut BufReader::new(file)) else { return false };
    dbpf.entries
        .iter()
        .any(|e| e.tgi.type_id == MOD_RECORD_TYPE && e.tgi.group_id == 0 && e.tgi.instance_id == COMPAT_STAMP_KEY)
}

/// Copies a file. A source path containing `.DS_Store` is reported as copied (true) without copying anything.
/// Without `overwrite`, the copy fails if the source exists. The check tests the source, not the destination, and this quirk is kept as-is.
/// Otherwise the source is opened read-only and the destination write-only, created or truncated with mode 0600. Data is copied in 256 KiB blocks until a read returns 0 (true) or a read or write fails (false).
fn file_copy(src: &str, dst: &str, overwrite: bool) -> bool {
    use std::io::{Read, Write};
    if src.contains(".DS_Store") {
        return true;
    }
    if !overwrite && framework::file::DiskFile::exists(src) {
        return false;
    }
    let Ok(mut i) = std::fs::File::open(src) else { return false };
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let Ok(mut o) = opts.open(dst) else { return false };
    let mut buf = vec![0u8; 262144];
    loop {
        match i.read(&mut buf) {
            Err(_) => return false,
            Ok(0) => return true,
            Ok(n) => {
                if o.write_all(&buf[..n]).is_err() {
                    return false;
                }
            }
        }
    }
}

/// B0408: `path` when no file is there, else "<stem> (n).<ext>" with the first free n. The extension is the file
/// name's last dot on; a dot followed by a directory separator (`/` or `\`) belongs to a directory name.
fn free_download_path(path: &str) -> String {
    if !std::path::Path::new(path).exists() {
        return path.to_string();
    }
    let (stem, ext) = match path.rfind('.') {
        Some(i) if !path[i..].contains(['/', '\\']) => (&path[..i], &path[i..]),
        _ => (path, ""),
    };
    let mut n = 1u32;
    loop {
        let p = format!("{stem} ({n}){ext}");
        if !std::path::Path::new(&p).exists() {
            return p;
        }
        n += 1;
    }
}

/// B0408: both files exist and have the same length (the copy finished).
fn same_file_length(a: &str, b: &str) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len(),
        _ => false,
    }
}

/// Renames a file. Returns true if the rename succeeded.
fn file_rename(from: &str, to: &str) -> bool {
    std::fs::rename(from, to).is_ok()
}

/// Settles the save files `displace_cities_under` set aside: once the moved city has been renamed and read back the
/// backups are deleted, otherwise each one is renamed back (unless its name has been taken, in which case the backup
/// is kept) so no displaced city is lost.
fn finish_displaced_backups(backups: Vec<(String, String)>, moved: bool) {
    for (original, backup) in backups {
        if moved {
            let _ = std::fs::remove_file(&backup);
        } else if !std::path::Path::new(&original).exists() {
            let _ = std::fs::rename(&backup, &original);
        }
    }
}

impl RegionImpl {
    /// Creates an empty region: flags and count zero, empty strings and collections, terrain type 0, water minimum 60, and one further numeric field set to 100.
    pub fn new() -> Rc<RegionImpl> {
        {
            let rc = Rc::new(RegionImpl {
                initialized: Cell::new(false),
                ref_count: framework::refcount::RefCount::new(0),
                name: RefCell::new(EngineString::new()),
                directory_name: RefCell::new(EngineString::new()),
                base_terrain_type: Cell::new(0),
                water_min: Cell::new(60),
                water_max: Cell::new(100),
                city_list: RefCell::new(Vec::new()),
                locations: RefCell::new(Vec::new()),
                giant_locations: RefCell::new(Vec::new()),
                cells: RefCell::new(UnorderedMap::new()),
            });
            RegionImpl::publish_concrete(&rc);
            rc
        }
    }

    /// Tears down the region. The map's nodes are freed but not the ref-counted entries they point to, so the cities stay referenced. The vector is freed, the list releases each city, then the strings are dropped.
    pub fn destroy(&self) {
        self.cells.borrow_mut().clear();
        self.locations.borrow_mut().clear();
        self.giant_locations.borrow_mut().clear();
        self.clear_city_list();
        *self.directory_name.borrow_mut() = EngineString::new();
        *self.name.borrow_mut() = EngineString::new();
    }

    /// `__list_imp<AutoRefCount<RegionalCityInterface>>::clear`: each element's Release.
    fn clear_city_list(&self) {
        let list = std::mem::take(&mut *self.city_list.borrow_mut());
        for c in list {
            // Releases each element of the city list. Used by the region's teardown and by Shutdown.
            framework::refcount::release(&*c); // Drops this region's reference to the city.
        }
    }

    /// `regionDir + directoryName + '/'` (the `std::string` `LoadConfig`, Shutdown and Delete build).
    fn region_path(&self) -> String {
        format!("{}{}/", nation_region_directory(), self.directory_name.borrow().as_str())
    }

    /// The first value of the cell map (`fb0->f18`), as Shutdown and Delete pop them.
    fn first_cell_city(&self) -> Option<RegionalCityRef> {
        self.cells.borrow().iter().next().map(|(_, r)| r.clone())
    }

    /// The counted reference the cells hold for `city` (pointer identity), if any. A caller
    /// that got the city from `GetCity` holds this very autoref in the original.
    pub fn cell_ref_holding(&self, city: &Rc<dyn RegionalCityInterface>) -> Option<RegionalCityRef> {
        let cells = self.cells.borrow();
        let found = cells.iter().find(|(_, r)| r.borrow().as_ref().is_some_and(|x| Rc::ptr_eq(x, city)));
        found.map(|(_, r)| r.clone())
    }

    /// The AutoRefCount the cells hold for `city`, else a new one holding it (the caller's).
    fn city_ref_for(&self, city: Option<&Rc<dyn RegionalCityInterface>>) -> RegionalCityRef {
        if let Some(c) = city {
            if let Some(r) = self.cell_ref_holding(c) {
                return r;
            }
            // Adds a reference to the newly created city autoref; the insert and move paths both do this.
            framework::refcount::add_ref(&**c);
        }
        Rc::new(RefCell::new(city.cloned()))
    }

    /// After opening the ini file, reads the Name as a hex value; a nonzero value becomes the region name via a localized string lookup.
    /// Reads the terrain type when it is at most 1, and the water Min and Max when each is at most 254 (unsigned comparisons).
    pub fn load_config_from(&self, ini_path: &str) {
        // A missing file makes every ReadEntry/ReadNumber fail: nothing changes.
        let Ok(ini) = IniFile::from_file(ini_path) else { return };
        if let Some(v) = ini.read_entry(K_REGION_KEY_SETTINGS, K_REGION_ENTRY_NAME)
            && !v.is_empty()
        {
            let name = match v.strip_prefix('#') {
                Some(hex) => match atou32_hex(hex.as_bytes()) {
                    0 => v.to_string(),
                    // cSLString's Load failing leaves its string empty.
                    id => crate::app_statics::sl_string_load(REGION_NAME_TEXT_GROUP, id, true).unwrap_or_default(),
                },
                None => v.to_string(),
            };
            *self.name.borrow_mut() = EngineString::from_str(&name);
        }
        let read = |key: &str| {
            ini.has_entry(K_REGION_KEY_SETTINGS, key)
                .then(|| ini.read_number(K_REGION_KEY_SETTINGS, key, 0).cast_unsigned())
        };
        if let Some(n) = read(K_REGION_ENTRY_TYPE).filter(|&n| n <= 1) {
            self.base_terrain_type.set(n);
        }
        if let Some(n) = read(K_REGION_ENTRY_WATER_MIN).filter(|&n| n <= 254) {
            self.water_min.set(n);
        }
        if let Some(n) = read(K_REGION_ENTRY_WATER_MAX).filter(|&n| n <= 254) {
            self.water_max.set(n);
        }
    }

    /// Writes the region's name, terrain type, and water Min and Max (4-byte fields) to the ini; the file is saved when the ini object is dropped.
    pub fn save_config_to(&self, ini_path: &str) {
        let mut ini = IniFile::from_file(ini_path).unwrap_or_else(|_| {
            let mut i = IniFile::new();
            i.set_path(ini_path);
            i
        });
        ini.write_entry(K_REGION_KEY_SETTINGS, K_REGION_ENTRY_NAME, self.name.borrow().as_str());
        ini.write_number(K_REGION_KEY_SETTINGS, K_REGION_ENTRY_TYPE, self.base_terrain_type.get().cast_signed());
        ini.write_number(K_REGION_KEY_SETTINGS, K_REGION_ENTRY_WATER_MIN, self.water_min.get().cast_signed());
        ini.write_number(K_REGION_KEY_SETTINGS, K_REGION_ENTRY_WATER_MAX, self.water_max.get().cast_signed());
        let _ = ini.save();
    }

    /// Loads the region's `config.bmp` from its directory if it exists, as a color type 9 buffer. Otherwise a built-in default bitmap is used.
    /// The buffer is kept alive past the loader and passed to `parse_city_locations`.
    fn load_city_locations(&self) {
        let mut path = nation_region_directory();
        path.push_str(self.directory_name.borrow().as_str());
        path.push('/');
        path.push_str(K_REGION_CONFIG_BITMAP_FILENAME);
        let mut buffer = None;
        if framework::file::DiskFile::exists(&path) {
            // cSLBuffer(path, 9, false): av_lib's Load is a todo!, so the
            // avenue port of Load reads it (crate::app_statics::sl_buffer_load_path).
            let _ = CONFIG_BITMAP_COLOR_TYPE;
            buffer = crate::app_statics::sl_buffer_load_path(&path);
        }
        if buffer.is_none() {
            buffer = crate::app_statics::sl_buffer_load_key(
                CONFIG_BITMAP_TYPE,
                CONFIG_BITMAP_GROUP,
                DEFAULT_CONFIG_BITMAP_INSTANCE,
            );
        }
        if let Some(b) = buffer {
            self.parse_city_locations(&*b);
        }
    }

    /// Returns false if the directory does not exist. Otherwise lists its entries and, for each file whose extension is exactly `.sc4` (case-sensitive, dot included), reads the regional city.
    /// Each city file is made writable, pushed to `out`, and given its save file path. The entry count is read once before the loop, so an empty listing is skipped.
    /// Returns true once the directory is found.
    pub fn load_cities_from_directory(&self, out: &mut Vec<Rc<dyn RegionalCityInterface>>, dir: &str) -> bool {
        ::av_lib::load_save_help_extra::load_cities_from_directory_with(out, dir, &|path| {
            (region_seams().read_regional_city)(path)
        })
    }

    /// Loads the cities from the region's city directory into a local list.
    /// Each city not already occupying space is inserted and removed from the list when the location list takes it ([`Self::location_takes_city`]).
    /// Remaining cities are spliced onto the end of the overflow city list.
    fn load_cities(&self) {
        let dir = self.region_path();
        let mut list: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        match region_seams().load_cities_from_directory {
            Some(f) => f(self, &mut list, &dir),
            None => self.load_cities_from_directory(&mut list, &dir),
        };
        let mut i = 0;
        while i < list.len() {
            let city = list[i].clone();
            if !self.is_city_space_occupied(&*city) {
                let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
                city.get_position(&mut x, &mut y);
                city.get_city_size(&mut w, &mut h);
                if self.location_takes_city(x, y, w, h) {
                    RegionInterface::insert_city(self, Some(&city));
                    // Releases the list element after it is removed.
                    framework::refcount::release(&*list.remove(i));
                    continue;
                }
            }
            i += 1;
        }
        self.city_list.borrow_mut().append(&mut list);
    }

    /// Whether the location list takes a city of `w` x `h` region units at `(x, y)`. The locations are checked in
    /// order and the first one whose square of side `1 << size` contains the city's position decides: it takes the
    /// city when the position is its corner and the width matches.
    /// This exists only in Avenue: a giant location (a rule-raised size limit) covers its true rectangle instead, and takes
    /// only a city at its corner whose width and height both match.
    fn location_takes_city(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let locs = self.locations.borrow().clone();
        for l in &locs {
            let dx = x.wrapping_sub(l.x);
            let dy = y.wrapping_sub(l.y);
            if let Some((bw, bh)) = self.giant_extent(l) {
                if dx.cast_unsigned() < bw.cast_unsigned() && dy.cast_unsigned() < bh.cast_unsigned() {
                    return dx == 0 && dy == 0 && (w, h) == (bw, bh);
                }
                continue;
            }
            let span = 1u32 << (l.size.cast_unsigned() & 31);
            if ((dy | dx).cast_unsigned()) < span {
                return dx == 0 && dy == 0 && span == w.cast_unsigned();
            }
        }
        false
    }

    /// While the overflow city list has cities, takes the first one, holds it, removes it, and shuts it down.
    /// Builds a save path in the region's download directory from the city's name and serial number, copies the city file there, and removes the original if the copy succeeded.
    /// Then releases the held city.
    fn move_overflow_cities_to_download_directory(&self) {
        loop {
            let city = match self.city_list.borrow().first() {
                Some(c) => c.clone(),
                None => break,
            };
            // Holds the city while it is moved out: takes a reference, releases the list entry, shuts the city down, and performs the final release, which may trigger the last-release shutdown.
            framework::refcount::add_ref(&*city);
            framework::refcount::release(&*self.city_list.borrow_mut().remove(0));
            city.shutdown();
            let (mut path, mut new_path, mut name) = (EngineString::new(), EngineString::new(), EngineString::new());
            city.get_city_save_file_path(&mut path);
            city.get_city_name(&mut name);
            if city_file_has_compat_stamp(path.as_str()) {
                // Its layout needs a mod that is not running, so it cannot be placed now. The file stays where it
                // is so the city is still there once the mod is enabled again.
                eprintln!(
                    "av-region: '{}' needs a mod that is not active and does not fit this region's layout; leaving it in place",
                    path.as_str()
                );
                framework::refcount::release(&*city);
                continue;
            }
            let serial = city.get_city_serial_number();
            let nation = ctx().sc4().get_nation().expect("GetNation");
            let dl = nation.get_region_download_directory();
            (region_seams().save_path_for_city_in)(&dl, &name, serial.cast_unsigned(), &mut new_path);
            // B0408 (divergence): two overflow cities with the same name and serial (the
            // duplicate-ID case) map to one download path, and Copy(.., true) overwrote the first
            // with the second: a city silently gone. A free name is used instead, and the source
            // is removed only when the copy is complete (same length). `rz_file_copy`'s
            // ".DS_Store" case copies nothing and reports success; that one stays the original's.
            let dest = free_download_path(new_path.as_str());
            let copied = file_copy(path.as_str(), &dest, true);
            let complete = !std::path::Path::new(&dest).exists() || same_file_length(path.as_str(), &dest);
            if copied && complete {
                let _ = framework::file::DiskFile::delete(path.as_str());
            }
            framework::refcount::release(&*city);
        }
    }

    /// Reloads a city from its save file: removes its current entry, reads it back, and re-inserts it at its position so the reference points at the new city.
    /// If the read fails, the reference is left empty.
    pub fn reload_city_ref(&self, r: &mut RegionalCityRef) {
        let city = r.borrow().clone().expect("ReloadCity: null cISC4RegionalCity");
        let mut path = EngineString::new();
        city.get_city_save_file_path(&mut path);
        self.remove_city_ref(r);
        let read = (region_seams().read_regional_city)(&path);
        if let Some(c) = read.as_ref() {
            c.set_city_save_file_path(&path);
            RegionInterface::insert_city(self, Some(c));
            let (mut x, mut y) = (0, 0);
            c.get_position(&mut x, &mut y);
            *r = self.get_city_ref(x, y).unwrap_or_else(|| Rc::new(RefCell::new(None)));
        }
        if let Some(c) = read {
            // Releases the city read back from disk.
            framework::refcount::release(&*c);
        }
    }

    /// Moves a city into this region at the given cell. A source region only counts when it is not this one.
    /// If the target cell already holds this city, returns true at once. Any other city under the moved city's footprint is displaced: its save file is set aside and only deleted once the move has succeeded; if the rename fails it is restored.
    /// Reads the city's save path, name and serial number, then picks a unique serial by counting down from the current serial while another city in the region already uses it.
    /// Shuts down the source and this object, renames the save file to the path for the new name and serial, makes it writable and reads it back.
    /// Then sets the serial and position, writes the city, and shuts it down. Returns true when the rename and read both succeeded.
    /// A same-region move never reaches the rename path, since the source is cleared when it equals this region.
    pub fn move_city_impl(
        &self,
        src: Option<&Rc<dyn RegionInterface>>,
        city: &Rc<dyn RegionalCityInterface>,
        x: i32,
        y: i32,
    ) -> bool {
        let me = std::ptr::from_ref::<RegionImpl>(self).cast::<()>();
        let src = src.filter(|s| Rc::as_ptr(s).cast::<()>() != me);
        if let Some(r) = self.get_city_ref(x, y) {
            if r.borrow().as_ref().is_some_and(|c| std::ptr::addr_eq(Rc::as_ptr(c), Rc::as_ptr(city))) {
                return true;
            }
        }
        // Every city the moved city's footprint lands on is displaced. Their save files are set aside, not deleted,
        // until the moved city has been renamed and read back.
        let Some(backups) = self.displace_cities_under(city, x, y) else {
            return false;
        };
        let (mut path, mut new_path, mut name) = (EngineString::new(), EngineString::new(), EngineString::new());
        city.get_city_save_file_path(&mut path);
        city.get_city_name(&mut name);
        let mut serial = city.get_city_serial_number();
        let seams = region_seams();
        let mut candidate = (seams.create_city_serial_number)().cast_signed();
        let refs: Vec<RegionalCityRef> = self.cells.borrow().iter().map(|(_, r)| r.clone()).collect();
        'restart: loop {
            for r in &refs {
                let c = r.borrow().clone().expect("MoveCity: null cISC4RegionalCity in a cell");
                if c.get_city_serial_number() == serial {
                    serial = candidate;
                    candidate = candidate.wrapping_sub(1);
                    continue 'restart;
                }
            }
            break;
        }
        if let Some(s) = src {
            s.shutdown();
        }
        match seams.virtual_shutdown {
            Some(f) => f(self),
            None => RegionInterface::shutdown(self),
        };
        (seams.save_path_for_city)(&name, serial.cast_unsigned(), &mut new_path);
        // A file that is not in the cell map (a city left in place for a disabled mod, say) may already have this
        // name; renaming onto it would destroy it.
        if new_path.as_str() != path.as_str() {
            new_path = EngineString::from_str(&free_download_path(new_path.as_str()));
        }
        let mut ok = false;
        if file_rename(path.as_str(), new_path.as_str()) {
            ::av_lib::load_save_help_extra::file_set_attribute_writable(new_path.as_str());
            if let Some(c) = (seams.read_regional_city)(&new_path) {
                c.set_city_serial_number(serial.cast_unsigned());
                c.set_position(x, y, true);
                (seams.write_regional_city)(&new_path, &c);
                c.shutdown();
                framework::refcount::release(&*c);
                ok = true;
            }
        }
        finish_displaced_backups(backups, ok);
        match seams.virtual_init {
            Some(f) => f(self),
            None => RegionInterface::init(self),
        };
        ok
    }

    /// Removes from the region every city, other than `city`, whose cell lies inside the `w x h` footprint placed at
    /// `(x, y)`, and sets each one's save file aside under a temporary name next to it.
    /// Returns the (original path, backup path) pairs, or `None` if a file could not be set aside; in that case
    /// every file already moved is put back and the region is left unchanged.
    fn displace_cities_under(
        &self,
        city: &Rc<dyn RegionalCityInterface>,
        x: i32,
        y: i32,
    ) -> Option<Vec<(String, String)>> {
        let (mut w, mut h) = (0, 0);
        city.get_city_size(&mut w, &mut h);
        let mut refs: Vec<RegionalCityRef> = Vec::new();
        for i in 0..w.max(1) {
            for j in 0..h.max(1) {
                let Some(r) = self.get_city_ref(x.wrapping_add(i), y.wrapping_add(j)) else { continue };
                let is_moved = r.borrow().as_ref().is_some_and(|c| std::ptr::addr_eq(Rc::as_ptr(c), Rc::as_ptr(city)));
                if !is_moved && !refs.iter().any(|seen| Rc::ptr_eq(seen, &r)) {
                    refs.push(r);
                }
            }
        }
        let mut backups: Vec<(String, String)> = Vec::new();
        for r in &refs {
            let displaced = r.borrow().clone().expect("MoveCity: null cISC4RegionalCity in a cell");
            let mut path = EngineString::new();
            displaced.get_city_save_file_path(&mut path);
            if !path.as_str().is_empty() && std::path::Path::new(path.as_str()).exists() {
                // A free name: a backup left by an earlier interrupted move is never overwritten.
                let backup = free_download_path(&format!("{}.displaced", path.as_str()));
                if !file_rename(path.as_str(), &backup) {
                    finish_displaced_backups(backups, false);
                    return None;
                }
                backups.push((path.as_str().to_string(), backup));
            }
        }
        for r in &refs {
            self.remove_city_ref(r);
        }
        Some(backups)
    }

    /// Returns true if the first cell of the city's rectangle is already occupied in the map.
    pub fn is_city_space_occupied(&self, city: &dyn RegionalCityInterface) -> bool {
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        city.get_position(&mut x, &mut y);
        city.get_city_size(&mut w, &mut h);
        let cells = self.cells.borrow();
        for i in 0..w {
            for j in 0..h {
                if cells.contains(&GridPoint { x: x.wrapping_add(i), y: y.wrapping_add(j) }) {
                    return true;
                }
            }
        }
        false
    }

    /// Returns the autoref stored at the cell, or none.
    pub fn get_city_ref(&self, x: i32, y: i32) -> Option<RegionalCityRef> {
        self.cells.borrow().get(&GridPoint { x, y }).cloned()
    }

    /// Removes a city from the region: holds it, erases each cell of its rectangle, shuts it down, frees its autoref, then releases the hold.
    pub fn remove_city_ref(&self, r: &RegionalCityRef) {
        // A null city crashes the original at GetPosition.
        let city = r.borrow().clone().expect("RemoveCity: null cISC4RegionalCity");
        // Holds the city until the removal finishes.
        framework::refcount::add_ref(&*city);
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        city.get_position(&mut x, &mut y);
        city.get_city_size(&mut w, &mut h);
        for i in 0..w {
            for j in 0..h {
                self.cells.borrow_mut().remove(&GridPoint { x: x.wrapping_add(i), y: y.wrapping_add(j) });
            }
        }
        city.shutdown();
        let held = r.borrow_mut().take();
        if let Some(c) = held {
            framework::refcount::release(&*c);
        }
        framework::refcount::release(&*city);
    }

    /// Deletes a city: holds it, reads its save path, removes it from the region, deletes the save file, then releases the hold.
    pub fn delete_city_ref(&self, r: &RegionalCityRef) {
        let city = r.borrow().clone().expect("DeleteCity: null cISC4RegionalCity");
        // Holds the city across the deletion.
        framework::refcount::add_ref(&*city);
        let mut path = EngineString::new();
        city.get_city_save_file_path(&mut path);
        self.remove_city_ref(r);
        let _ = framework::file::DiskFile::delete(path.as_str());
        framework::refcount::release(&*city);
    }

    /// Creates a region whose directory name is the sanitized region name. If that directory already exists, appends ` (n)` starting at 2 until a free name is found.
    /// Sets the name and directory name. If the directory is created, copies one randomly chosen starter bitmap into it as `config.bmp`.
    /// The starter bitmaps are the built-in defaults plus any extra ones the resource manager has.
    /// The path already ends with a slash, so the file name follows `//`.
    pub fn create_region(name: &EngineString) -> Rc<RegionImpl> {
        let _ = ctx().sc4().get_nation();
        let region = RegionImpl::new();
        let mut sanitized = EngineString::new();
        ::av_lib::utility::sanitize_file_name(name, &mut sanitized);
        let mut dir_name = EngineString::from_str(sanitized.as_str());
        let mut full;
        let mut n = 2;
        loop {
            full = nation_region_directory();
            full.push_str(dir_name.as_str());
            full.push('/');
            if !DirectoryListing::does_directory_exist(&full) {
                break;
            }
            dir_name = EngineString::from_str(&format!("{} ({})", sanitized.as_str(), n));
            n += 1;
        }
        region.set_name(name);
        region.set_directory_name(&dir_name);
        if DirectoryListing::create_directory(&full) {
            // spRM is always there in the original; without it the port copies no bitmap.
            if let Some(rm) = crate::app_statics::rm() {
                let mut key = persist::ResourceKey {
                    type_id: CONFIG_BITMAP_TYPE,
                    group_id: CONFIG_BITMAP_GROUP,
                    instance_id: CONFIG_BITMAP_FIRST_INSTANCE,
                };
                let mut count: i32 = 0;
                while rm.test_for_key(&key) {
                    count += 1;
                    key.instance_id = key.instance_id.wrapping_add(1);
                }
                if count > 0 {
                    let r = with_s_random(|g| g.random_uint32_uniform(count.cast_unsigned()));
                    let key = PersistResourceKey {
                        type_id: CONFIG_BITMAP_TYPE,
                        group_id: CONFIG_BITMAP_GROUP,
                        instance_id: r.wrapping_add(CONFIG_BITMAP_FIRST_INSTANCE),
                    };
                    let path = EngineString::from_str(&format!("{full}/{K_REGION_CONFIG_BITMAP_FILENAME}"));
                    ::av_lib::load_save_help_extra::read_binary_record_by_key(&key, &path);
                }
            }
        }
        region
    }

    /// Creates the starter region with an empty name.
    pub fn create_starter_region() -> Rc<RegionImpl> {
        Self::create_region(&EngineString::new())
    }

    /// Clears the city location list, then scans the buffer row by row with a used-pixel map.
    /// An unused pixel whose RGB has exactly one channel at 255 (red 1, green 2, blue 4) and fits in the area marks that square used and records its position and `size >> 1`.
    ///
    /// Past the original's city size limit ([`config_bitmap::region_units_limit`]: the `max_region_units` rule), the giant encodings of [`config_bitmap`] are read too: a white 8x8 block and
    /// an anchored rectangle up to the limit a side each become one location, whose size class is
    /// [`CityLocation::size_class`] and whose true extent [`Self::city_location_rects`] reports. With no such rule
    /// those pixels are not tiles, exactly as in the original.
    pub fn parse_city_locations(&self, buffer: &dyn graphic::buffer::BufferInterface) {
        let area = buffer.get_buffer_area();
        let w = i64::from(area.right) - i64::from(area.left);
        let h = i64::from(area.bottom) - i64::from(area.top);
        self.parse_city_locations_from(w, h, &|x, y| buffer.convert_native_value_to_rgb(buffer.get_pixel(x, y)));
    }

    /// The scan of [`Self::parse_city_locations`] over a `w` x `h` bitmap whose pixel colours come from `pixel`
    /// (`None` when a pixel cannot be converted: the previous pixel's colour is reused).
    fn parse_city_locations_from(&self, w: i64, h: i64, pixel: &dyn Fn(u32, u32) -> Option<(u8, u8, u8)>) {
        let found = config_bitmap::scan_city_locations_up_to(w, h, config_bitmap::region_units_limit(), pixel);
        let mut locs = self.locations.borrow_mut();
        let mut giant = self.giant_locations.borrow_mut();
        locs.clear();
        giant.clear();
        for l in found {
            locs.push(Region_cLocation { x: l.x, y: l.y, size: l.size_class() });
            if !l.is_vanilla() {
                giant.push(l);
            }
        }
    }

    /// The width and height, in region units, of a giant location; `None` for a location of the original game.
    fn giant_extent(&self, l: &Region_cLocation) -> Option<(i32, i32)> {
        self.giant_locations.borrow().iter().find(|g| (g.x, g.y) == (l.x, l.y)).map(|g| (g.width, g.height))
    }

    /// This exists only in Avenue: every city location with its true extent in region units. A location of the
    /// original game is the square of side `1 << size`; a giant location (a rule-raised size limit) is the rectangle its
    /// `config.bmp` encoding gives.
    pub fn city_location_rects(&self) -> Vec<CityLocation> {
        self.locations
            .borrow()
            .iter()
            .map(|l| {
                let (width, height) = self.giant_extent(l).unwrap_or_else(|| {
                    let side = 1i32.wrapping_shl(l.size.cast_unsigned());
                    (side, side)
                });
                CityLocation { x: l.x, y: l.y, width, height }
            })
            .collect()
    }
}

impl Object for RegionImpl {
    // Supports the RegionInterface interface under two IIDs, both returning this object.
    // AddRef increments the count. Release decrements it while it is above 1; otherwise the region is shut down and destroyed, with the allocation owned by the Rc.
    framework::interfaces! { RegionImpl [ref_count => |o| { RegionInterface::shutdown(o); o.destroy(); }] {
        dyn Object,
        dyn RegionInterface,
        // Unlike the original game, the class itself is available under an IID that exists only in
        // Avenue (the original's interface lookup does not answer it). The app reads the active
        // region's cell autorefs on the concrete class.
        struct RegionImpl,
    } }
}

/// An IID that exists only in Avenue, for the concrete region class (see its interface lookup):
/// not in the original binary.
pub const IID_PORT_REGION: u32 = 0xffff_0da0;

impl framework::object::InterfaceId for RegionImpl {
    const IID: u32 = IID_PORT_REGION;
}
framework::role_slot!(RegionImpl);

impl RegionInterface for RegionImpl {
    /// Returns the region's name.
    fn get_name(&self) -> EngineString {
        EngineString::from_str(self.name.borrow().as_str())
    }
    /// Sets the region's name.
    fn set_name(&self, name: &EngineString) {
        *self.name.borrow_mut() = EngineString::from_str(name.as_str());
    }
    /// Returns the directory name.
    fn get_directory_name(&self) -> EngineString {
        EngineString::from_str(self.directory_name.borrow().as_str())
    }
    /// Sets the directory name.
    fn set_directory_name(&self, dir_name: &EngineString) {
        *self.directory_name.borrow_mut() = EngineString::from_str(dir_name.as_str());
    }
    /// Builds the path to `region.ini` in the region's directory and loads the config from it.
    fn load_config(&self) {
        self.load_config_from(&format!("{}{}", self.region_path(), K_REGION_INI_FILENAME));
    }
    /// On first call, marks the region as initialized, loads the config, city locations and cities, and moves overflow cities to the download directory. Returns whether the cell map contains any cities.
    fn init(&self) -> bool {
        if !self.initialized.get() {
            self.initialized.set(true);
            STATIC_INITIALIZED.store(true, Ordering::Relaxed);
            self.load_config();
            self.load_city_locations();
            self.load_cities();
            self.move_overflow_cities_to_download_directory();
        }
        !self.cells.borrow().is_empty()
    }
    /// Shuts the region down if it was initialized: clears the initialized flag, removes every city from the cell map, shuts down each city in the city list and clears the list, makes region.ini user-writable, then saves the config via [`RegionImpl::save_config_to`].
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        while let Some(r) = self.first_cell_city() {
            self.remove_city_ref(&r);
        }
        let list = self.city_list.borrow().clone();
        for c in &list {
            c.shutdown();
        }
        self.clear_city_list();
        let path = format!("{}{}", self.region_path(), K_REGION_INI_FILENAME);
        if !file_user_writable(&path) {
            file_set_user_writable(&path);
        }
        self.save_config_to(&path);
        true
    }
    /// Deletes the region: deletes cities from the cell map until none remain, removes region.ini and config.bmp, and recursively removes the region directory. Shutdown then writes region.ini again into the removed directory. That write fails, so nothing is restored.
    fn delete(&self) {
        while let Some(r) = self.first_cell_city() {
            self.delete_city_ref(&r);
        }
        remove_region_files(&self.region_path());
        RegionInterface::shutdown(self);
    }
    /// Returns the city referenced by the cell at the given coordinates.
    fn get_city(&self, x: i32, z: i32) -> Option<Rc<dyn RegionalCityInterface>> {
        self.get_city_ref(x, z).and_then(|r| r.borrow().clone())
    }
    /// Registers a city on every cell of its footprint (x outer, y inner). Looks up its position and size, then stores a new reference-counted handle to the city in each cell.
    fn insert_city(&self, regional_city: Option<&Rc<dyn RegionalCityInterface>>) {
        // A null city crashes the original at GetPosition.
        let Some(city) = regional_city else { return };
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        city.get_position(&mut x, &mut y);
        city.get_city_size(&mut w, &mut h);
        // Wrapping the city in a reference-counted handle adds a reference to it.
        framework::refcount::add_ref(&**city); // Adds a reference.
        let r: RegionalCityRef = Rc::new(RefCell::new(Some(city.clone())));
        let mut cells = self.cells.borrow_mut();
        for i in 0..w {
            for j in 0..h {
                *cells.get_or_insert_with(GridPoint { x: x.wrapping_add(i), y: y.wrapping_add(j) }, || r.clone()) =
                    r.clone();
            }
        }
    }
    /// Removes the city's references from the cells (see [`RegionImpl::remove_city_ref`]). The caller's pointer would be dangling afterwards, so it is set to None.
    fn remove_city(&self, out_city: &mut Option<Rc<dyn RegionalCityInterface>>) {
        let r = self.city_ref_for(out_city.as_ref());
        self.remove_city_ref(&r);
        *out_city = None;
    }
    /// Deletes the city through the trait (see [`RegionImpl::delete_city_ref`]).
    fn delete_city(&self, out_city: &mut Option<Rc<dyn RegionalCityInterface>>) {
        let r = self.city_ref_for(out_city.as_ref());
        self.delete_city_ref(&r);
        *out_city = None;
    }
    /// Reloads the city through the trait (see [`RegionImpl::reload_city_ref`]). The caller's pointer is updated to the city of the reloaded cell.
    fn reload_city(&self, out_city: &mut Option<Rc<dyn RegionalCityInterface>>) {
        let mut r = self.city_ref_for(out_city.as_ref());
        self.reload_city_ref(&mut r);
        *out_city = r.borrow().clone();
    }
    /// Moves the city through the trait (see [`RegionImpl::move_city_impl`]).
    fn move_city(
        &self,
        region: Option<&Rc<dyn RegionInterface>>,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
        x: i32,
        z: i32,
    ) -> bool {
        // A null city crashes the original at GetCitySaveFilePath.
        let city = regional_city.expect("MoveCity: null cISC4RegionalCity");
        self.move_city_impl(region, city, x, z)
    }
    /// Clears the list, then collects the city of every cell into a set of unique cities and appends them in pointer order, adding one reference to each. The order is by pointer address.
    fn get_all_cities(&self, out_cities: &mut Vec<Rc<dyn RegionalCityInterface>>) {
        for c in out_cities.drain(..) {
            // Clearing the list releases each element.
            framework::refcount::release(&*c); // Releases a reference.
        }
        let mut set: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        for (_, r) in self.cells.borrow().iter() {
            // `*v3->f18`: the autoref's city (a null one is a key like any other).
            if let Some(c) = r.borrow().as_ref()
                && !set.iter().any(|s| Rc::ptr_eq(s, c))
            {
                set.push(c.clone());
            }
        }
        set.sort_by_key(|c| Rc::as_ptr(c).cast::<()>() as usize);
        for c in set {
            // Adds one reference per appended element.
            framework::refcount::add_ref(&*c); // Adds a reference.
            out_cities.push(c);
        }
    }
    /// Returns the stored base terrain type.
    fn get_base_terrain_type(&self) -> i32 {
        self.base_terrain_type.get().cast_signed()
    }
    /// Sets the stored base terrain type.
    fn set_base_terrain_type(&self, terrain_type: Region_eBaseTerrainType) {
        self.base_terrain_type.set(terrain_type.0);
    }
    /// Returns the base terrain height for the current base terrain type, read from a static table indexed by that type. The table is zero-filled, and the region screen's tunable reader writes only its first two entries. Entries past the second read as 0 here.
    fn get_base_terrain_height(&self) -> i32 {
        let t = av_iface::ui_api::region_screen_statics().base_terrain_type_height;
        t.get(self.base_terrain_type.get() as usize).copied().unwrap_or(0)
    }
    /// Returns the low byte of each of the two stored water preference values.
    fn get_water_prefs(&self, out_min: &mut u8, out_max: &mut u8) {
        *out_min = self.water_min.get().trunc::<u8>();
        *out_max = self.water_max.get().trunc::<u8>();
    }
    /// Resets the tutorial city with the given id. Returns false for -1. Otherwise, finds the first city whose tutorial id matches and reads its save file record for that id with `{0x6a5b7bf5, 0x6a5b7b57, id}`. Returns whether that read result is -1. If it is not, reloads the matching city at its cell, sets its tutorial id to the given id, and activates that tutorial in the app's tutorial registry.
    fn reset_tutorial_city(&self, tutorial_id: i32) -> bool {
        if tutorial_id == -1 {
            return false;
        }
        let mut path = EngineString::new();
        let mut list = Vec::new();
        self.get_all_cities(&mut list);
        let mut result = false;
        for city in &list {
            if city.get_tutorial_guid() != tutorial_id {
                continue;
            }
            city.get_city_save_file_path(&mut path);
            let key = PersistResourceKey {
                type_id: TUTORIAL_CITY_TYPE,
                group_id: TUTORIAL_CITY_GROUP,
                instance_id: tutorial_id.cast_unsigned(),
            };
            let ret = ::av_lib::load_save_help_extra::read_binary_record_by_key(&key, &path);
            result = ret == u32::MAX;
            if !result {
                let (mut x, mut y) = (0, 0);
                city.get_position(&mut x, &mut y);
                if let Some(mut r) = self.get_city_ref(x, y) {
                    self.reload_city_ref(&mut r);
                    let c = r.borrow().clone();
                    if let Some(c) = c {
                        c.set_tutorial_guid(tutorial_id);
                    }
                }
                // Activates the tutorial with this id in the app's tutorial registry. The result is ignored.
                ctx().sc4().get_tutorial_registry().set_active(tutorial_id, true);
            }
            break;
        }
        for c in list {
            // Clearing the list releases each element.
            framework::refcount::release(&*c); // Releases a reference.
        }
        result
    }
    /// Copies the city locations into the given vector.
    fn get_city_locations(&self, out_locations: &mut Vec<Region_cLocation>) {
        out_locations.clear();
        out_locations.extend_from_slice(&self.locations.borrow());
    }
    /// Returns the bounding rectangle of the city locations as the min and max of their x and y coordinates (sizes are ignored). An empty set, or one that is not strictly wider and taller than zero, gives an all-zero rectangle.
    /// This exists only in Avenue: a giant location (a rule-raised size limit) reaches its far corner, the last region unit
    /// of its true extent, so a region made of one giant city is bounded by that city's whole rectangle. A location
    /// of the original game still counts by its corner alone, as in the original.
    fn get_bounding_rect(&self, out_rect: &mut GridRect<i32>) {
        let locs = self.locations.borrow();
        *out_rect = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        if !locs.is_empty() {
            let (mut x1, mut x2) = (i32::MAX, i32::MIN);
            let (mut y1, mut y2) = (i32::MAX, i32::MIN);
            for l in locs.iter() {
                let (far_x, far_y) = self.giant_extent(l).map_or((l.x, l.y), |(w, h)| {
                    (l.x.wrapping_add(w).wrapping_sub(1), l.y.wrapping_add(h).wrapping_sub(1))
                });
                let (prev_y2, prev_y1) = (out_rect.y2, out_rect.y1);
                if l.x < x1 {
                    x1 = l.x;
                }
                out_rect.x1 = x1;
                y1 = l.y.min(prev_y1);
                out_rect.y1 = y1;
                if x2 < far_x {
                    x2 = far_x;
                }
                out_rect.x2 = x2;
                y2 = prev_y2.max(far_y);
                out_rect.y2 = y2;
            }
            if x2 > x1 && y2 > y1 {
                return;
            }
        }
        *out_rect = GridRect::default();
    }
}

#[cfg(test)]
mod tests_bounding_rect_and_config;

#[cfg(test)]
mod tests_giant_tile;

#[cfg(test)]
mod tests_config_bitmap;

#[cfg(test)]
mod tests_move_city;

#[cfg(test)]
mod tests_lifecycle;

#[cfg(test)]
mod tests_delete_files {
    use super::*;

    /// Deleting removes the region directory with everything in it, and the region.ini that shutdown writes afterwards does not bring it back. A .`DS_Store` left by Finder made the non-recursive removal fail, so the deleted region reappeared as an empty one.
    #[test]
    fn delete_removes_a_directory_with_a_stray_file() {
        let d = std::env::temp_dir().join(format!("sc4_region_delete_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in [K_REGION_INI_FILENAME, K_REGION_CONFIG_BITMAP_FILENAME, ".DS_Store"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let dir = format!("{}/", d.to_str().unwrap());
        remove_region_files(&dir);
        assert!(!d.exists(), "the directory and its stray file are gone");
        RegionImpl::new().save_config_to(&format!("{dir}{K_REGION_INI_FILENAME}"));
        assert!(!d.exists(), "Shutdown's region.ini does not recreate it");
    }
}

/// Uses fake cities, a fake app and nation, and an ARGB8888 buffer to exercise the cell map (insertion and node order, occupancy checks, city lookup, listing, removal and deletion), shutdown (removal order, the city list, region.ini), city location parsing, tutorial city reset, and region deletion.
/// Unix only: the tests compare POSIX permission bits (0444 -> 0600).
#[cfg(all(test, unix))]
mod tests_fakes;
