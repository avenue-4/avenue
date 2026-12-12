//! Covers the leaf steps of pre-framework initialisation. The constructor, file-name getters and user data directory lookup are exercised directly; the other steps have their own tests below.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

mod common;

use avenue::app::Application;
use avenue::app::pre_init::{
    FILE_SYSTEM_IID, FILE_SYSTEM_SERVICE_ID, FileSystemDirs, clear_code_plugin_libraries, code_plugin_libraries,
    cursor_mode_from_value, debug_level_from_command_line, get_user_data_directory,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc4app_pre_init_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn dir_str(p: &std::path::Path) -> String {
    format!("{}/", p.display())
}

/// Reads the `DebugLevel` setting, lowercased before comparison. `none` sets the debug level to 0, `logging` sets it to 1, and any other value sets it to 2.
/// The user data directory is the Documents folder with `SimCity 4/` appended. This is not exercised by the test because its Foundation dependency cannot be linked.
#[test]
fn user_data_directory() {
    let mut s = String::new();
    get_user_data_directory(None, &mut s, false);
    // The port's Documents folder is the sandbox (crate::platform::documents_folder).
    assert_eq!(s, format!("{}/SimCity 4/", avenue::platform::documents_folder().unwrap()));
    // HOME on Unix; USERPROFILE on Windows, where HOME is usually unset.
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).expect("a home folder");
    assert!(!s.starts_with(&format!("{home}/Documents/")));
}

#[test]
fn debug_level_switch() {
    let a = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    assert_eq!(debug_level_from_command_line(&a("SC4")), None);
    assert_eq!(debug_level_from_command_line(&a("SC4 -DebugLevel:none")), Some(0));
    assert_eq!(debug_level_from_command_line(&a("SC4 -debuglevel:NONE")), Some(0));
    assert_eq!(debug_level_from_command_line(&a("SC4 /DebugLevel:Logging")), Some(1));
    assert_eq!(debug_level_from_command_line(&a("SC4 -DebugLevel:full")), Some(2));
    assert_eq!(debug_level_from_command_line(&a("SC4 -DebugLevel:\"none\"")), Some(0));
}

/// Parses the `cursormode` setting. `on`, an empty value, or a value starting with `e` or `y` selects hardware. `off` or a value starting with `n` selects none. `blit` or a value starting with `b` selects blit.
#[test]
fn cursor_mode_values() {
    assert_eq!(cursor_mode_from_value("on"), (true, false));
    assert_eq!(cursor_mode_from_value(""), (true, false));
    assert_eq!(cursor_mode_from_value("yes"), (true, false));
    assert_eq!(cursor_mode_from_value("enabled"), (true, false));
    assert_eq!(cursor_mode_from_value("off"), (false, false));
    assert_eq!(cursor_mode_from_value("no"), (false, false));
    assert_eq!(cursor_mode_from_value("blit"), (false, true));
    assert_eq!(cursor_mode_from_value("bitmap"), (false, true));
    assert_eq!(cursor_mode_from_value("x"), (false, false));
}

/// Scans for `*.so` plugins. A plugin with no matching `<stem>.ini` is added. If the ini exists, the plugin is added only when `[Admin] Enabled` is absent; a value of `false` (any case) or `0` skips it.
/// A path already in the plugin list is skipped. Returns the number of plugins added, or 0 if the directory is missing.
#[test]
fn add_code_plugins_scans_so_files() {
    clear_code_plugin_libraries();
    let d = tmp("plugins");
    for f in ["a.so", "b.so", "c.so", "d.so", "e.so", "readme.txt", "x.dat"] {
        std::fs::write(d.join(f), b"").unwrap();
    }
    std::fs::write(d.join("b.ini"), "[Admin]\nEnabled=FALSE\n").unwrap();
    std::fs::write(d.join("c.ini"), "[Admin]\nEnabled=0\n").unwrap();
    std::fs::write(d.join("d.ini"), "[Other]\nX=1\n").unwrap();
    std::fs::write(d.join("e.ini"), "[Admin]\nEnabled=1\n").unwrap();
    let app = Application::new("SimCity 4");
    let dir = dir_str(&d);
    assert_eq!(app.add_code_plugins_count(&dir), 3);
    let libs = code_plugin_libraries();
    assert_eq!(libs, vec![format!("{dir}a.so"), format!("{dir}d.so"), format!("{dir}e.so")]);
    // Already registered: nothing new.
    assert_eq!(app.add_code_plugins_count(&dir), 0);
    assert!(!app.add_code_plugins(&format!("{dir}missing/")));
    // Empty argument: plugin dir + user plugin dir (both empty here except user).
    *app.directories().plugin.borrow_mut() = dir.clone();
    clear_code_plugin_libraries();
    *app.directories().user_data.borrow_mut() = dir_str(&tmp("nouser"));
    assert_eq!(app.add_code_plugins_count(""), 3);
    let _ = std::fs::remove_dir_all(&d);
}

struct FakeFs {
    app: String,
    data: String,
    plugin: String,
}
impl FileSystemDirs for FakeFs {
    fn app_directory(&self) -> String {
        self.app.clone()
    }
    fn data_directory(&self) -> String {
        self.data.clone()
    }
    fn plugin_directory(&self) -> String {
        self.plugin.clone()
    }
    fn cd_app_directory(&self) -> String {
        format!("{}cd/", self.app)
    }
    fn cd_data_directory(&self) -> String {
        format!("{}cd/", self.data)
    }
}

fn register_fs(app: &str, data_dir: &str, plugin: &str) {
    let fs: Rc<dyn FileSystemDirs> = Rc::new(FakeFs { app: app.into(), data: data_dir.into(), plugin: plugin.into() });
    av_iface::prelude::ctx().add_service_face_any::<dyn FileSystemDirs>(FILE_SYSTEM_SERVICE_ID, FILE_SYSTEM_IID, fs);
}

/// Runs only once. Finds the app's ini file in the application directory and checks that the `Data` and `PlugIn` entries in its `[Directories]` section name directories under the application directory. Those values are treated as valid.
#[test]
fn ini_fix_up() {
    let d = tmp("ini");
    let app_dir = dir_str(&d);
    register_fs(&app_dir, &format!("{app_dir}GameData/"), &format!("{app_dir}Plugins/"));
    // No ini.
    let app = Application::new("SimCity 4");
    assert!(!app.find_and_possibly_fix_ini_files());
    // Ini with both directories present.
    std::fs::create_dir_all(d.join("GameData")).unwrap();
    std::fs::create_dir_all(d.join("Plugins")).unwrap();
    std::fs::write(d.join("SimCity 4.ini"), "[Directories]\nData=GameData\nPlugIn=Plugins\n").unwrap();
    let app = Application::new("SimCity 4");
    assert!(app.find_and_possibly_fix_ini_files());
    // Checked once: the second call returns at once.
    assert!(!app.find_and_possibly_fix_ini_files());
    // Ini naming a missing data directory.
    std::fs::write(d.join("SimCity 4.ini"), "[Directories]\nData=Nope\n").unwrap();
    let app = Application::new("SimCity 4");
    assert!(!app.find_and_possibly_fix_ini_files());
    // A .cfg alone is not read by this function.
    std::fs::remove_file(d.join("SimCity 4.ini")).unwrap();
    std::fs::write(d.join("SimCity 4.cfg"), b"").unwrap();
    let app = Application::new("SimCity 4");
    assert!(!app.find_and_possibly_fix_ini_files());
    let _ = std::fs::remove_dir_all(&d);
}

/// Copies the file-system directories. Any that are empty get defaults: the data directory plus `Plugins/`, the CD data directory plus `Plugins/`, and the data directory plus `Sku_Data/`.
#[test]
fn setup_directories_from_fs() {
    register_fs("/A/", "/D/", "/P/");
    let app = Application::new("SimCity 4");
    *app.directories().user_data.borrow_mut() = "/U/".into();
    app.setup_directories();
    // The FS part ran after the bundle part.
    assert_eq!(app.get_app_directory(), "/A/");
    assert_eq!(app.get_cd_app_directory(), "/A/cd/");
    assert_eq!(app.get_data_directory(-1), "/D/");
    assert_eq!(app.get_cd_data_directory(-1), "/D/cd/");
    assert_eq!(app.get_plugin_directory(), "/D/Plugins/");
    assert_eq!(app.get_cd_plugin_directory(), "/D/cd/Plugins/");
    assert_eq!(app.get_sku_specific_directory(), "/D/Sku_Data/");
    assert!(app.get_user_data_directory().ends_with("/Documents/SimCity 4/"));
    assert_ne!(app.get_app_name(), "");
}

/// Checks language ids 1 to 43 on the real `GameData`. A language is registered when `*.str*` or `*.dat` files exist in the data directory plus the directory name plus `/`. Skipped when the game is not installed.
#[test]
fn languages_from_real_game_data() {
    use framework::language::{LANGUAGE_MANAGER_IID, LANGUAGE_SERVICE_ID, LanguageManager};
    let Some(gd) = common::game_data_dir() else {
        eprintln!("skip: no GameData");
        return;
    };
    let gd = gd.to_string_lossy().into_owned();
    let lm = Rc::new(RefCell::new(LanguageManager::new()));
    av_iface::prelude::ctx().add_service_face_any(LANGUAGE_SERVICE_ID, LANGUAGE_MANAGER_IID, lm.clone());
    let app = Application::new("SimCity 4");
    *app.directories().data.borrow_mut() = format!("{}/", gd.trim_end_matches('/'));
    app.find_and_register_all_available_languages();
    let english = lm.borrow().get_language_id_from_english_name("English").unwrap();
    assert!(lm.borrow().get_available_languages().contains(&english));
}
