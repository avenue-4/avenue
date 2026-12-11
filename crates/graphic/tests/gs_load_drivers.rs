//! Loads the graphics driver list from the driver settings file. It uses the "Graphics Drivers" entries when present, otherwise the three built-in drivers.
//! For each driver it requests the class object, then calls Init, `GetError` and Shutdown on it.
//! The default driver is chosen from the "Current Graphics Driver" / "Driver" properties, keyed by the IDs 0xBADB6906 and 0x7ACA35C6.

mod support;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use graphic::simgl::driver::GDriverInterface;
use graphic::simgl::graphic_system::{CLSID_DEFAULT_GDRIVER, CLSID_FALLBACK_GDRIVER, GraphicSystemImpl, sscanf_hex};
use support::{RecordingDriver, driver};

/// A fresh empty directory under the system temp dir, with a trailing '/'.
fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc4-gs-load-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn dir_str(d: &Path) -> String {
    format!("{}/", d.display())
}

/// The class object lookup: `drivers` by class ID; every ID asked for goes
/// to `asked`.
fn lookup(gs: &GraphicSystemImpl, drivers: Vec<(u32, Rc<RecordingDriver>)>) -> Rc<RefCell<Vec<u32>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let a = asked.clone();
    gs.set_driver_class_object(Some(Rc::new(move |clsid| {
        a.borrow_mut().push(clsid);
        drivers.iter().find(|(id, _)| *id == clsid).map(|(_, d)| d.clone() as Rc<dyn GDriverInterface>)
    })));
    asked
}

fn one_mode() -> Rc<RecordingDriver> {
    driver(&[(640, 480, 32, false)])
}

fn is(gs: &GraphicSystemImpl, d: &Rc<RecordingDriver>) -> bool {
    gs.gdriver().is_some_and(|g| std::ptr::eq(Rc::as_ptr(&g).cast::<u8>(), Rc::as_ptr(d).cast::<u8>()))
}

#[test]
fn without_an_ini_the_built_in_entries_load_and_dx7_is_the_default() {
    let dir = temp_dir("builtin");
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    let (soft, dx7) = (one_mode(), one_mode());
    let asked = lookup(&gs, vec![(CLSID_FALLBACK_GDRIVER, soft.clone()), (CLSID_DEFAULT_GDRIVER, dx7.clone())]);
    assert!(gs.load_all_drivers());
    assert_eq!(*asked.borrow(), vec![0xC455_4841, 0x7ACA_35C6, 0xBADB_6906]);
    assert_eq!((soft.inits.get(), dx7.inits.get()), (1, 1));
    assert!(gs.get_gdriver_by_id(CLSID_FALLBACK_GDRIVER).is_some());
    assert!(gs.get_gdriver_by_id(CLSID_DEFAULT_GDRIVER).is_some());
    assert!(gs.get_gdriver_by_id(0xC455_4841).is_none());
    assert!(is(&gs, &dx7));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_settings_path_becomes_the_app_directory_ini() {
    let dir = temp_dir("adir");
    std::fs::write(dir.join("GZGraphic2.ini"), "[Graphics Drivers]\nA = Foo.dll, 00001234\n").unwrap();
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    let d = one_mode();
    let asked = lookup(&gs, vec![(0x1234, d.clone())]);
    // The set path does not exist: it is replaced as well.
    gs.set_driver_settings_ini_file_path(&format!("{}missing.ini", dir_str(&dir)));
    // Neither 0xBADB6906 nor 0x7ACA35C6 is loaded: no driver.
    assert!(!gs.load_all_drivers());
    assert_eq!(*asked.borrow(), vec![0x1234]);
    assert!(gs.get_gdriver_by_id(0x1234).is_some());
    assert!(gs.gdriver().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_graphics_drivers_section_is_enumerated_and_current_driver_read() {
    let dir = temp_dir("section");
    let ini = dir.join("SimCity 4.ini");
    std::fs::write(
        &ini,
        "[Graphics Drivers]\nA = Foo.dll, 12345678\n; comment\nB=Bar.dll,0x0000ABCD\nC = NoComma\n[Current Graphics Driver]\nDriver = 0000abcd\n",
    )
    .unwrap();
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory("/nowhere/");
    gs.set_driver_settings_ini_file_path(ini.to_str().unwrap());
    let (a, b) = (one_mode(), one_mode());
    let asked = lookup(&gs, vec![(0x1234_5678, a.clone()), (0xABCD, b.clone())]);
    assert!(gs.load_all_drivers());
    // "NoComma": nothing after a ',' scans, class ID 0.
    assert_eq!(*asked.borrow(), vec![0x1234_5678, 0xABCD, 0]);
    assert!(is(&gs, &b));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_driver_reporting_an_error_is_shut_down_and_not_kept() {
    let dir = temp_dir("error");
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    let (soft, dx7) = (one_mode(), one_mode());
    dx7.error.set(7);
    lookup(&gs, vec![(CLSID_FALLBACK_GDRIVER, soft.clone()), (CLSID_DEFAULT_GDRIVER, dx7.clone())]);
    assert!(gs.load_all_drivers());
    assert_eq!((dx7.inits.get(), dx7.shutdowns.get()), (1, 1));
    assert!(gs.get_gdriver_by_id(CLSID_DEFAULT_GDRIVER).is_none());
    // The fallback is chosen.
    assert!(is(&gs, &soft));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_registered_class_is_not_replaced_and_a_set_default_wins() {
    let dir = temp_dir("preset");
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    let (pre, other, dx7) = (one_mode(), one_mode(), one_mode());
    gs.add_gdriver(pre.clone() as Rc<dyn GDriverInterface>); // under 0xBADB6906
    lookup(&gs, vec![(CLSID_DEFAULT_GDRIVER, dx7.clone()), (0x55, other.clone())]);
    gs.set_default_driver_class_id(CLSID_DEFAULT_GDRIVER);
    assert!(gs.load_all_drivers());
    // Init ran on the class object, the map kept the first driver.
    assert_eq!(dx7.inits.get(), 1);
    assert!(is(&gs, &pre));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_set_default_falls_back_to_dx7() {
    let dir = temp_dir("missing-default");
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    let dx7 = one_mode();
    lookup(&gs, vec![(CLSID_DEFAULT_GDRIVER, dx7.clone())]);
    gs.set_default_driver_class_id(0x5555_5555);
    assert!(gs.load_all_drivers());
    assert!(is(&gs, &dx7));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_class_object_lookup_nothing_loads() {
    let dir = temp_dir("nolookup");
    let gs = GraphicSystemImpl::new();
    gs.set_app_directory(&dir_str(&dir));
    assert!(!gs.load_all_drivers());
    assert!(gs.get_gdriver_by_index(0).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A front end with one driver for every `SimGL` class ID: whichever of the three the ini names as
/// current, a driver is selected.
#[test]
fn any_simgl_driver_can_be_the_current_one_when_all_resolve() {
    const OPENGL: u32 = 0xC455_4841;
    for current in [CLSID_DEFAULT_GDRIVER, OPENGL, CLSID_FALLBACK_GDRIVER] {
        let dir = temp_dir(&format!("current-{current:08x}"));
        let ini = dir.join("SimCity 4.ini");
        std::fs::write(&ini, format!("[Current Graphics Driver]\nDriver = {current:08X}\n")).unwrap();
        let gs = GraphicSystemImpl::new();
        gs.set_app_directory(&dir_str(&dir));
        gs.set_driver_settings_ini_file_path(ini.to_str().unwrap());
        let d = one_mode();
        lookup(&gs, [CLSID_DEFAULT_GDRIVER, OPENGL, CLSID_FALLBACK_GDRIVER].map(|id| (id, d.clone())).to_vec());
        assert!(gs.load_all_drivers(), "{current:08X}");
        assert!(gs.get_gdriver_by_id(current).is_some(), "{current:08X}");
        assert!(is(&gs, &d), "{current:08X}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn callback_driver_load_reads_the_class_id_after_the_comma() {
    let gs = GraphicSystemImpl::new();
    let d = one_mode();
    let asked = lookup(&gs, vec![(0xBADB_6906, d.clone())]);
    gs.callback_driver_load("ignored", "SimGLDx7.dll,  BADB6906");
    gs.callback_driver_load("", "x.dll, zz");
    assert_eq!(*asked.borrow(), vec![0xBADB_6906, 0]);
    assert_eq!(d.inits.get(), 1);
    assert!(gs.get_gdriver_by_id(0xBADB_6906).is_some());
}

#[test]
fn sscanf_hex_follows_scanf_percent_x() {
    assert_eq!(sscanf_hex("  C4554841"), Some(0xC455_4841));
    assert_eq!(sscanf_hex("0x7aca35c6"), Some(0x7ACA_35C6));
    assert_eq!(sscanf_hex("\t12g"), Some(0x12));
    assert_eq!(sscanf_hex("-1"), Some(0xFFFF_FFFF));
    assert_eq!(sscanf_hex("123456789"), Some(0x2345_6789));
    assert_eq!(sscanf_hex("FFFFFFFFFFFFFFFFFF"), Some(0xFFFF_FFFF));
    assert_eq!(sscanf_hex(""), None);
    assert_eq!(sscanf_hex(" zz"), None);
}
