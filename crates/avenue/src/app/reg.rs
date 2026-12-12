//! Resource registration: `setup_resources`, `setup_packed_file_segment`, `load_registry` and
//! `create_db_segment_callback`. The segments and the resource manager they register with
//! live in [`crate::res`].
//! `load_registry` and the category callback `create_db_segment_callback` are only reached when
//! debug functionality is enabled, which is off unless the command line turns it on.
//! Unlike the original game, the segment `create_db_segment_callback` gets from the component
//! registry comes as the persist interface (`persist::iface::PersistDBSegment`) and goes to the
//! persist manager behind the app's resource manager. The app-facing side of the resource manager
//! (`find_db_segment`, `get_segment_by_index`) has no app segment for it.

use av_iface::prelude::ctx;
use std::rc::Rc;

use framework::directory::DirectoryListing;

use super::Application;
use crate::iface::{PersistDBSegment, PersistResourceManagerInterface, SegmentRef};
use crate::res::{self, DirectoryFilesSegment, PackedFileSegment};

/// CLSIDs requested for packed-file segments: the single packed-file segment and the persist multi-packed-files segment.
pub const CLSID_GZDBSEGMENT_PACKED_FILE: u32 = 0x086d4a89;
pub const CLSID_GZDBSEGMENT_MULTI_PACKED_FILES: u32 = 0x090f8619;

/// The 15 factory registrations made during resource setup, in call order: (CLSID, `TypeID`).
pub const RESOURCE_FACTORIES: [(u32, u32); 15] = [
    (0x0a63df8c, 0xca63e2a3),
    (0x00436eb4, 0x2026960b),
    (0xc8696797, 0x686aa4b0),
    (0xa2ffb5d3, 0x856ddbac),
    (0x3ab50e2a, 0x7ab50e44),
    (0x3ab50e2a, 0x7ab50e45),
    (0x69b6f01c, 0x29a5d1ec),
    (0x69b6f01c, 0x09adcd75),
    (0xfad0f0b6, 0x5ad0e817),
    (0x453429b3, 0x6534284a),
    (0x053429c8, 0x05342861),
    (0xa83479ea, 0xa83479d3),
    (0x496678fe, 0x296678f7),
    (0xea5118b5, 0xea5118b0),
    (0x42e411c2, 0xa2e3d533),
];

fn resource_manager() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    crate::res::resource_manager_service()
}

/// Sets up one packed-file segment for `path`, a directory when `is_dir` is set. The segment is obtained from the component registry as the persist DB segment interface, using the packed-file CLSIDs.
/// With `check_db`, a file that the database-file check rejects is not initialized at all. Otherwise the segment is initialized, given the path, opened with arguments (true, false) and registered with the resource manager. A failure at any step shuts the segment down.
/// Returns the segment once it is registered; the return value is what tests inspect.
pub fn setup_packed_file_segment(path: &str, is_dir: bool, check_db: bool) -> Option<SegmentRef> {
    let seg: SegmentRef = if is_dir { DirectoryFilesSegment::new() } else { PackedFileSegment::new() };
    if check_db && PackedFileSegment::is_database_file(path, true) == -1 {
        return None;
    }
    if !seg.init() {
        return None;
    }
    if !seg.set_path(path) || !seg.open(true, false) {
        seg.shutdown();
        return None;
    }
    // SysServPtr<PersistResourceManagerInterface>; the original dereferences it unchecked.
    let rm = resource_manager().expect("SetupPackedFileSegment: no resource manager (the original dereferences null)");
    if !rm.register_db_segment(seg.clone()) {
        seg.shutdown();
        return None;
    }
    Some(seg)
}

/// Sets up the packed-file segment of one file that was already read ([`res::parse_packed_files`]), registering it like [`setup_packed_file_segment`] does.
fn setup_parsed_packed_file_segment(path: &str, parsed: res::ParsedPackedFile) -> Option<SegmentRef> {
    let seg = PackedFileSegment::new();
    if !seg.init() {
        return None;
    }
    PersistDBSegment::set_path(&*seg, path);
    if !seg.open_parsed(parsed) {
        seg.shutdown();
        return None;
    }
    let seg: SegmentRef = seg;
    let rm = resource_manager().expect("SetupPackedFileSegment: no resource manager (the original dereferences null)");
    if !rm.register_db_segment(seg.clone()) {
        seg.shutdown();
        return None;
    }
    Some(seg)
}

/// Sets up every file of `paths`, in order, with the checks [`setup_plugin_file_segment`] makes for one.
/// The files are read on the worker threads and registered one at a time on this thread in the order of `paths`, so the registration order, and with it the load priority, is the same as setting them up one by one.
pub fn setup_plugin_file_segments(paths: &[String]) {
    let check = if res::fast_plugin_loading() { res::PluginCheck::FastPlugin } else { res::PluginCheck::Database };
    let parsed = res::parse_packed_files(paths, check);
    for (path, parsed) in paths.iter().zip(parsed) {
        if let Some(parsed) = parsed {
            setup_parsed_packed_file_segment(path, parsed);
        }
    }
}

/// Sets up the directory segment of `dir` from a listing of every file under it (see [`DirectoryFilesSegment::set_prelisted`]), registering it like [`setup_packed_file_segment`] does with `is_dir` set.
fn setup_prelisted_directory_segment(dir: &str, all_files: Vec<String>) -> Option<SegmentRef> {
    let d = DirectoryFilesSegment::new();
    d.set_prelisted(all_files);
    let seg: SegmentRef = d;
    if !seg.init() {
        return None;
    }
    if !seg.set_path(dir) || !seg.open(true, false) {
        seg.shutdown();
        return None;
    }
    let rm = resource_manager().expect("SetupPackedFileSegment: no resource manager (the original dereferences null)");
    if !rm.register_db_segment(seg.clone()) {
        seg.shutdown();
        return None;
    }
    Some(seg)
}

/// Sets up one non-.dat file found in a plugin folder, using the `check_db` path of `setup_packed_file_segment`.
/// With the `plugin_scan` rule asking for the fast path ([`res::fast_plugin_loading`]), the file is set up only when [`res::is_fast_plugin_file`] accepts it (plugin extension, "DBPF" at offset 0), skipping the whole-file database scan. Otherwise the standard check is used.
pub fn setup_plugin_file_segment(path: &str) -> Option<SegmentRef> {
    if res::fast_plugin_loading() {
        if !res::is_fast_plugin_file(path) {
            return None;
        }
        return setup_packed_file_segment(path, false, false);
    }
    setup_packed_file_segment(path, false, true)
}

/// `EnumCategory`'s callback for `SetupResources`: the (key, value) pairs in call order.
fn collect_entry(k: &av_iface::EngineString, v: &av_iface::EngineString, out_entries: *mut std::ffi::c_void) {
    // SAFETY: SetupResources passes its own `Vec`, alive for the whole EnumCategory.
    let out = unsafe { &mut *out_entries.cast::<Vec<(String, String)>>() };
    out.push((k.as_str().to_string(), v.as_str().to_string()));
}

/// The persist directory-files interface, re-exported below. `create_db_segment_callback` calls
/// one of its methods.
pub use persist::iface::{
    IID_IGZ_PERSIST_DB_SEGMENT_DIRECTORY_FILES as IID_IGZPERSIST_DB_SEGMENT_DIRECTORY_FILES,
    PersistDBSegmentDirectoryFiles,
};

/// Splits off the text before the first `delim` and removes it, with the delimiter, from `s`. If the delimiter is not found, returns empty and leaves `s` untouched.
fn split_token(s: &mut String, delim: &str) -> String {
    match s.find(delim) {
        Some(p) => {
            let t = s[..p].to_string();
            s.drain(..p + delim.len());
            t
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod sort_tests {
    /// The listing the loader uses is sorted in deterministic runs too, whatever order the file system returns.
    #[test]
    fn dat_listing_is_sorted_in_deterministic_mode() {
        let was = framework::clock::deterministic();
        framework::clock::set_deterministic(true);
        let dir = tempfile::tempdir().expect("temp dir");
        for n in ["zzz.dat", "B.dat", "a.dat", "Zed.dat"] {
            std::fs::write(dir.path().join(n), b"").unwrap();
        }
        let names = crate::res::read_sorted_directory_file_entries(dir.path().to_str().unwrap(), "*.dat");
        framework::clock::set_deterministic(was);
        assert_eq!(names, ["a.dat", "B.dat", "Zed.dat", "zzz.dat"]);
    }
}

impl Application {
    /// Returns true when the resource manager ends up with more than 2 segments.
    /// Registration order (later registrations take priority, since `RegisterDBSegment` pushes to the front): the `*.dat` files in the data directory (-1), the `*.dat` files in the language directory (0), the SKU directory as a multi-packed segment, every non-.dat file (case-insensitive extension) in the plugin tree that passes the database-file check, the plugin directory as a multi-packed segment, then the same two steps for the user plugin directory. Plugin directories are created when missing.
    pub fn setup_resources(&self) -> bool {
        if self.get_debug_functionality_enabled() {
            self.load_registry();
            // Enumerates the persist DB segment category in the component registry, calling
            // `create_db_segment_callback` for each entry. Unlike the original game, which
            // dereferences a null registry, this panics with a message if the registry is missing.
            let reg = av_iface::prelude::ctx()
                .try_registry_service()
                .expect("cRZSysServPtr<cIGZRegistry>: null registry (the original dereferences it)");
            let data = std::ptr::from_ref::<Application>(self) as *mut std::ffi::c_void;
            // The entries are taken out before the calls: a callback may touch the registry.
            let mut entries: Vec<(String, String)> = Vec::new();
            reg.borrow().enum_category(
                super::CATNAME_PERSIST_DB_SEGMENT,
                Some(collect_entry),
                (&raw mut entries).cast(),
            );
            for (k, v) in entries {
                Application::create_db_segment_callback(
                    &av_iface::EngineString::from_str(&k),
                    &av_iface::EngineString::from_str(&v),
                    data,
                );
            }
        }
        let ext = ".dat";
        let dat_filter = "*.dat";
        let all_filter = "*";

        for dir in [self.get_data_directory(-1), self.get_data_directory(0)] {
            let names = res::read_sorted_directory_file_entries(&dir, dat_filter);
            for name in names {
                setup_packed_file_segment(&format!("{dir}{name}"), false, false);
            }
        }
        setup_packed_file_segment(&self.get_sku_specific_directory(), true, false);

        for dir in [self.get_plugin_directory(), self.get_user_plugin_directory()] {
            if !DirectoryListing::does_directory_exist(&dir) {
                DirectoryListing::create_directory(&dir);
            }
            let mut list = Vec::new();
            res::read_directory_file_entries_recursive(&dir, all_filter, &mut list);
            // One walk serves both the single files and the directory segment.
            let singles: Vec<String> =
                list.iter().filter(|f| !res::get_path_extension(f).eq_ignore_ascii_case(ext)).cloned().collect();
            setup_plugin_file_segments(&singles);
            setup_prelisted_directory_segment(&dir, list);
        }
        crate::mod_boot::register_data_mod_folders(); // port-only: the enabled data mods' folders, in load order (docs/ARCHITECTURE.md, "Mods"); none with every mod off

        let rm = resource_manager().expect("SetupResources: no resource manager (the original dereferences null)");
        for (clsid, type_id) in RESOURCE_FACTORIES {
            rm.register_object_factory(clsid, type_id, None);
        }
        rm.get_segment_count() > 2
    }

    /// Callback run for each registered DB segment. The key is the segment ID (parsed as hex); the value is "CLSID;path".
    /// The CLSID is the token before `;` (parsed as hex). The remainder is copied to `p1` and `p2`, then path separators are normalized for the platform (the copies keep the original separators). The persist DB segment object for the CLSID is fetched from the component registry; if that fails, nothing more happens.
    /// On success: set the segment ID. Query the directory-files interface to set allowed ID positions (1, 1) and `is_dir`.    /// If `s` contains "%`DataDirectory`%", the part before the placeholder is split off, and `p1` becomes before + the app's data directory + after, while `p2` becomes before + the CD data directory + after.
    /// If `s` contains "%Language%" (checked after that split), the placeholder is replaced with "English" and then with the language directory name (looked up with argument 0). Each of `p1` and `p2` has the placeholder replaced by the same split.
    /// `s` becomes `p1` when that path exists (a directory check when `is_dir`, otherwise a file check), else `p2`. If `SetPath` fails, the segment is closed if open and shut down.
    /// Otherwise `Open(1, 0)` is tried. On success the segment is registered with the resource manager. On failure, when `is_dir` is set, a directory handle on `s` is opened and its entry count read (unused); then the segment is closed if open and shut down.
    /// Always releases the object. Returns the `GetClassObject` result, which callers ignore.
    pub fn create_db_segment_callback(
        key: &av_iface::EngineString,
        segment_entry: &av_iface::EngineString,
        app_ptr: *mut std::ffi::c_void,
    ) -> bool {
        // SAFETY: SetupResources passes its own `&Application`, alive for the whole EnumCategory.
        let app = unsafe { &*(app_ptr as *const Application) };
        let id = framework::xglobal::atou32_hex(key.as_str().as_bytes());
        let mut s = segment_entry.as_str().to_string();
        let clsid_text = split_token(&mut s, ";");
        let mut p1 = s.clone();
        let mut p2 = s.clone();
        let clsid = framework::xglobal::atou32_hex(clsid_text.as_bytes());
        {
            let src = av_iface::EngineString::from_str(&s);
            let mut dst = av_iface::EngineString::from_str(&s);
            super::adjust_path_separators_for_platform(&src, &mut dst);
            s = dst.as_str().to_string();
        }
        let Some(seg) =
            ctx().create_any::<dyn persist::iface::PersistDBSegment>(clsid, persist::iface::IID_IGZ_PERSIST_DB_SEGMENT)
        else {
            return false;
        };
        if !seg.init() {
            return true;
        }
        seg.set_segment_id(id);
        let mut is_dir = false;
        if let Some(d) = framework::object::role::<dyn PersistDBSegmentDirectoryFiles, _>(&seg) {
            d.set_allowed_id_positions(true, true);
            is_dir = true;
        }
        if s.contains("%DataDirectory%") {
            let before = split_token(&mut s, "%DataDirectory%");
            p1 = format!("{before}{}{s}", app.dirs.data.borrow());
            p2 = format!("{before}{}{s}", app.dirs.cd_data.borrow());
        }
        if s.contains("%Language%") {
            let lang = super::dirs::current_language_directory_name();
            let t1 = split_token(&mut p1, "%Language%");
            p1 = format!("{t1}{lang}{p1}");
            let t2 = split_token(&mut p2, "%Language%");
            p2 = format!("{t2}{lang}{p2}");
        }
        let exists = if is_dir { DirectoryListing::does_directory_exist(&p1) } else { std::fs::metadata(&p1).is_ok() };
        s = if exists { p1 } else { p2 };
        let close_and_shutdown = |seg: &Rc<dyn persist::iface::PersistDBSegment>| {
            if seg.is_open() {
                seg.close();
            }
            seg.shutdown();
        };
        if seg.set_path(&framework::EngineString::from_str(&s)) == 0 {
            close_and_shutdown(&seg);
            return true;
        }
        let rm = resource_manager();
        if seg.open(true, false) {
            let rm = rm.expect("cRZSysServPtr<cIGZPersistResourceManager>: null (the original dereferences it)");
            let persist_rm = res::persist_rm_of(&rm).expect("the app's resource manager");
            persist::iface::PersistResourceManagerInterface::register_db_segment(&*persist_rm, &seg);
        } else {
            if is_dir {
                // DirectoryListing(s, 0, 0, 0).GetDirectoryEntryCount(): the count is not used.
                let _ = DirectoryListing::new(&s, false, false, false).directory_entry_count();
            }
            close_and_shutdown(&seg);
        }
        true
    }

    /// Loads `Sys/Resources.ini` from the data directory (the file system service's data directory + "Sys" + '/' + "Resources.ini"). Without that file nothing else happens.
    /// With the file present, it is opened as an ini file. The command line switches "packedexemplars" and "packedtextures" are read (quotes on) and lowercased: "off" sets the matching packed-exemplars or packed-textures flag to false, "on" sets it to true, and other values leave it unchanged.
    /// The "`DBSegments`" section is enumerated with the DB segment callback, and "`DBSegmentDirectoryFiles`" with the directory-files callback, passing `self` as data. Always returns true.
    pub fn load_registry(&self) -> bool {
        let fs = crate::app::pre_init::file_system().expect("RZ::FS() null (the original dereferences it)");
        let cmd = ctx().try_fw().map(|fw| fw.command_line()).unwrap_or_default();
        self.load_registry_with(&fs.data_directory(), &cmd)
    }

    /// [`Application::load_registry`] with the data directory and the framework's command line given.
    pub fn load_registry_with(&self, data_dir: &str, cmd_line: &[String]) -> bool {
        let path = format!("{data_dir}Sys/Resources.ini");
        // Returns true when the file's metadata can be read, i.e. the file exists.
        if std::fs::metadata(&path).is_err() {
            return true;
        }
        let ini = framework::ini::IniFile::from_file(&path).unwrap_or_else(|_| {
            let mut i = framework::ini::IniFile::new();
            i.set_path(&path);
            i
        });
        let cmd = framework::cmdline::CmdLine::new(cmd_line.to_vec());
        let mut value = String::new();
        let switch = |name: &str, value: &mut String| -> Option<bool> {
            if !cmd.is_switch_present_value(name, value, true) {
                return None;
            }
            // Lowercases the value, then checks it against "off" and "on".
            let v = value.to_ascii_lowercase();
            *value = v.clone();
            match v.as_str() {
                "off" => Some(false),
                "on" => Some(true),
                _ => None,
            }
        };
        if let Some(on) = switch("packedexemplars", &mut value) {
            let (_, t) = super::using_packed();
            super::set_using_packed(on, t);
        }
        if let Some(on) = switch("packedtextures", &mut value) {
            let (e, _) = super::using_packed();
            super::set_using_packed(e, on);
        }
        let data = std::ptr::from_ref::<Application>(self) as *mut std::ffi::c_void;
        ini.enum_entries("DBSegments", |k, v| {
            Application::register_db_segment_callback(
                &av_iface::EngineString::from_str(k),
                &av_iface::EngineString::from_str(v),
                data,
            );
        });
        ini.enum_entries("DBSegmentDirectoryFiles", |k, v| {
            Application::register_db_segment_directory_files_callback(
                &av_iface::EngineString::from_str(k),
                &av_iface::EngineString::from_str(v),
                data,
            );
        });
        true
    }
}

#[cfg(test)]
mod tests;
