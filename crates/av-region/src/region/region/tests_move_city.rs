use super::*;
use std::path::{Path, PathBuf};

thread_local! {
    static TARGET: RefCell<String> = const { RefCell::new(String::new()) };
}

fn city(x: i32, y: i32, w: i32, h: i32, serial: u32, path: &Path) -> Rc<dyn RegionalCityInterface> {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        (d.tile_x, d.tile_y, d.size_x, d.size_y) = (x, y, w, h);
        d.city_serial_number = serial;
        d.save_file_path = path.to_str().unwrap().to_string();
    }
    c
}

/// Seams that keep `move_city_impl` inside the test's directory: no nation, no resource manager, and the region's
/// own shutdown/init replaced.
struct Seams(RegionSeams);

impl Seams {
    fn install(target: &Path) -> Seams {
        TARGET.with(|t| *t.borrow_mut() = target.to_str().unwrap().to_string());
        let saved = region_seams();
        set_region_seams(RegionSeams {
            read_regional_city: |_| Some(RegionalCity::new() as Rc<dyn RegionalCityInterface>),
            write_regional_city: |_, _| true,
            create_city_serial_number: || 900,
            save_path_for_city: |_, _, out| *out = TARGET.with(|t| EngineString::from_str(&t.borrow())),
            virtual_shutdown: Some(|_| true),
            virtual_init: Some(|_| true),
            ..saved
        });
        Seams(saved)
    }
}

impl Drop for Seams {
    fn drop(&mut self) {
        set_region_seams(self.0);
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("sc4_move_city_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Behaviour: when the moved city's file cannot be renamed, the city that was under the target keeps its save.
#[test]
fn failed_rename_keeps_the_displaced_city() {
    let dir = Dir::new("rename_fails");
    let victim = dir.file("victim.sc4", b"victim");
    let moved = dir.file("moved.sc4", b"moved");
    // The target is inside a directory that does not exist, so the rename fails.
    let _seams = Seams::install(&dir.0.join("missing/target.sc4"));
    let region = RegionImpl::new();
    region.insert_city(Some(&city(2, 2, 1, 1, 1, &victim)));
    assert!(!region.move_city_impl(None, &city(0, 0, 1, 1, 2, &moved), 2, 2));
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
    assert_eq!(std::fs::read(&moved).unwrap(), b"moved");
    assert_eq!(dir.names(), ["moved.sc4", "victim.sc4"], "no backup is left behind");
}

/// Behaviour: a 4x4 city moved over two small cities, neither on its corner cell, replaces both.
#[test]
fn whole_footprint_is_displaced_after_a_successful_move() {
    let dir = Dir::new("footprint");
    let a = dir.file("a.sc4", b"a");
    let b = dir.file("b.sc4", b"b");
    let outside = dir.file("outside.sc4", b"outside");
    let moved = dir.file("moved.sc4", b"moved");
    let target = dir.0.join("target.sc4");
    let _seams = Seams::install(&target);
    let region = RegionImpl::new();
    region.insert_city(Some(&city(5, 4, 1, 1, 1, &a)));
    region.insert_city(Some(&city(7, 7, 1, 1, 2, &b)));
    region.insert_city(Some(&city(8, 4, 1, 1, 3, &outside)));
    assert!(region.move_city_impl(None, &city(0, 0, 4, 4, 4, &moved), 4, 4));
    assert!(region.get_city(5, 4).is_none() && region.get_city(7, 7).is_none());
    assert!(region.get_city(8, 4).is_some());
    assert_eq!(std::fs::read(&target).unwrap(), b"moved");
    assert_eq!(dir.names(), ["outside.sc4", "target.sc4"]);
}

/// Behaviour: when a 4x4 move over two cities fails, both survive.
#[test]
fn failed_rename_keeps_every_city_under_the_footprint() {
    let dir = Dir::new("footprint_fails");
    let a = dir.file("a.sc4", b"a");
    let b = dir.file("b.sc4", b"b");
    let moved = dir.file("moved.sc4", b"moved");
    let _seams = Seams::install(&dir.0.join("missing/target.sc4"));
    let region = RegionImpl::new();
    region.insert_city(Some(&city(4, 4, 1, 1, 1, &a)));
    region.insert_city(Some(&city(6, 6, 1, 1, 2, &b)));
    assert!(!region.move_city_impl(None, &city(0, 0, 4, 4, 3, &moved), 4, 4));
    assert_eq!(std::fs::read(&a).unwrap(), b"a");
    assert_eq!(std::fs::read(&b).unwrap(), b"b");
    assert_eq!(dir.names(), ["a.sc4", "b.sc4", "moved.sc4"]);
}

/// Behaviour: a save that is in the folder but not in the region (left in place for a disabled mod) is not
/// overwritten when the moved city would get the same file name.
#[test]
fn move_does_not_overwrite_a_file_outside_the_cell_map() {
    let dir = Dir::new("name_taken");
    let hidden = dir.file("target.sc4", b"hidden");
    let moved = dir.file("moved.sc4", b"moved");
    let _seams = Seams::install(&hidden);
    let region = RegionImpl::new();
    assert!(region.move_city_impl(None, &city(0, 0, 1, 1, 1, &moved), 1, 1));
    assert_eq!(std::fs::read(&hidden).unwrap(), b"hidden");
    assert_eq!(std::fs::read(dir.0.join("target (1).sc4")).unwrap(), b"moved");
}

/// Behaviour: 1x1 and 1xN location layouts have no area, so the bounding rectangle is all zero, and the footprint
/// check of a 1xN city covers every one of its cells.
#[test]
fn single_cell_and_single_column_rects() {
    let region = RegionImpl::new();
    let zero = GridRect::<i32>::default();
    let mut rect = zero;
    for locations in [vec![(3, 4)], vec![(3, 0), (3, 1), (3, 2)]] {
        *region.locations.borrow_mut() = locations.iter().map(|&(x, y)| Region_cLocation { x, y, size: 0 }).collect();
        region.get_bounding_rect(&mut rect);
        assert_eq!((rect.x1, rect.y1, rect.x2, rect.y2), (zero.x1, zero.y1, zero.x2, zero.y2));
    }
    let dir = Dir::new("column");
    region.insert_city(Some(&city(3, 2, 1, 1, 1, &dir.0.join("one.sc4"))));
    assert!(region.is_city_space_occupied(&*city(3, 0, 1, 3, 2, &dir.0.join("column.sc4"))));
    assert!(!region.is_city_space_occupied(&*city(4, 0, 1, 3, 3, &dir.0.join("beside.sc4"))));
}

/// A minimal save: a DBPF holding one record under the given key.
fn save_with_record(tgi: persist::dbpf::TGI) -> Vec<u8> {
    let mut file = std::io::Cursor::new(Vec::new());
    let mut writer = persist::DBPFWriter::new();
    writer.write_record(&mut file, tgi, &[1, 2, 3]).unwrap();
    writer.flush(&mut file).unwrap();
    file.into_inner()
}

const STAMP: persist::dbpf::TGI = persist::dbpf::TGI { type_id: 0x5c40_d001, group_id: 0, instance_id: 0x6a5e_fa71 };

/// Behaviour: only the compatibility stamp's exact key counts; other mod records and non-saves do not.
#[test]
fn compat_stamp_detection() {
    let dir = Dir::new("stamp_detect");
    let stamped = dir.file("stamped.sc4", &save_with_record(STAMP));
    let other = dir.file("other.sc4", &save_with_record(persist::dbpf::TGI { instance_id: 7, ..STAMP }));
    let junk = dir.file("junk.sc4", b"not a save");
    let has = |p: &Path| city_file_has_compat_stamp(p.to_str().unwrap());
    assert!(has(&stamped));
    assert!(!has(&other) && !has(&junk) && !has(&dir.0.join("absent.sc4")));
}

/// Behaviour: a city that does not fit the layout but carries the stamp stays where it is on region load, instead of
/// being copied to the download directory and deleted.
#[test]
fn stamped_overflow_city_stays_in_place() {
    let dir = Dir::new("stamp_load");
    let bytes = save_with_record(STAMP);
    let path = dir.file("giant.sc4", &bytes);
    let region = RegionImpl::new();
    // No location accepts it, as for a custom-size city whose mod is off. No nation is set up: reaching the
    // download directory would panic.
    let c = city(0, 0, 8, 8, 1, &path);
    framework::refcount::add_ref(&*c);
    region.city_list.borrow_mut().push(c);
    region.move_overflow_cities_to_download_directory();
    assert!(region.city_list.borrow().is_empty());
    assert!(region.cells.borrow().is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
