//! Behaviour of a region over its tile grid and its directory: which location takes which city, overlapping and
//! out-of-range footprints, the cell map at extreme coordinates, the bounding rectangle, region.ini settings, and the
//! load / reload / remove / delete / overflow life of the cities saved in the region's directory.

use super::*;
use crate::region::nation::{NationImpl, set_region_directory};
use crate::region::regional_city::tests_read::bytes_of;
use std::path::{Path, PathBuf};

// --- Fixtures ---------------------------------------------------------------------------------------------------

/// A city in memory at `(x, y)` of `w` x `h` region units.
fn city(x: i32, y: i32, w: i32, h: i32) -> Rc<dyn RegionalCityInterface> {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        (d.tile_x, d.tile_y, d.size_x, d.size_y) = (x, y, w, h);
    }
    c
}

/// A city save holding one established regional city record.
fn city_save(x: i32, y: i32, w: i32, h: i32, population: i32, name: &str) -> Vec<u8> {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        (d.tile_x, d.tile_y, d.size_x, d.size_y, d.population) = (x, y, w, h, population);
        d.established = 1;
    }
    c.set_city_name(&EngineString::from_str(name));
    let mut rec = vec![1, 0];
    rec.extend(bytes_of(&c));
    let tgi = persist::dbpf::TGI { type_id: REGIONAL_CITY_TYPE, group_id: REGIONAL_CITY_GROUP, instance_id: 0 };
    let mut file = std::io::Cursor::new(Vec::new());
    let mut writer = persist::DBPFWriter::new();
    writer.write_record(&mut file, tgi, &rec).unwrap();
    writer.flush(&mut file).unwrap();
    file.into_inner()
}

/// The save reader the game installs: a counted city read from the save's regional city record.
fn read_city(path: &EngineString) -> Option<Rc<dyn RegionalCityInterface>> {
    let c = read_regional_city(path.as_str())?;
    framework::refcount::add_ref(&*c);
    Some(c as Rc<dyn RegionalCityInterface>)
}

/// The app as the region sees it: only its nation.
struct App(Rc<dyn NationInterface>);

impl Object for App {}

impl FakeApplicationInterface for App {
    fn get_nation(&self) -> Option<Rc<dyn NationInterface>> {
        Some(self.0.clone())
    }
}

/// A temporary regions directory (with its `Downloads/`), an app whose nation points at it, and the save reader;
/// all undone when dropped.
struct World {
    root: PathBuf,
    saved: RegionSeams,
}

impl World {
    fn new(tag: &str) -> World {
        let root = std::env::temp_dir().join(format!("sc4region_lifecycle_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Downloads")).unwrap();
        let dir = format!("{}/", root.display());
        set_region_directory(&dir);
        THREAD_STATE.with(|t| *t.region_download_directory.borrow_mut() = format!("{dir}Downloads/"));
        ctx().set_app(Some(Rc::new(App(NationImpl::new() as Rc<dyn NationInterface>)) as Rc<dyn ApplicationInterface>));
        let saved = region_seams();
        set_region_seams(RegionSeams { read_regional_city: read_city, ..saved });
        World { root, saved }
    }

    /// A region whose directory `name` exists, with the given locations `(x, y, size)`.
    fn region(&self, name: &str, locations: &[(i32, i32, i32)]) -> (Rc<RegionImpl>, PathBuf) {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let r = RegionImpl::new();
        r.set_directory_name(&EngineString::from_str(name));
        r.locations.borrow_mut().extend(locations.iter().map(|&(x, y, size)| Region_cLocation { x, y, size }));
        (r, dir)
    }

    fn downloads(&self) -> Vec<String> {
        files(&self.root.join("Downloads"))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        set_region_seams(self.saved);
        ctx().set_app(None);
        set_region_directory("");
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The file names in `dir`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

fn population_at(r: &RegionImpl, x: i32, y: i32) -> Option<i32> {
    r.get_city(x, y).map(|c| c.get_population())
}

fn bounding(r: &RegionImpl) -> (i32, i32, i32, i32) {
    let mut rect = GridRect::default();
    RegionInterface::get_bounding_rect(r, &mut rect);
    (rect.x1, rect.y1, rect.x2, rect.y2)
}

fn region_with(locations: &[(i32, i32, i32)]) -> Rc<RegionImpl> {
    let r = RegionImpl::new();
    r.locations.borrow_mut().extend(locations.iter().map(|&(x, y, size)| Region_cLocation { x, y, size }));
    r
}

// --- Tile grid ----------------------------------------------------------------------------------------------------

/// Behaviour: a vanilla location takes a city only at its corner and only when the city's width is the location's
/// side; the height is not compared, and a position covered by no location is refused.
/// Why: config.bmp squares fix where cities of each size may sit; the original compares the width alone.
#[test]
fn vanilla_location_takes_a_city_at_its_corner_of_its_width() {
    let r = region_with(&[(0, 0, 2), (4, 0, 0), (8, 0, 1)]);
    assert!(r.location_takes_city(0, 0, 4, 4));
    assert!(r.location_takes_city(4, 0, 1, 1));
    assert!(r.location_takes_city(8, 0, 2, 2));
    assert!(r.location_takes_city(0, 0, 4, 1), "only the width is compared");
    assert!(!r.location_takes_city(0, 0, 2, 2), "a small city on a large square");
    assert!(!r.location_takes_city(1, 1, 1, 1), "inside a square but off its corner");
    assert!(!r.location_takes_city(3, 3, 1, 1), "the square's last unit");
    assert!(!r.location_takes_city(4, 0, 2, 2), "a large city on a small square");
    assert!(!r.location_takes_city(5, 0, 1, 1), "between squares");
    assert!(!r.location_takes_city(-1, 0, 1, 1), "left of the grid");
    assert!(!r.location_takes_city(0, -1, 4, 4), "above the grid");
    assert!(!r.location_takes_city(i32::MIN, i32::MAX, 1, 1));
}

/// Behaviour: when locations overlap, the first one that covers the position decides, even if a later one would
/// take the city.
/// Why: the original returns from the first covering square; a hand-made config.bmp must load the same way.
#[test]
fn the_first_covering_location_decides() {
    let r = region_with(&[(0, 0, 2), (0, 0, 0)]);
    assert!(!r.location_takes_city(0, 0, 1, 1));
    assert!(r.location_takes_city(0, 0, 4, 4));
    let r = region_with(&[(0, 0, 0), (0, 0, 2)]);
    assert!(r.location_takes_city(0, 0, 1, 1));
    assert!(!r.location_takes_city(0, 0, 4, 4));
}

/// Behaviour: a position outside a giant location's rectangle falls through to the later locations; inside it, only
/// the exact rectangle at its corner is taken.
/// Why: with the giant city mod a region mixes giant and vanilla tiles; a giant tile must not swallow its neighbours.
#[test]
fn positions_outside_a_giant_location_fall_through() {
    let r = region_with(&[(0, 0, 3), (6, 0, 1)]);
    r.giant_locations.borrow_mut().push(CityLocation { x: 0, y: 0, width: 6, height: 3 });
    assert!(r.location_takes_city(0, 0, 6, 3));
    assert!(!r.location_takes_city(0, 0, 6, 4), "the height counts for a giant location");
    assert!(!r.location_takes_city(0, 0, 8, 8), "its size class is not its extent");
    assert!(!r.location_takes_city(5, 2, 1, 1));
    assert!(r.location_takes_city(6, 0, 2, 2), "the vanilla square beside it");
    assert!(!r.location_takes_city(0, 3, 1, 1), "below the giant rectangle and no other square");
}

/// Behaviour: a footprint is occupied when any of its cells holds a city; an empty or negative footprint never is.
/// Why: cities loaded later must not be placed over any part of an earlier one.
#[test]
fn occupancy_checks_every_cell_of_the_footprint() {
    let r = RegionImpl::new();
    r.insert_city(Some(&city(2, 2, 2, 2)));
    assert!(r.is_city_space_occupied(&*city(0, 0, 3, 3)), "overlaps one corner cell");
    assert!(r.is_city_space_occupied(&*city(3, 3, 1, 1)));
    assert!(r.is_city_space_occupied(&*city(3, 0, 1, 3)), "reaches it from above");
    assert!(!r.is_city_space_occupied(&*city(0, 0, 2, 2)));
    assert!(!r.is_city_space_occupied(&*city(4, 2, 1, 2)), "just right of it");
    assert!(!r.is_city_space_occupied(&*city(2, 4, 2, 1)), "just below it");
    assert!(!r.is_city_space_occupied(&*city(2, 2, 0, 2)), "no width");
    assert!(!r.is_city_space_occupied(&*city(2, 2, -2, -2)), "negative size");
}

/// Behaviour: inserting does not check for overlaps (the later city takes the shared cells), and removing a city
/// erases every cell of its footprint, even cells the later city took over.
/// Why: the original's cell map is a plain map; overlap is refused before inserting, never by the insert itself.
#[test]
fn overlapping_inserts_share_cells_and_removal_erases_the_whole_footprint() {
    let r = RegionImpl::new();
    let first = city(0, 0, 2, 2);
    let second = city(1, 1, 2, 2);
    r.insert_city(Some(&first));
    r.insert_city(Some(&second));
    assert!(Rc::ptr_eq(&r.get_city(1, 1).unwrap(), &second));
    assert!(Rc::ptr_eq(&r.get_city(0, 1).unwrap(), &first));
    assert_eq!(r.cells.borrow().len(), 7);
    let mut out = Some(first.clone());
    RegionInterface::remove_city(&*r, &mut out);
    assert!(out.is_none());
    assert!(r.get_city(1, 1).is_none(), "the shared cell went with the first city");
    assert!(Rc::ptr_eq(&r.get_city(2, 2).unwrap(), &second));
    assert_eq!(r.cells.borrow().len(), 3);
    r.insert_city(None);
    assert_eq!(r.cells.borrow().len(), 3, "a missing city is ignored");
}

/// Behaviour: cells at negative coordinates and past `i32::MAX` (wrapping to `i32::MIN`) are stored and found like
/// any others.
/// Why: the original adds offsets in 32-bit arithmetic; the port must wrap the same way instead of panicking.
#[test]
fn cells_at_extreme_coordinates_wrap() {
    let r = RegionImpl::new();
    let neg = city(-3, -3, 2, 2);
    let edge = city(i32::MAX, 0, 2, 1);
    r.insert_city(Some(&neg));
    r.insert_city(Some(&edge));
    assert!(Rc::ptr_eq(&r.get_city(-2, -2).unwrap(), &neg));
    assert!(r.get_city(-1, -1).is_none());
    assert!(Rc::ptr_eq(&r.get_city(i32::MAX, 0).unwrap(), &edge));
    assert!(Rc::ptr_eq(&r.get_city(i32::MIN, 0).unwrap(), &edge), "the second column wraps");
    assert!(r.is_city_space_occupied(&*city(i32::MIN, 0, 1, 1)));
    assert!(!r.location_takes_city(i32::MAX, 0, 2, 1), "no location there");
}

/// Behaviour: cells 16 units apart share a hash bucket but stay distinct cities, and a 32 x 32 city fills 1024
/// cells that all point to it.
/// Why: the cell hash keeps only the low 4 bits of each axis; giant regions put many cells in each bucket.
#[test]
fn cells_sharing_a_hash_bucket_stay_distinct() {
    let h = |x: i32, y: i32| RegionalCellHashFunction::hash(&GridPoint { x, y });
    assert_eq!(h(0, 0), h(16, 16));
    assert_eq!(h(1, 2), h(17, 34));
    assert_eq!(h(0x7fff_ffff, 0), 0xf0);
    let r = RegionImpl::new();
    let a = city(0, 0, 1, 1);
    let b = city(16, 16, 1, 1);
    let c = city(32, 0, 1, 1);
    for x in [&a, &b, &c] {
        r.insert_city(Some(x));
    }
    assert!(Rc::ptr_eq(&r.get_city(0, 0).unwrap(), &a));
    assert!(Rc::ptr_eq(&r.get_city(16, 16).unwrap(), &b));
    assert!(Rc::ptr_eq(&r.get_city(32, 0).unwrap(), &c));
    assert!(r.get_city(16, 0).is_none() && r.get_city(0, 16).is_none());
    let big = RegionImpl::new();
    let giant = city(64, 64, 32, 32);
    big.insert_city(Some(&giant));
    assert_eq!(big.cells.borrow().len(), 1024);
    for (x, y) in [(64, 64), (95, 95), (80, 64), (64, 80), (79, 95)] {
        assert!(Rc::ptr_eq(&big.get_city(x, y).unwrap(), &giant), "({x}, {y})");
    }
    assert!(big.get_city(96, 64).is_none() && big.get_city(63, 64).is_none());
}

/// Behaviour: moving a city onto the cell it already holds succeeds at once and changes nothing.
/// Why: dropping a city back where it was is a no-op in the region view; no file is renamed.
#[test]
fn moving_a_city_onto_its_own_cell_is_a_no_op() {
    let r = RegionImpl::new();
    let c = city(4, 4, 2, 2);
    r.insert_city(Some(&c));
    assert!(r.move_city_impl(None, &c, 4, 4));
    assert_eq!(r.cells.borrow().len(), 4);
    assert!(Rc::ptr_eq(&r.get_city(5, 5).unwrap(), &c));
}

// --- Region bounds and locations ----------------------------------------------------------------------------------

/// Behaviour: the bounding rectangle spans the vanilla locations' corners (sizes ignored); no location, a single
/// one, or corners on one row or column give the empty rectangle.
/// Why: the region view frames the map with this rectangle; a degenerate one must not frame a zero-width view.
#[test]
fn vanilla_bounding_rect_edges() {
    assert_eq!(bounding(&region_with(&[])), (0, 0, 0, 0));
    assert_eq!(bounding(&region_with(&[(3, 4, 2)])), (0, 0, 0, 0));
    assert_eq!(bounding(&region_with(&[(0, 0, 1), (8, 0, 1)])), (0, 0, 0, 0), "one row");
    assert_eq!(bounding(&region_with(&[(2, 0, 0), (2, 9, 0)])), (0, 0, 0, 0), "one column");
    assert_eq!(bounding(&region_with(&[(5, 9, 0), (1, 2, 2)])), (1, 2, 5, 9));
    assert_eq!(bounding(&region_with(&[(0, 0, 2), (1, 1, 0)])), (0, 0, 1, 1), "sizes do not extend it");
    assert_eq!(bounding(&region_with(&[(-4, -4, 0), (-1, -2, 0)])), (-4, -4, -1, -2));
    assert_eq!(bounding(&region_with(&[(0, 5, 0), (5, 0, 0), (2, 2, 3)])), (0, 0, 5, 5));
}

/// Behaviour: the location list is copied into the caller's vector, replacing what it held.
/// Why: the region view reuses one vector across refreshes.
#[test]
fn city_locations_replace_the_callers_list() {
    let r = region_with(&[(0, 0, 1), (2, 0, 0)]);
    let mut out = vec![Region_cLocation { x: 9, y: 9, size: 9 }; 5];
    RegionInterface::get_city_locations(&*r, &mut out);
    assert_eq!(out.iter().map(|l| (l.x, l.y, l.size)).collect::<Vec<_>>(), [(0, 0, 1), (2, 0, 0)]);
    RegionInterface::get_city_locations(&*region_with(&[]), &mut out);
    assert!(out.is_empty());
}

// --- region.ini -----------------------------------------------------------------------------------------------------

/// Behaviour: only a terrain type of 0 or 1 and water levels up to 254 are taken from region.ini; anything else
/// (including negative numbers, read unsigned) keeps the current value, and a missing file changes nothing.
/// Why: hand-edited region.ini files must not push the terrain generator outside its tables.
#[test]
fn region_ini_values_are_range_checked() {
    let d = std::env::temp_dir().join(format!("sc4region_ini_ranges_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let ini = d.join("region.ini");
    let ini = ini.to_str().unwrap();
    let r = RegionImpl::new();
    r.load_config_from(&format!("{ini}.missing"));
    assert_eq!((r.base_terrain_type.get(), r.water_min.get(), r.water_max.get()), (0, 60, 100));
    std::fs::write(ini, "[Regional Settings]\nTerrain type=2\nWater Min=255\nWater Max=254\n").unwrap();
    r.load_config_from(ini);
    assert_eq!((r.base_terrain_type.get(), r.water_min.get(), r.water_max.get()), (0, 60, 254));
    std::fs::write(ini, "[Regional Settings]\nTerrain type=1\nWater Min=0\nWater Max=-1\n").unwrap();
    r.load_config_from(ini);
    assert_eq!((r.base_terrain_type.get(), r.water_min.get(), r.water_max.get()), (1, 0, 254));
    let (mut lo, mut hi) = (0, 0);
    RegionInterface::get_water_prefs(&*r, &mut lo, &mut hi);
    assert_eq!((lo, hi), (0, 254));
    assert_eq!(RegionInterface::get_base_terrain_type(&*r), 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// Behaviour: a plain name is taken as written; `#` followed by no hex digits (or by zero) is kept literally; `#hex`
/// names a localized string, which is empty when the string cannot be loaded; an empty name keeps the old one.
/// Why: the shipped regions name themselves by string ID so the name follows the game's language.
#[test]
fn region_ini_names_plain_and_localized() {
    let d = std::env::temp_dir().join(format!("sc4region_ini_names_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let ini = d.join("region.ini");
    let ini = ini.to_str().unwrap();
    let r = RegionImpl::new();
    let name_after = |text: &str| {
        std::fs::write(ini, format!("[Regional Settings]\nName={text}\n")).unwrap();
        r.load_config_from(ini);
        RegionInterface::get_name(&*r).as_str().to_string()
    };
    assert_eq!(name_after("Green Valley"), "Green Valley");
    assert_eq!(name_after("#zz"), "#zz");
    assert_eq!(name_after("#0"), "#0");
    assert_eq!(name_after(""), "#0", "an empty name keeps the previous one");
    assert_eq!(name_after("#1A2B"), "", "no string table to load it from");
    let _ = std::fs::remove_dir_all(&d);
}

/// Behaviour: saving writes the name, terrain type and water levels so loading them back gives the same region,
/// and keeps the other sections of an existing region.ini.
/// Why: shutdown saves region.ini every time a region closes; settings and player notes must survive it.
#[test]
fn region_ini_round_trips_and_keeps_other_sections() {
    let d = std::env::temp_dir().join(format!("sc4region_ini_trip_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let ini = d.join("region.ini");
    std::fs::write(&ini, "[Notes]\nAuthor=Someone\n").unwrap();
    let ini = ini.to_str().unwrap();
    let a = RegionImpl::new();
    a.set_name(&EngineString::from_str("Round Trip"));
    a.set_base_terrain_type(Region_eBaseTerrainType(1));
    (a.water_min.set(12), a.water_max.set(200));
    a.save_config_to(ini);
    let b = RegionImpl::new();
    b.load_config_from(ini);
    assert_eq!(b.get_name().as_str(), "Round Trip");
    assert_eq!((b.base_terrain_type.get(), b.water_min.get(), b.water_max.get()), (1, 12, 200));
    let text = std::fs::read_to_string(ini).unwrap();
    assert!(text.contains("Author") && text.contains("Someone"), "{text}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Behaviour: hex parsing skips leading whitespace, accepts an optional `0x`/`0X`, stops at the first non-hex
/// character, and reads at most 8 digits.
/// Why: the `#hex` region names are parsed this way; a longer or malformed ID must not overflow.
#[test]
fn hex_ids_are_parsed_like_the_original() {
    let cases: [(&[u8], u32); 12] = [
        (b"1A2b", 0x1a2b),
        (b"  0x10", 0x10),
        (b"\t\n0XfF", 0xff),
        (b"123456789", 0x1234_5678),
        (b"0x123456789", 0x1234_5678),
        (b"ffffffff", u32::MAX),
        (b"12g4", 0x12),
        (b"", 0),
        (b"zz", 0),
        (b"0x", 0),
        (b"-1", 0),
        (b"0", 0),
    ];
    for (s, want) in cases {
        assert_eq!(atou32_hex(s), want, "{:?}", String::from_utf8_lossy(s));
    }
}

// --- File helpers ---------------------------------------------------------------------------------------------------

/// Behaviour: copying reproduces the file (across several 256 KiB blocks) and truncates a longer target; a source
/// path naming `.DS_Store` reports success without copying; without `overwrite` the copy fails whenever the source
/// exists; a missing source or target directory fails.
/// Why: overflow cities are moved to Downloads with this copy; the original's quirks decide which files move.
#[test]
fn file_copy_and_its_quirks() {
    let d = std::env::temp_dir().join(format!("sc4region_copy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = |n: &str| d.join(n).to_str().unwrap().to_string();
    let big: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(p("src.sc4"), &big).unwrap();
    std::fs::write(p("dst.sc4"), vec![7u8; 700_000]).unwrap();
    assert!(file_copy(&p("src.sc4"), &p("dst.sc4"), true));
    assert_eq!(std::fs::read(p("dst.sc4")).unwrap(), big);
    assert!(same_file_length(&p("src.sc4"), &p("dst.sc4")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(file_copy(&p("src.sc4"), &p("fresh.sc4"), true));
        let mode = std::fs::metadata(p("fresh.sc4")).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "a new copy is private to its owner");
    }
    assert!(file_copy(&p(".DS_Store"), &p("ds.copy"), true));
    assert!(!d.join("ds.copy").exists());
    assert!(!file_copy(&p("src.sc4"), &p("other.sc4"), false), "the source exists");
    assert!(!d.join("other.sc4").exists());
    assert!(!file_copy(&p("absent.sc4"), &p("other.sc4"), false));
    assert!(!file_copy(&p("absent.sc4"), &p("other.sc4"), true));
    assert!(!file_copy(&p("src.sc4"), &p("no/such/dir.sc4"), true));
    std::fs::write(p("empty.sc4"), b"").unwrap();
    assert!(file_copy(&p("empty.sc4"), &p("empty.copy"), true));
    assert_eq!(std::fs::read(p("empty.copy")).unwrap(), b"");
    assert!(!same_file_length(&p("src.sc4"), &p("empty.copy")));
    assert!(!same_file_length(&p("src.sc4"), &p("absent.sc4")));
    let _ = std::fs::remove_dir_all(&d);
}

/// Behaviour: a free download path is the path itself when nothing is there, else `<stem> (n)<ext>` with the first
/// free n; a dot in a directory name is not taken for an extension.
/// Why: two overflow cities with the same name must never overwrite each other in Downloads.
#[test]
fn free_download_paths_number_the_stem() {
    let d = std::env::temp_dir().join(format!("sc4region_free.path_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = |n: &str| d.join(n).to_str().unwrap().to_string();
    assert_eq!(free_download_path(&p("City - A.sc4")), p("City - A.sc4"));
    std::fs::write(p("City - A.sc4"), b"x").unwrap();
    assert_eq!(free_download_path(&p("City - A.sc4")), p("City - A (1).sc4"));
    std::fs::write(p("City - A (1).sc4"), b"x").unwrap();
    assert_eq!(free_download_path(&p("City - A.sc4")), p("City - A (2).sc4"));
    std::fs::write(p("noext"), b"x").unwrap();
    assert_eq!(free_download_path(&p("noext")), p("noext (1)"), "the directory's dot is not an extension");
    std::fs::write(p("a.b.sc4"), b"x").unwrap();
    assert_eq!(free_download_path(&p("a.b.sc4")), p("a.b (1).sc4"), "only the last dot");
    let _ = std::fs::remove_dir_all(&d);
}

/// Behaviour: a backslash separates directories in a free download path just as a slash does, so a dot in a
/// directory name before a backslash is not an extension: the number goes after the file name, not into the
/// directory.
/// Why: the game is a Windows program and its paths use backslashes (the temporary folder of a Windows run holds
/// dotted directory names); numbering the directory names a file in a directory that does not exist, and the
/// download copy fails.
#[test]
fn free_download_paths_take_a_backslash_for_a_directory_separator() {
    let d = std::env::temp_dir().join(format!("sc4region_free_backslash_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    // On Windows the path below is the file `noext` in the directory `dir.v1`; elsewhere it is one file whose name
    // holds the backslash. Either way the last dot sits before the backslash.
    std::fs::create_dir_all(d.join("dir.v1")).unwrap();
    let path = format!("{}\\noext", d.join("dir.v1").to_str().unwrap());
    std::fs::write(&path, b"x").unwrap();
    assert_eq!(free_download_path(&path), format!("{path} (1)"));
    let sc4 = format!("{}\\City - A.sc4", d.join("dir.v1").to_str().unwrap());
    std::fs::write(&sc4, b"x").unwrap();
    assert_eq!(free_download_path(&sc4), format!("{}\\City - A (1).sc4", d.join("dir.v1").to_str().unwrap()));
    let _ = std::fs::remove_dir_all(&d);
}

// --- Loading, reloading and deleting cities -------------------------------------------------------------------------

/// Behaviour: the directory loader reads every file whose extension is exactly `.sc4` (lower case), skips other
/// files and unreadable saves, and gives each city its save path; a missing directory fails.
/// Why: the region only manages its own saves; backups and other files in the folder are left alone.
#[test]
fn directory_loader_reads_only_saves() {
    let w = World::new("loader");
    let (r, dir) = w.region("Loader", &[]);
    std::fs::write(dir.join("a.sc4"), city_save(0, 0, 1, 1, 1, "A")).unwrap();
    std::fs::write(dir.join("b.sc4"), city_save(1, 0, 1, 1, 2, "B")).unwrap();
    std::fs::write(dir.join("c.SC4"), city_save(2, 0, 1, 1, 3, "C")).unwrap();
    std::fs::write(dir.join("d.sc4.bak"), city_save(3, 0, 1, 1, 4, "D")).unwrap();
    std::fs::write(dir.join("broken.sc4"), b"DBPF but not really").unwrap();
    let mut out = Vec::new();
    assert!(r.load_cities_from_directory(&mut out, &format!("{}/", dir.display())));
    let mut got: Vec<(i32, String)> = out
        .iter()
        .map(|c| {
            let mut p = EngineString::new();
            c.get_city_save_file_path(&mut p);
            (c.get_population(), Path::new(p.as_str()).file_name().unwrap().to_str().unwrap().to_string())
        })
        .collect();
    got.sort();
    assert_eq!(got, [(1, "a.sc4".to_string()), (2, "b.sc4".to_string())]);
    let mut none = Vec::new();
    assert!(!r.load_cities_from_directory(&mut none, &format!("{}/", w.root.join("Missing").display())));
    assert!(none.is_empty());
}

/// Behaviour: init places every city whose footprint a location takes; a city of the wrong width, off a corner or
/// on no location is moved to Downloads under its name; files that are not `.sc4` saves stay untouched.
/// Why: the region only shows cities that fit its layout; the others are kept for the player to place again.
#[test]
fn init_places_fitting_cities_and_moves_the_rest_to_downloads() {
    let w = World::new("init");
    let (r, dir) = w.region("Valley", &[(0, 0, 1), (2, 0, 0), (4, 0, 1), (6, 0, 0)]);
    let saves = [
        ("fits.sc4", city_save(0, 0, 2, 2, 100, "Fits")),
        ("single.sc4", city_save(2, 0, 1, 1, 200, "Single")),
        ("wrongsize.sc4", city_save(4, 0, 1, 1, 300, "Wrong")),
        ("offcorner.sc4", city_save(1, 1, 1, 1, 400, "Off")),
        ("nowhere.sc4", city_save(20, 20, 1, 1, 500, "Nowhere")),
        ("UPPER.SC4", city_save(6, 0, 1, 1, 600, "Upper")),
    ];
    for (name, bytes) in &saves {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(dir.join("notes.txt"), b"keep me").unwrap();
    assert!(RegionInterface::init(&*r));
    assert_eq!(population_at(&r, 1, 1), Some(100));
    assert_eq!(population_at(&r, 2, 0), Some(200));
    assert_eq!(population_at(&r, 4, 0), None);
    assert_eq!(population_at(&r, 6, 0), None, "an upper-case extension is not loaded");
    assert_eq!(population_at(&r, 20, 20), None);
    assert_eq!(r.cells.borrow().len(), 5);
    assert!(r.city_list.borrow().is_empty());
    let mut path = EngineString::new();
    r.get_city(0, 0).unwrap().get_city_save_file_path(&mut path);
    assert!(path.as_str().ends_with("fits.sc4"), "{}", path.as_str());
    assert_eq!(files(&dir), ["UPPER.SC4", "fits.sc4", "notes.txt", "single.sc4"]);
    assert_eq!(w.downloads(), ["City - Nowhere.sc4", "City - Off.sc4", "City - Wrong.sc4"]);
    let moved = std::fs::read(w.root.join("Downloads/City - Wrong.sc4")).unwrap();
    assert_eq!(moved, saves[2].1, "the save moves unchanged");
}

/// Behaviour: a region without locations places nothing, so init reports no city and every save goes to Downloads;
/// two cities of the same name do not overwrite each other there.
/// Why: a region whose config.bmp was replaced keeps its players' cities in Downloads instead of losing them.
#[test]
fn init_without_locations_moves_every_city() {
    let w = World::new("nolocs");
    let (r, dir) = w.region("Bare", &[]);
    std::fs::write(dir.join("one.sc4"), city_save(0, 0, 1, 1, 1, "Twin")).unwrap();
    std::fs::write(dir.join("two.sc4"), city_save(1, 0, 1, 1, 2, "Twin")).unwrap();
    assert!(!RegionInterface::init(&*r));
    assert!(r.cells.borrow().is_empty());
    assert!(files(&dir).is_empty());
    let got = w.downloads();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.iter().all(|n| n.starts_with("City - Twin")), "{got:?}");
}

/// Behaviour: init loads the directory once; a save added later appears only after shutdown (which empties the
/// cells and writes region.ini) and a new init.
/// Why: the region screen opens a region once and reopens it to pick up imported cities.
#[test]
fn init_loads_once_until_shutdown() {
    let w = World::new("once");
    let (r, dir) = w.region("Once", &[(0, 0, 0), (1, 0, 0)]);
    std::fs::write(dir.join("a.sc4"), city_save(0, 0, 1, 1, 10, "A")).unwrap();
    assert!(RegionInterface::init(&*r));
    std::fs::write(dir.join("b.sc4"), city_save(1, 0, 1, 1, 20, "B")).unwrap();
    assert!(RegionInterface::init(&*r));
    assert_eq!(population_at(&r, 1, 0), None, "not read again");
    assert!(RegionInterface::shutdown(&*r));
    assert!(r.cells.borrow().is_empty());
    assert!(dir.join("region.ini").is_file());
    assert!(RegionInterface::init(&*r));
    assert_eq!((population_at(&r, 0, 0), population_at(&r, 1, 0)), (Some(10), Some(20)));
}

/// Behaviour: removing a city takes it off the map and keeps its save; deleting a city also deletes its save.
/// Why: removing is used while moving cities between regions; only deleting is permanent.
#[test]
fn remove_keeps_the_save_and_delete_removes_it() {
    let w = World::new("delete_city");
    let (r, dir) = w.region("Mixed", &[(0, 0, 0), (1, 0, 0)]);
    std::fs::write(dir.join("keep.sc4"), city_save(0, 0, 1, 1, 1, "Keep")).unwrap();
    std::fs::write(dir.join("gone.sc4"), city_save(1, 0, 1, 1, 2, "Gone")).unwrap();
    assert!(RegionInterface::init(&*r));
    let mut keep = r.get_city(0, 0);
    RegionInterface::remove_city(&*r, &mut keep);
    assert!(keep.is_none() && r.get_city(0, 0).is_none());
    assert!(dir.join("keep.sc4").is_file());
    let mut gone = r.get_city(1, 0);
    RegionInterface::delete_city(&*r, &mut gone);
    assert!(gone.is_none() && r.get_city(1, 0).is_none());
    assert!(!dir.join("gone.sc4").exists());
    assert!(r.cells.borrow().is_empty());
}

/// Behaviour: reloading reads the save again and re-inserts the city at the position the save now holds; a save
/// that can no longer be read leaves the city off the map.
/// Why: after a city is played, the region shows its new statistics (and a moved city its new place) without a
/// full region reload.
#[test]
fn reload_reads_the_save_again() {
    let w = World::new("reload");
    let (r, dir) = w.region("Reload", &[(0, 0, 1), (4, 4, 1)]);
    let save = dir.join("a.sc4");
    std::fs::write(&save, city_save(0, 0, 2, 2, 10, "A")).unwrap();
    assert!(RegionInterface::init(&*r));
    std::fs::write(&save, city_save(0, 0, 2, 2, 99, "A")).unwrap();
    let mut c = r.get_city(0, 0);
    RegionInterface::reload_city(&*r, &mut c);
    assert_eq!(c.as_ref().map(|c| c.get_population()), Some(99));
    assert!(Rc::ptr_eq(c.as_ref().unwrap(), &r.get_city(1, 1).unwrap()));
    std::fs::write(&save, city_save(4, 4, 2, 2, 7, "A")).unwrap();
    RegionInterface::reload_city(&*r, &mut c);
    assert_eq!(population_at(&r, 0, 0), None);
    assert_eq!(population_at(&r, 5, 5), Some(7));
    let mut path = EngineString::new();
    c.as_ref().unwrap().get_city_save_file_path(&mut path);
    assert_eq!(Path::new(path.as_str()), save.as_path());
    std::fs::write(&save, b"corrupt").unwrap();
    RegionInterface::reload_city(&*r, &mut c);
    assert!(c.is_none());
    assert!(r.cells.borrow().is_empty());
}

/// Behaviour: creating a region names its directory after the region, adding ` (2)`, ` (3)`... while that directory
/// is taken, and creates it; the region keeps the name it was given.
/// Why: two regions with the same name must never share a directory.
#[test]
fn created_regions_get_free_directories() {
    let w = World::new("create");
    std::fs::create_dir_all(w.root.join("Taken")).unwrap();
    let dirs: Vec<String> = (0..3)
        .map(|_| RegionImpl::create_region(&EngineString::from_str("Hills")).get_directory_name().as_str().to_string())
        .collect();
    assert_eq!(dirs, ["Hills", "Hills (2)", "Hills (3)"]);
    for d in &dirs {
        assert!(w.root.join(d).is_dir(), "{d}");
    }
    let taken = RegionImpl::create_region(&EngineString::from_str("Taken"));
    assert_eq!(taken.get_directory_name().as_str(), "Taken (2)");
    assert_eq!(taken.get_name().as_str(), "Taken");
}

/// Behaviour: deleting a region deletes its cities' saves, removes its directory with everything left in it, and
/// empties its map.
/// Why: a deleted region must not come back on the next start, not even as an empty one.
#[test]
fn deleting_a_region_removes_its_directory_and_cities() {
    let w = World::new("delete_region");
    let (r, dir) = w.region("Doomed", &[(0, 0, 0)]);
    std::fs::write(dir.join("a.sc4"), city_save(0, 0, 1, 1, 1, "A")).unwrap();
    std::fs::write(dir.join("Unrelated.SC4"), b"x").unwrap();
    std::fs::write(dir.join("region.ini"), "[Regional Settings]\nName=Doomed\n").unwrap();
    std::fs::write(dir.join("config.bmp"), b"BM").unwrap();
    assert!(RegionInterface::init(&*r));
    RegionInterface::delete(&*r);
    assert!(!dir.exists());
    assert!(r.cells.borrow().is_empty());
    assert!(w.downloads().is_empty(), "nothing is moved on delete");
}
