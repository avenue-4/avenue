//! Start-up pre-framework initialisation: single instance, debug level, logging, RZSTD_* environment, code plugins, languages, and ini/cfg fix-up.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use super::Application;

/// The file-system service's directory getters, as used by pre-init and the ini fix-up. Each returns a C string with its trailing separator.
pub trait FileSystemDirs {
    fn app_directory(&self) -> String;
    fn data_directory(&self) -> String;
    fn plugin_directory(&self) -> String;
    fn cd_app_directory(&self) -> String;
    fn cd_data_directory(&self) -> String;
}

pub const FILE_SYSTEM_SERVICE_ID: u32 = 0x2073_215d;
pub const FILE_SYSTEM_IID: u32 = 0xe020_3660;

/// `FS()`.
pub fn file_system() -> Option<Rc<dyn FileSystemDirs>> {
    av_iface::prelude::ctx().service_face::<dyn FileSystemDirs>(FILE_SYSTEM_SERVICE_ID, FILE_SYSTEM_IID)
}

thread_local! {
    /// The libraries registered with COM from the code plugin scan, i.e. the list
    /// that COM hands back when asked for them. The Mac `.so` code plugins are x86 dylibs the
    /// port does not load: the path is
    /// recorded (and logged) and nothing else happens.
    static CODE_PLUGIN_LIBRARIES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What `AddCodePlugins` registered so far, in order.
pub fn code_plugin_libraries() -> Vec<String> {
    CODE_PLUGIN_LIBRARIES.with(|l| l.borrow().clone())
}

/// Clears the list above (tests).
pub fn clear_code_plugin_libraries() {
    CODE_PLUGIN_LIBRARIES.with(|l| l.borrow_mut().clear());
}

/// Switch prefixes of CmdLine ("/-\\").
const SWITCH_PREFIXES: &[u8] = b"/-\\";

/// Reads a command-line switch of the form `name:value`. The prefix and the name are matched case-insensitively, and the value is returned with its quotes removed.
/// Same rule as the command-line parser in the preferences module.
pub(crate) fn switch_value(args: &[String], name: &str) -> Option<String> {
    let n = name.len();
    if n == 0 {
        return None;
    }
    for a in args.iter().map(std::string::String::as_bytes) {
        if a.is_empty() || !SWITCH_PREFIXES.contains(&a[0]) || a.len() < n + 3 || a[n + 1] != b':' {
            continue;
        }
        if !a[1..=n].eq_ignore_ascii_case(name.as_bytes()) {
            continue;
        }
        let mut v = &a[n + 2..];
        if v.len() >= 2 && matches!(v[0], b'"' | b'\'') && matches!(v[v.len() - 1], b'"' | b'\'') {
            v = &v[1..v.len() - 1];
        }
        return Some(String::from_utf8_lossy(v).into_owned());
    }
    None
}

/// Returns true when a prefixed argument that is the name (any case), with or without a value,
/// is present.
fn switch_present(args: &[String], name: &str) -> bool {
    args.iter().map(std::string::String::as_bytes).any(|a| {
        !a.is_empty()
            && SWITCH_PREFIXES.contains(&a[0])
            && a.len() > name.len()
            && a[1..=name.len()].eq_ignore_ascii_case(name.as_bytes())
            && (a.len() == name.len() + 1 || a[name.len() + 1] == b':')
    })
}

/// Reads the `DebugLevel` switch. The value is lowercased: "none" gives 0, "logging" gives 1, and anything else gives 2. Returns `None` when the switch is absent.
pub fn debug_level_from_command_line(args: &[String]) -> Option<i32> {
    let v = switch_value(args, "DebugLevel")?.to_ascii_lowercase();
    Some(match v.as_str() {
        "none" => 0,
        "logging" => 1,
        _ => 2,
    })
}

/// Parses the `cursormode` switch for the graphics system into (hardware cursor, blit). "on", an empty value, or a value starting with 'e' or 'y' gives (true, false). "off" or a value starting with 'n' gives (false, false). "blit" or a value starting with 'b' gives (false, true). Anything else gives (false, false).
pub fn cursor_mode_from_value(v: &str) -> (bool, bool) {
    if v == "on" || v.is_empty() {
        return (true, false);
    }
    match v.as_bytes()[0] {
        b'e' | b'y' => (true, false),
        _ if v == "off" => (false, false),
        b'n' => (false, false),
        _ if v == "blit" => (false, true),
        b'b' => (false, true),
        _ => (false, false),
    }
}

/// Returns the user data directory. The data directory from the service layer is tried first. Otherwise the user's Documents folder (a sandbox copy in this port, see `crate::platform::documents_folder`) is used with a trailing "/". When that path is non-empty, "`SimCity` 4/" is appended.
/// With `create`, a missing directory is created. If creation fails, the result falls back to the service layer's data directory.
pub fn get_user_data_directory(app: Option<&Application>, s: &mut String, create: bool) {
    let sl_data_directory = |s: &mut String| {
        if let Some(app) = app {
            *s = app.get_data_directory(-1);
        }
    };
    sl_data_directory(s);
    // The Documents folder: a sandbox copy unless AVENUE_REAL_USER_DIR=1
    // (divergence documented in crate::platform::documents_folder).
    if let Some(docs) = crate::platform::documents_folder() {
        *s = format!("{docs}/");
    }
    if s.is_empty() {
        return;
    }
    s.push_str("SimCity 4");
    s.push('/');
    if !create || Path::new(s.as_str()).is_dir() {
        return;
    }
    if std::fs::create_dir_all(s.as_str()).is_ok() {
        return;
    }
    sl_data_directory(s);
}

/// `COM()->AddLibrary(path)` stand-in (see `CODE_PLUGIN_LIBRARIES`).
fn gzcom_add_library(path: &str) {
    framework::av_debug!("engine", "AddCodePlugins: {path} not loaded (x86 dylib)");
    CODE_PLUGIN_LIBRARIES.with(|l| l.borrow_mut().push(path.to_string()));
}

/// Reads the `[Admin] Enabled` entry of a plugin's ini file. Returns `None` when the entry is missing.
fn read_ini_entry(path: &str, section: &str, key: &str) -> Option<String> {
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            in_section = rest.trim_end_matches(']').trim().eq_ignore_ascii_case(section);
        } else if in_section
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// Splits the `-Log:` value into a file and groups for log creation. The value is split on ',' into at most 16 tokens. With no value, nothing is done (`None`).
/// A trailing empty token is dropped and `keep` is set to true. If the new last token is also empty, it is dropped too, without setting the flag. Tokens after the first are joined with ", " into the groups; the first token is the file.
/// After the first drop, the last token is indexed without a check. A single empty token would otherwise read before the start of the array, so this port adds a guard for that case.
pub(crate) fn parse_gz_log_switch(
    value: &str,
) -> Option<(framework::string::EngineString, framework::string::EngineString, bool)> {
    use framework::string::EngineString;
    let tokens = av_win::controls::grid::script::parse_delimited_text(value.as_bytes(), b',', 16);
    let mut n = tokens.len();
    if n == 0 {
        return None;
    }
    let mut keep = false;
    if tokens[n - 1].is_empty() {
        n -= 1;
        keep = true;
    }
    if n > 0 && tokens[n - 1].is_empty() {
        n -= 1;
    }
    let mut groups = String::new();
    for (i, t) in tokens.iter().enumerate().take(n).skip(1) {
        if i >= 2 {
            groups.push_str(", ");
        }
        groups.push_str(&String::from_utf8_lossy(t));
    }
    let file = tokens.first().map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
    Some((EngineString::from_str(&file), EngineString::from_str(&groups), keep))
}

/// The entry `name` of `dir`, compared without regard to ASCII case (the exact name first).
fn child_ignoring_case(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().eq_ignore_ascii_case(name)).map(|e| e.path())
}

/// `parent` (empty or ending in a separator) plus `name` and "/", spelled as the entry on disk
/// when there is one.
fn sub_directory(parent: &str, name: &str) -> String {
    let on_disk = child_ignoring_case(Path::new(parent), name)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    format!("{parent}{}/", on_disk.as_deref().unwrap_or(name))
}

/// The language Steam installed the game in: the `"language"` value of the app manifest whose
/// `"installdir"` is this folder under `steamapps/common`. `None` outside a Steam library.
fn steam_language(install: &Path) -> Option<String> {
    let common = install.parent()?;
    if !common.file_name()?.eq_ignore_ascii_case("common") {
        return None;
    }
    let folder = install.file_name()?.to_string_lossy();
    let value = |text: &str, key: &str| {
        text.lines().find_map(|l| {
            let mut quoted = l.split('"').skip(1).step_by(2);
            quoted.next().filter(|k| k.eq_ignore_ascii_case(key))?;
            quoted.next().map(str::to_string)
        })
    };
    std::fs::read_dir(common.parent()?).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
            return None;
        }
        let text = std::fs::read_to_string(e.path()).ok()?;
        value(&text, "installdir").filter(|d| d.eq_ignore_ascii_case(&folder))?;
        value(&text, "language")
    })
}

impl Application {
    /// Framework pre-init entry point.
    pub fn pre_framework_init(&self) -> bool {
        // The FPU set-up is empty on macOS, so this call does nothing there.
        super::setup_fpu();
        super::disable_os_message_box_alerts();
        let fw = ctx().try_fw();
        let args = fw.as_ref().map(|f| f.command_line()).unwrap_or_default();
        if let (Some(level), Some(fw)) = (debug_level_from_command_line(&args), fw.as_ref()) {
            fw.set_debug_level(level);
        }
        // Module path, app dir/name, data dir from the bundle, user data dir.
        self.setup_directories_from_bundle();
        *self.render_properties.borrow_mut() = Some(crate::render_properties::RenderProperties::new());
        self.read_preferences();
        self.read_command_line();
        // Tries to lock the mutex named "SimCity 4 Mutex". The Mac version is a process-local
        // pthread mutex, so a fresh process always gets it; the "AllowMultipleInstances" /
        // "Restart" (30 s of trying to lock every 200 ms) branch only runs when it fails.
        let locked = true;
        let multi = switch_present(&args, "AllowMultipleInstances");
        if !locked && !multi && !switch_present(&args, "Restart") {
            return false;
        }
        self.add_com_directors();
        self.add_system_services();
        // GraphicSystemInterface (0xc416025c, 0x0073283c) / GraphicSystem2Interface
        // (0xc416025c, 0xc47b747c) and the "cursormode" switch: no graphic
        // system service in the port yet; the value is parsed and logged.
        if let Some(v) = switch_value(&args, "cursormode") {
            let _ = cursor_mode_from_value(&v);
        }
        self.setup_directories_from_file_system();
        crate::mod_boot::boot(); // port-only: mods found, ordered, registered, hooks installed (docs/ARCHITECTURE.md, "Mods"); nothing installed with every mod off
        self.add_code_plugins("");
        // Reads the `Log:` switch, which takes a file, optional groups, and an optional trailing comma: `Log:file[,group...][,]`.
        if let Some(v) = switch_value(&args, "GZLog")
            && let Some((file, groups, keep)) = parse_gz_log_switch(&v)
        {
            av_lib::command_support::create_log(&file, &groups, true, keep);
        }
        // "GZShutdownLog:path,prefix": the file is removed (relative paths
        // under the app directory); SetEnvironmentVariable is the Mac stub
        // that only returns 1, so RZSTD_OUTPUT_FILE_PATH/PREFIX stay unset.
        if let Some(v) = switch_value(&args, "GZShutdownLog") {
            let (path, _prefix) = v.split_once(',').unwrap_or((v.as_str(), ""));
            let path = path.trim();
            if !path.is_empty() {
                let full =
                    if path.starts_with('/') { path.to_string() } else { format!("{}{path}", self.dirs.app.borrow()) };
                let _ = std::fs::remove_file(full);
            }
        }
        self.find_and_register_all_available_languages();
        self.do_preferences_changed(true);
        true
    }

    /// Sets up the directories from the application bundle. The module path gives the bundle's directory and its file name without extension. The data directory is `<bundle>/Contents/GameData/`. The user data directory is then obtained with creation enabled.
    /// Outside an .app bundle, the `AVENUE_GAMEDATA` environment variable (a directory) is used in place of `<bundle>/Contents/GameData`.
    pub(crate) fn setup_directories_from_bundle(&self) {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                *self.dirs.app.borrow_mut() = format!("{}/", dir.to_string_lossy());
            }
            if let Some(stem) = exe.file_stem() {
                *self.dirs.app_name.borrow_mut() = stem.to_string_lossy().into_owned();
            }
        }
        let app_dir = self.dirs.app.borrow().clone();
        *self.dirs.data.borrow_mut() = app_dir;
        let game_data = if let Some(d) = std::env::var_os("AVENUE_GAMEDATA") {
            Some(d.to_string_lossy().trim_end_matches('/').to_string())
        } else {
            let bundle = av_base::framework::app_bundle_path();
            (!bundle.is_empty()).then(|| format!("{bundle}/Contents/GameData"))
        };
        if let Some(gd) = game_data {
            *self.dirs.data.borrow_mut() = format!("{gd}/");
        }
        let mut user = self.dirs.user_data.borrow().clone();
        get_user_data_directory(Some(self), &mut user, true);
        *self.dirs.user_data.borrow_mut() = user;
    }

    /// Copies the file-system service's directories into the app's directory fields. Plugins go under the data directory's `Plugins/`, and the CD plugin directory is set the same way. `Sku_Data` and the user data directory are also filled in. Each of these is only set when it is currently empty.
    /// This port registers no file-system service. Without it, the four file-system directories keep what the bundle set-up stored (the data directory is the bundle's `GameData/`), and the defaults below still apply. Previously the whole step returned early and the plugin directory stayed empty.
    pub(crate) fn setup_directories_from_file_system(&self) {
        if let Some(fs) = file_system() {
            *self.dirs.app.borrow_mut() = fs.app_directory();
            *self.dirs.cd_app.borrow_mut() = fs.cd_app_directory();
            *self.dirs.data.borrow_mut() = fs.data_directory();
            *self.dirs.cd_data.borrow_mut() = fs.cd_data_directory();
        }
        let d = &self.dirs;
        if d.plugin.borrow().is_empty() {
            *d.plugin.borrow_mut() = sub_directory(&d.data.borrow(), "Plugins");
        }
        if d.cd_plugin.borrow().is_empty() {
            *d.cd_plugin.borrow_mut() = sub_directory(&d.cd_data.borrow(), "Plugins");
        }
        if d.sku.borrow().is_empty() {
            *d.sku.borrow_mut() = sub_directory(&d.data.borrow(), "Sku_Data");
        }
        if d.user_data.borrow().is_empty() {
            let mut user = String::new();
            get_user_data_directory(Some(self), &mut user, true);
            *d.user_data.borrow_mut() = user;
        }
    }

    /// Checks the app's ini file and fixes its directory entries. Runs once.
    /// With the file-system service, the ini in the app directory is read. If its `[Directories] Data` and `PlugIn` both name existing directories under the app directory, nothing more is done. Otherwise the data directory is checked and, if it exists, the plugin directory is checked too. On macOS nothing is fixed, and the results are discarded.
    /// Returns whether the ini's directories were valid, for the tests.
    pub fn find_and_possibly_fix_ini_files(&self) -> bool {
        if self.st.get().ini_files_checked {
            return false;
        }
        self.update(|s| s.ini_files_checked = true);
        let Some(fs) = file_system() else { return false };
        let app = fs.app_directory();
        let ini = format!("{app}{}", self.get_app_ini_file_name());
        if Path::new(&ini).is_file() {
            let ok = match read_ini_entry(&ini, "Directories", "Data") {
                None => false,
                Some(data) if !Path::new(&format!("{app}{data}")).is_dir() => false,
                Some(_) => match read_ini_entry(&ini, "Directories", "PlugIn") {
                    None => true,
                    Some(p) => Path::new(&format!("{app}{p}")).is_dir(),
                },
            };
            if ok {
                return true;
            }
        }
        if Path::new(&fs.data_directory()).is_dir() {
            let _ = Path::new(&fs.plugin_directory()).is_dir();
        }
        false
    }

    /// Registers code plugins from a directory and returns how many were added. An empty `dir` means the plugin directory (when non-empty) plus the user plugin directory (when non-empty), summed. Otherwise 0 is returned if the directory does not exist.
    /// Each `*.so` file not already in the plugin library list is added when it has no `<name>.ini` beside it, or when that ini's `[Admin] Enabled` is missing or is neither "false" (any case) nor "0". Callers test the number added against 0.
    pub fn add_code_plugins(&self, dir: &str) -> bool {
        self.add_code_plugins_count(dir) != 0
    }

    /// `AddCodePlugins`' return value.
    pub fn add_code_plugins_count(&self, dir: &str) -> u32 {
        if dir.is_empty() {
            let mut n = 0;
            let plugin = self.get_plugin_directory();
            if !plugin.is_empty() {
                n = self.add_code_plugins_count(&plugin);
            }
            let user = self.get_user_plugin_directory();
            if !user.is_empty() {
                n += self.add_code_plugins_count(&user);
            }
            return n;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
        let mut names: Vec<String> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            // Bytes, not a `str` slice: the last three bytes of a non-ASCII name can cut a character in two.
            .filter(|n| n.len() > 3 && n.as_bytes()[n.len() - 3..].eq_ignore_ascii_case(b".so"))
            .collect();
        names.sort();
        let loaded = code_plugin_libraries();
        let mut added = 0;
        for name in names {
            let path = format!("{dir}{name}");
            if loaded.contains(&path) {
                continue;
            }
            let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ini = format!("{dir}{stem}.ini");
            let enabled = if Path::new(&ini).is_file() {
                match read_ini_entry(&ini, "Admin", "Enabled") {
                    None => true,
                    Some(v) => !(v.eq_ignore_ascii_case("false") || v == "0"),
                }
            } else {
                true
            };
            if enabled {
                gzcom_add_library(&path);
                added += 1;
            }
        }
        added
    }

    /// Registers every language whose data is present. For language ids 1 to 43, the language's directory name is looked up. If a name is returned and the directory under the data directory (name + "/") holds a `*.str*` file or else a `*.dat` file, the language is registered as available.
    pub fn find_and_register_all_available_languages(&self) {
        let Some(lm) = av_iface::prelude::ctx().try_language_manager() else {
            return;
        };
        let data = self.dirs.data.borrow().clone();
        let mut found = false;
        for id in 1..44u32 {
            let Some(name) = lm.borrow().get_language_directory_name(id).map(str::to_string) else { continue };
            let dir = sub_directory(&data, &name);
            let any = |pred: &dyn Fn(&str) -> bool| {
                std::fs::read_dir(&dir)
                    .is_ok_and(|rd| rd.flatten().any(|e| pred(&e.file_name().to_string_lossy().to_ascii_lowercase())))
            };
            // The names handed to the predicate are already lower-cased.
            #[allow(clippy::case_sensitive_file_extension_comparisons)]
            if any(&|n| n.contains(".str")) || any(&|n| n.ends_with(".dat")) {
                lm.borrow_mut().add_available_language(id);
                found = true;
            }
        }
        // The Steam Windows layout has no language folders: its one locale archive sits beside
        // the game's data, in the language chosen for the game in Steam.
        if !found && child_ignoring_case(Path::new(&data), "SimCityLocale.dat").is_some() {
            let id = steam_language(Path::new(&data))
                .and_then(|name| lm.borrow().get_language_id_from_english_name(&name))
                .unwrap_or(1);
            lm.borrow_mut().add_available_language(id);
        }
    }

    /// Shutdown counterpart of pre-init. The macOS framework never calls it.
    /// Stops the two file-change notification watches, closes the city, shuts down the window control manager, saves preferences, then shuts down and releases the command support objects.
    pub fn pre_framework_shutdown(&self) -> bool {
        *self.plugin_watches.borrow_mut() = [None, None];
        // Closes the city first, then shuts down the window control manager, then saves preferences.
        self.close_city();
        self.shutdown_win_ctrl_mgr();
        self.save_preferences();
        // Shuts down and releases the command supports in order: the fourth one first, then the window, tool and misc supports.
        // Each slot is taken out before its shutdown, so no borrow of `command_supports` is held while the support runs.
        for i in [3usize, 0, 1, 2] {
            let s = self.command_supports.borrow_mut()[i].take();
            if let Some(s) = &s {
                s.shutdown();
            }
            drop(s);
        }
        true
    }
}

#[cfg(test)]
mod tests_b0363 {
    //! The background outside the city was black. The 3D view looks for `Background3D<zoom>.*` in the plugin directory, which is set to the data directory's `Plugins/` when empty. The game ships `Background3D0..4.png` there (the dark grid).
    use super::*;

    /// Behaviour: with the data directory known (from the bundle) and no `FS` service, the
    /// plugin, CD plugin and `Sku_Data` directories still get their defaults. Why: the port has no
    /// FileSystem service, and without them the plugin directory stayed empty, so the shipped
    /// background images were never found.
    #[test]
    fn directories_default_from_the_data_directory_without_fs() {
        assert!(file_system().is_none(), "no RZ::FS in this test");
        let app = Application::new("SimCity 4");
        *app.dirs.data.borrow_mut() = "/G/GameData/".into();
        *app.dirs.user_data.borrow_mut() = "/U/".into();
        app.setup_directories_from_file_system();
        assert_eq!(app.get_plugin_directory(), "/G/GameData/Plugins/");
        assert_eq!(app.get_sku_specific_directory(), "/G/GameData/Sku_Data/");
        assert_eq!(app.get_data_directory(-1), "/G/GameData/");
    }
}

#[cfg(test)]
mod tests_install_layouts {
    use super::*;

    /// Behaviour: a Plugins folder holding files whose names end in non-ASCII text ("Español", "Lições", the NFD
    /// "nai\u{308}ve") is scanned for code plugins without a panic, and none of them is taken for a `.so`. Why: the
    /// scan compared the name's last three bytes as a `str` slice, which panics when they cut a character in two;
    /// it runs at startup on the player's Plugins folder, so one such file stopped the game before the menu.
    #[test]
    fn code_plugin_scan_survives_non_ascii_file_names() {
        let root = std::env::temp_dir().join(format!("avenue-plugin-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for name in ["Espa\u{f1}ol", "Li\u{e7}\u{f5}es", "nai\u{308}ve", "\u{fc}.so.txt", "so"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let app = Application::new("SimCity 4");
        let dir = format!("{}/", root.display());
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.add_code_plugins_count(&dir)));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found.ok(), Some(0), "the scan panicked or took a non-plugin file for one");
    }

    #[test]
    fn sub_directories_keep_the_case_found_on_disk() {
        let root = std::env::temp_dir().join(format!("avenue-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        let data = format!("{}/", root.display());
        let plugin = sub_directory(&data, "Plugins");
        assert!(Path::new(&plugin).is_dir(), "{plugin}");
        assert_eq!(sub_directory(&data, "Sku_Data"), format!("{data}Sku_Data/"));
        assert_eq!(sub_directory("", "Plugins-none"), "Plugins-none/");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn steam_manifest_names_the_installed_language() {
        let root = std::env::temp_dir().join(format!("avenue-steam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install = root.join("steamapps/common/SimCity 4 Deluxe");
        std::fs::create_dir_all(&install).unwrap();
        assert_eq!(steam_language(&install), None);
        std::fs::write(
            root.join("steamapps/appmanifest_24780.acf"),
            "\"AppState\"\n{\n\t\"installdir\"\t\t\"SimCity 4 Deluxe\"\n\t\"language\"\t\t\"german\"\n}\n",
        )
        .unwrap();
        assert_eq!(steam_language(&install).as_deref(), Some("german"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod wr5_tests;
