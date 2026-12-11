//! A segment whose records are loose files of one directory, each named after its key (`IIIIIIII[GGGGGGGG].ext`, see [`DBSegmentDirectoryFiles::get_key_from_file_name`]). The records are [`crate::db_sdf_record::DBSDFRecord`].
//! Segments run on the game thread, so no critical section is taken around operations.
//! File change detection uses [`av_win::rz::CallbackTimer`], which runs its callback from `poll_timers` on that same thread.
//! The timer does not hold a strong reference to the segment (that would be a cycle). Its callback holds a `Weak` and does nothing once the segment is gone.
//! `RecordData` is `{ name, records }`, with the records kept in a `Vec`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::{
    EngineString, Object, PersistDBRecord, PersistDBSegment, PersistResourceKey, PersistResourceKeyFilter,
    PersistResourceKeyListInterface,
};
use av_win::rz::CallbackTimer;
use framework::directory::DirectoryListing;
use framework::random::Random;

#[cfg(test)]
use crate::app::reg::IID_IGZPERSIST_DB_SEGMENT_DIRECTORY_FILES;
use crate::app::reg::PersistDBSegmentDirectoryFiles;
use crate::db_sdf_record::{DBSDFRecord, PersistDBSDFRecord, SDF_READ, SDF_READ_WRITE, SDF_WRITE};
use framework::cast::*;

/// CLSID of the class object.
pub const CLSID_GZDBSEGMENT_DIRECTORY_FILES: u32 = 0xa079ce1b;

/// `std::less`<PersistResourceKey>: type, group, instance.
type KeyOrder = (u32, u32, u32);
fn ko(k: &PersistResourceKey) -> KeyOrder {
    (k.type_id, k.group_id, k.instance_id)
}

// ---------------------------------------------------------------------------------------------
// RESIDtoExtensionMap
// ---------------------------------------------------------------------------------------------

/// A map of unsigned int keys to strings, the resource type (RESID) to file extension table.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct RESIDtoExtensionMap {
    map: BTreeMap<u32, String>,
}

impl RESIDtoExtensionMap {
    /// Adds an association from a RESID to an extension, as `map.insert({resid, ext})`. Returns true when the RESID was new; an existing RESID keeps its extension.
    pub fn add_resid_to_extension_association(&mut self, resid: u32, ext: &str) -> bool {
        if self.map.contains_key(&resid) {
            return false;
        }
        self.map.insert(resid, ext.to_string());
        true
    }

    /// The extension of the RESID as stored in the map (no leading '.').
    pub fn resid_to_extension(&self, resid: u32) -> Option<String> {
        self.map.get(&resid).cloned()
    }

    /// The first entry, in RESID order, whose extension equals `ext` case-insensitively, or, when `ext` is one character longer and starts with '.', equals `ext` without that dot.
    pub fn extension_to_resid(&self, ext: &str) -> Option<u32> {
        let e = ext.as_bytes();
        for (id, x) in &self.map {
            let x = x.as_bytes();
            if x.len() == e.len() {
                if x.eq_ignore_ascii_case(e) {
                    return Some(*id);
                }
            } else if x.len() + 1 == e.len() && e[0] == b'.' && x.eq_ignore_ascii_case(&e[1..]) {
                return Some(*id);
            }
        }
        None
    }

    /// Adds every association of `other` through [`Self::add_resid_to_extension_association`]. Existing RESIDs keep their extension.
    pub fn copy_from(&mut self, other: &RESIDtoExtensionMap) {
        for (id, x) in &other.map {
            self.add_resid_to_extension_association(*id, x);
        }
    }

    /// The number of associations in the map.
    pub fn size(&self) -> u32 {
        self.map.len().trunc::<u32>()
    }

    /// Removes all associations from the map.
    pub fn erase_all(&mut self) {
        self.map.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// DBSegmentDirectoryFiles
// ---------------------------------------------------------------------------------------------

/// The file name (relative to the directory) and the open records of the key.
#[derive(Default)]
struct RecordData {
    name: String,
    records: Vec<Rc<DBSDFRecord>>,
}

/// The plain-data state of a directory-files segment.
#[derive(Clone, Copy)]
struct SdfState {
    init: bool,
    require_dir_on_write: bool,
    flag_2a: bool,
    next_instance: u32,
    mode: u8,
    default_group: u32,
    segment_id: u32,
    allow_id_at_start: bool,
    allow_id_at_end: bool,
    allow_text_as_key: bool,
    file_change_detection: bool,
    check_period: u32,
}

impl Default for SdfState {
    fn default() -> Self {
        Self {
            init: false,
            require_dir_on_write: false,
            flag_2a: true,
            next_instance: 1,
            mode: 0,
            default_group: 0,
            segment_id: 0,
            allow_id_at_start: true,
            allow_id_at_end: false,
            allow_text_as_key: false,
            file_change_detection: false,
            check_period: 120,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<SdfState>();
};

/// DBSegmentDirectoryFiles.
pub struct DBSegmentDirectoryFiles {
    /// Self handle: `AsPersistDBSegment` (an interface method called through `&dyn`) and the
    /// record callbacks give out the segment from `&self`.
    me: Weak<DBSegmentDirectoryFiles>,
    /// Whether the segment has been initialized (Init).
    /// Set by the 3 argument Init; Open for writing then needs the directory to exist.
    /// 1 in the ctor, 0 after the 3 argument Init; not read anywhere.
    /// The next instance `GenerateNewKey` tries.
    /// Open mode: bit 0 read, bit 1 write.
    /// Location, with the trailing '/'.
    /// Plain-data state (flags, mode, ids, counters).
    st: Cell<SdfState>,
    path: RefCell<String>,
    /// The `DirectoryListing` (exists while open).
    dir: RefCell<Option<DirectoryListing>>,
    /// The default group ID.
    /// The segment ID.
    /// An ID may start / end the file name.
    /// A name without an ID hashes to the instance (CRC24).
    ext_map: RefCell<RESIDtoExtensionMap>,
    records: RefCell<BTreeMap<KeyOrder, RecordData>>,
    /// Period in seconds (at least 15 once set, 120 from the ctor).
    timer: CallbackTimer,
    random: RefCell<Random>,
}

impl DBSegmentDirectoryFiles {
    /// Starts uninitialized and closed, with ID positions allowing only 'at start', no change detection (period 120), and a random source constructed from `-1`.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| DBSegmentDirectoryFiles {
            me: me.clone(),
            st: Cell::new(SdfState::default()),
            path: RefCell::new(String::new()),
            dir: RefCell::new(None),
            ext_map: RefCell::new(RESIDtoExtensionMap::default()),
            records: RefCell::new(BTreeMap::new()),
            timer: CallbackTimer::new(),
            random: RefCell::new(Random::new(u32::MAX)),
        })
    }

    /// Applies `f` to the plain-data state; no borrow is held afterwards.
    fn update(&self, f: impl FnOnce(&mut SdfState)) {
        let mut s = self.st.get();
        f(&mut s);
        self.st.set(s);
    }

    fn as_segment(&self) -> Option<Rc<dyn PersistDBSegment>> {
        Some(self.me.upgrade()? as Rc<dyn PersistDBSegment>)
    }

    // ---- small accessors ------------------------------------------------------------------

    /// The directory, with its trailing '/'.
    pub fn path(&self) -> String {
        self.path.borrow().clone()
    }
    /// The default group ID.
    pub fn group_id(&self) -> u32 {
        self.st.get().default_group
    }
    /// Sets the default group ID.
    pub fn set_default_group_id(&self, id: u32) {
        self.update(|s| s.default_group = id);
    }
    /// Sets whether an ID may appear at the start of a file name and whether it may appear at the end.
    pub fn set_allowed_id_positions_flags(&self, at_start: bool, at_end: bool) {
        self.update(|s| s.allow_id_at_start = at_start);
        self.update(|s| s.allow_id_at_end = at_end);
    }
    /// Sets whether text may be used as the key.
    pub fn set_allow_text_as_key(&self, v: bool) {
        self.update(|s| s.allow_text_as_key = v);
    }
    /// Adds an extension association to the extension map.
    pub fn add_extension_association(&self, resid: u32, ext: &str) -> bool {
        self.ext_map.borrow_mut().add_resid_to_extension_association(resid, ext)
    }
    /// Returns a copy of the extension table.
    pub fn extension_map(&self) -> RESIDtoExtensionMap {
        self.ext_map.borrow().clone()
    }
    /// Returns a new map that is a copy of the extension table.
    pub fn get_resid_to_extension_map(&self) -> RESIDtoExtensionMap {
        let mut m = RESIDtoExtensionMap::default();
        m.copy_from(&self.ext_map.borrow());
        m
    }
    /// Whether file change detection is enabled.
    pub fn get_file_change_detection(&self) -> bool {
        self.st.get().file_change_detection
    }
    /// The period in seconds.
    pub fn file_change_period(&self) -> u32 {
        self.st.get().check_period
    }
    /// The number of records (the size of the map and of the tree).
    pub fn record_file_count(&self) -> u32 {
        self.records.borrow().len().trunc::<u32>()
    }

    // ---- Init / Shutdown / Open / Close ---------------------------------------------------

    /// Initializes once.
    pub fn init_1(&self) -> bool {
        if self.st.get().init {
            return true;
        }
        self.update(|s| s.init = true);
        true
    }

    /// Initializes the segment with an ID, a path and a flag. Returns false if it is already initialized.
    /// Otherwise it is marked initialized, the segment ID is set, and the path is assigned as given. The `CN_DBSDF` entries are then registered from the framework registry via [`create_db_segment_directory_files_callback`] (none if there is no registry). Next, `%DataDirectory%` (the file system's data directory) and `%Language%` (the language manager's directory name) are replaced in the path.
    /// Setting the path and opening for read and write must both succeed. Otherwise the segment is shut down and false is returned.
    pub fn init_with_path(&self, id: u32, path: Option<&EngineString>, _flag: bool) -> bool {
        if self.st.get().init {
            return false;
        }
        self.update(|s| s.init = true);
        self.update(|s| s.require_dir_on_write = true);
        self.update(|s| s.flag_2a = false);
        self.set_segment_id_value(id);
        let given = path.map(|p| p.as_str().to_string()).unwrap_or_default();
        *self.path.borrow_mut() = given.clone();
        self.enum_registry_categories();
        let mut s = given;
        if let Some(i) = s.find("%DataDirectory%") {
            let data = crate::app::pre_init::file_system().map(|f| f.data_directory()).unwrap_or_default();
            let after = s[i + "%DataDirectory%".len()..].to_string();
            s = format!("{}{}{}", &s[..i], data, after);
        }
        if let Some(i) = s.find("%Language%") {
            let lang = crate::app::dirs::current_language_directory_name();
            let after = s[i + "%Language%".len()..].to_string();
            s = format!("{}{}{}", &s[..i], lang, after);
        }
        if self.set_path_str(&s) && self.open_mode(true, true) {
            true
        } else {
            self.shutdown_impl();
            false
        }
    }

    /// Asks the registry service to enumerate the segment directory files category, with a callback
    /// and this.
    /// `None` when there is no registry. False when it refuses.
    fn enum_registry_categories(&self) -> bool {
        let Some(reg) = av_iface::prelude::ctx().try_registry_service() else {
            return true;
        };
        let data = std::ptr::from_ref::<DBSegmentDirectoryFiles>(self) as *mut c_void;
        // The entries are taken out before the calls: a callback may touch the registry.
        let mut entries: Vec<(String, String)> = Vec::new();
        fn collect(k: &EngineString, v: &EngineString, d: *mut c_void) {
            // SAFETY: `d` is the `Vec` above, alive for the whole EnumCategory.
            let out = unsafe { &mut *d.cast::<Vec<(String, String)>>() };
            out.push((k.as_str().to_string(), v.as_str().to_string()));
        }
        let ok = reg.borrow().enum_category(
            crate::app::CATNAME_PERSIST_DB_SEGMENT_DIRECTORY_FILES,
            Some(collect),
            (&raw mut entries).cast::<c_void>(),
        );
        if ok {
            for (k, v) in entries {
                create_db_segment_directory_files_callback(
                    &EngineString::from_str(&k),
                    &EngineString::from_str(&v),
                    data,
                );
            }
        }
        ok
    }

    /// Shuts the segment down. Returns true if it was not initialized.
    /// Otherwise it is marked uninitialized, the timer is stopped, it is closed if open, the next instance counter goes back to 1, the path is cleared, the default group is set to 0, the ID positions go back to 'at start' only, the directory handle is dropped and both maps are emptied.
    fn shutdown_impl(&self) -> bool {
        if !self.st.get().init {
            return true;
        }
        self.update(|s| s.init = false);
        self.timer.stop();
        if self.st.get().mode & 3 != 0 {
            self.close_impl();
        }
        self.update(|s| s.next_instance = 1);
        self.path.borrow_mut().clear();
        self.update(|s| s.default_group = 0);
        self.update(|s| s.allow_id_at_start = true);
        self.update(|s| s.allow_id_at_end = false);
        *self.dir.borrow_mut() = None;
        self.ext_map.borrow_mut().erase_all();
        self.records.borrow_mut().clear();
        true
    }

    /// Opens the segment. Returns true if it is already open. Fails, leaving it closed and returning false, when it is not initialized, has no path, or neither mode is requested.
    /// The open mode has bit 0 for read and bit 1 for write. When writing on a segment set up through the three-argument init, the directory must already exist (otherwise closed, false).
    /// Creates the directory handle and enumerates the `CN_DBSDF` registry entries (a registry that refuses gives false), then builds the key list. If file change detection is on and the list was built, the background timer starts. Returns the result of building the key list.
    fn open_mode(&self, read: bool, write: bool) -> bool {
        if self.st.get().mode & 3 != 0 {
            return true;
        }
        if self.st.get().init && (read || write) && !self.path.borrow().is_empty() {
            self.update(|s| s.mode = u8::from(read));
            if write {
                self.update(|s| s.mode = u8::from(read) | 2);
                if self.st.get().require_dir_on_write && !DirectoryListing::does_directory_exist(&self.path.borrow()) {
                    self.update(|s| s.mode = 0);
                    return false;
                }
            }
            if self.dir.borrow().is_none() {
                *self.dir.borrow_mut() = Some(DirectoryListing::new(&self.path.borrow(), false, false, false));
            }
            if !self.enum_registry_categories() {
                return false;
            }
            let ok = self.build_key_list();
            if ok && self.st.get().file_change_detection {
                self.start_background_thread();
            }
            return ok;
        }
        self.update(|s| s.mode = 0);
        false
    }

    /// Closes the segment. Returns true if it is not open.
    /// Otherwise it closes the open records, marks itself closed, empties the extension map and the record map, drops the directory handle, and returns true.
    fn close_impl(&self) -> bool {
        if self.st.get().mode.trailing_zeros() >= 2 {
            return true;
        }
        self.close_open_records();
        self.update(|s| s.mode = 0);
        self.ext_map.borrow_mut().erase_all();
        self.records.borrow_mut().clear();
        *self.dir.borrow_mut() = None;
        true
    }

    /// Closes every open record of every entry, then clears the open-record list.
    fn close_open_records(&self) {
        let mut map = self.records.borrow_mut();
        for e in map.values_mut() {
            for r in &e.records {
                r.close_internal();
            }
            e.records.clear();
        }
    }

    /// Sets the path. Refused (returns false) while the segment is open.
    /// Otherwise the path is copied with its separators converted to the platform's
    /// ([`framework::file::adjust_path_separators_for_platform`]: '\' made '/' on the Mac, kept on
    /// Windows), and a '/' is appended unless it already ends with a separator ('/', and '\' on
    /// Windows); an empty path also gets one. Returns true.
    fn set_path_str(&self, p: &str) -> bool {
        if self.st.get().mode & 3 != 0 {
            return false;
        }
        let mut s = framework::file::adjust_path_separators_for_platform(p);
        if !framework::file::ends_with_path_separator(&s) {
            s.push('/');
        }
        *self.path.borrow_mut() = s;
        true
    }

    fn set_segment_id_value(&self, id: u32) {
        self.update(|s| s.segment_id = id);
        if self.st.get().default_group == 0 {
            self.update(|s| s.default_group = id);
        }
    }

    // ---- names and keys -------------------------------------------------------------------

    /// Builds the file name and extension for a key. The extension is that of the key's type, and the call returns false if the table has none.
    /// The name is the instance as `%8.8x` when the group is the default group, otherwise the instance then the group as `%8.8x%8.8x`. Returns true.
    pub fn name_and_ext_from_key(&self, key: &PersistResourceKey) -> Option<(String, String)> {
        let ext = self.ext_map.borrow().resid_to_extension(key.type_id)?;
        let name = if key.group_id == self.st.get().default_group {
            format!("{:08x}", key.instance_id)
        } else {
            format!("{:08x}{:08x}", key.instance_id, key.group_id)
        };
        Some((name, ext))
    }

    /// The file name recorded for the key's entry, or None when the key has no entry.
    pub fn get_file_name_from_key(&self, key: &PersistResourceKey) -> Option<String> {
        self.records.borrow().get(&ko(key)).map(|e| e.name.clone())
    }

    /// The directory path followed by the file name, or None when there is no entry.
    pub fn get_file_path_from_key(&self, key: &PersistResourceKey) -> Option<String> {
        let name = self.get_file_name_from_key(key)?;
        Some(format!("{}{}", self.path.borrow(), name))
    }

    /// Parses a key from a file name and extension. The group defaults to the default group.
    /// If the name is 8 or more characters and IDs may sit at the start: the first min(len, 16) characters are scanned. Eight leading hex digits give the instance, and with 16 (name of at least 16) the next eight give the group.
    /// Otherwise, if IDs may sit at the end: hex digits at the end of the name are scanned (at most 16 back). Eight or more give the last eight as the instance, or the last 16 give the instance first and the group last.
    /// Otherwise, if text may be the key: the instance is `CRC24(name) | 0xff000000`. If none applies, returns None. The type comes from `extension_to_resid(ext)`.
    pub fn get_key_from_file_name(&self, name: &str, ext: &str) -> Option<PersistResourceKey> {
        let n = name.as_bytes();
        let len = n.len();
        let hex = |c: u8| c.is_ascii_hexdigit();
        let val = |b: &[u8]| u32::from_str_radix(std::str::from_utf8(b).unwrap_or("0"), 16).unwrap_or(0);
        let mut group = self.st.get().default_group;
        let mut instance: Option<u32> = None;
        if len >= 8 && self.st.get().allow_id_at_start {
            let lim = len.min(16);
            let k = n[..lim].iter().take_while(|&&c| hex(c)).count();
            if lim > 0 && k >= 8 {
                instance = Some(val(&n[..8]));
                if len >= 16 && k >= 16 {
                    group = val(&n[8..16]);
                }
            }
        }
        if instance.is_none() && len >= 8 && self.st.get().allow_id_at_end {
            let floor = if len > 15 { len - 16 } else { 0 };
            let mut p = len.wrap::<i64>() - 1;
            while p >= floor.wrap::<i64>() && hex(n[p.wrap::<usize>()]) {
                p -= 1;
            }
            let cnt = len.wrap::<i64>() - p - 1;
            if cnt >= 8 {
                if cnt >= 16 {
                    group = val(&n[len - 8..]);
                    instance = Some(val(&n[len - 16..len - 8]));
                } else {
                    instance = Some(val(&n[len - 8..]));
                }
            }
        }
        let instance = if let Some(i) = instance {
            i
        } else {
            if !self.st.get().allow_text_as_key {
                return None;
            }
            framework::hash::crc24(n, false) | 0xff00_0000
        };
        let type_id = self.ext_map.borrow().extension_to_resid(ext)?;
        Some(PersistResourceKey { type_id, group_id: group, instance_id: instance })
    }

    /// Whether the file's name and extension (without its '.') make a valid key.
    pub fn is_file_name_valid(&self, path: &str) -> bool {
        let (name, ext) = split_name_ext(path);
        self.get_key_from_file_name(&name, &ext).is_some()
    }

    /// Returns None if not initialized. Otherwise the key is (type, default group, next instance), where the next instance counts up from the counter until a free key is found. Returns None when the counter reaches -1.
    pub fn generate_new_key(&self, type_id: u32) -> Option<PersistResourceKey> {
        if !self.st.get().init {
            return None;
        }
        while self.st.get().next_instance != u32::MAX {
            let inst = self.st.get().next_instance;
            self.update(|s| s.next_instance = inst.wrapping_add(1));
            let key = PersistResourceKey { type_id, group_id: self.st.get().default_group, instance_id: inst };
            if !self.records.borrow().contains_key(&ko(&key)) {
                return Some(key);
            }
        }
        None
    }

    /// Without an output array, returns the record count. Otherwise writes each entry's file name, in key order, into `out[i]` while `i < count` and the slot is provided, and returns the count written.
    pub fn enumerate_record_files(&self, out: Option<&mut [Option<String>]>, count: u32) -> u32 {
        let map = self.records.borrow();
        let Some(out) = out else { return map.len().trunc::<u32>() };
        let mut n = 0u32;
        for e in map.values() {
            if n >= count || (n as usize) >= out.len() || out[n as usize].is_none() {
                break;
            }
            out[n as usize] = Some(e.name.clone());
            n += 1;
        }
        n
    }

    /// Requires the directory to exist (otherwise false). Splits each file in the directory into name and extension. A file whose key is not yet in the map becomes an entry named after the file. Returns true.
    pub fn build_key_list(&self) -> bool {
        let path = self.path.borrow().clone();
        if !DirectoryListing::does_directory_exist(&path) {
            return false;
        }
        let mut files = Vec::new();
        if let Some(d) = self.dir.borrow().as_ref() {
            d.read_directory_file_entries_into_string_list(&mut files);
        } else {
            DirectoryListing::new(&path, false, false, false).read_directory_file_entries_into_string_list(&mut files);
        }
        for f in files {
            let (name, ext) = split_name_ext(&f);
            if let Some(key) = self.get_key_from_file_name(&name, &ext) {
                self.records
                    .borrow_mut()
                    .entry(ko(&key))
                    .or_insert_with(|| RecordData { name: f.clone(), records: Vec::new() });
            }
        }
        true
    }

    /// Without `add`, erases the first entry that has no open records and whose lower-cased file name equals `file` (returns true).
    /// With `add`, the file's name and extension make a key. If the map does not have that key, an entry named `file` is added. Always returns false.
    pub fn add_file(&self, file: &str, add: bool) -> bool {
        if !add {
            let mut map = self.records.borrow_mut();
            let found =
                map.iter().find(|(_, e)| e.records.is_empty() && e.name.to_ascii_lowercase() == file).map(|(k, _)| *k);
            if let Some(k) = found {
                map.remove(&k);
                return true;
            }
            return false;
        }
        let (name, ext) = split_name_ext(file);
        if let Some(key) = self.get_key_from_file_name(&name, &ext) {
            self.records
                .borrow_mut()
                .entry(ko(&key))
                .or_insert_with(|| RecordData { name: file.to_string(), records: Vec::new() });
        }
        false
    }

    // ---- file change detection ------------------------------------------------------------

    /// Changing the flag stops the timer when disabled, or starts it when enabled and the segment is initialized. The period is `max(seconds, 15)`. Returns true.
    pub fn set_file_change_detection(&self, enable: bool, seconds: u32) -> bool {
        if self.st.get().file_change_detection != enable {
            if !enable {
                self.timer.stop();
            } else if self.st.get().init {
                self.start_background_thread();
            }
            self.update(|s| s.file_change_detection = enable);
        }
        self.update(|s| s.check_period = seconds.max(15));
        true
    }

    /// Leaves a running timer alone. Otherwise arms a one-shot timer that calls [`Self::do_file_change_check`] after a random delay of between `period` and `period << 1` seconds.
    pub fn start_background_thread(&self) {
        if self.timer.is_running() {
            return;
        }
        let secs = self.random.borrow_mut().random_sint32_range_uniform(
            self.st.get().check_period.cast_signed(),
            (self.st.get().check_period << 1).cast_signed(),
        );
        let weak = self.me.clone();
        self.timer.set_callback_function(Some(Box::new(move || {
            if let Some(s) = weak.upgrade() {
                s.do_file_change_check();
            }
        })));
        self.timer.start_one_shot((secs.cast_unsigned()).wrapping_mul(1000), None);
    }

    /// Returns false if not initialized. Lists the directory's files, keeps the valid names (lower-cased), and collects the record file names (lower-cased).
    /// When both lists are non-empty, names present in both are removed from both. Record names left over are erased via `add_file(name, false)`, and file names left over are added via `add_file(name, true)`.
    /// Re-arms the timer when detection is on. Returns whether anything changed.
    pub fn do_file_change_check(&self) -> bool {
        if !self.st.get().init {
            return false;
        }
        let mut changed = false;
        let mut files = Vec::new();
        let listed = DirectoryListing::new(&self.path.borrow(), false, false, false)
            .read_directory_file_entries_into_string_list(&mut files);
        if listed {
            let count = self.enumerate_record_files(None, 0);
            files.retain(|f| self.is_file_name_valid(f));
            for f in &mut files {
                *f = f.to_ascii_lowercase();
            }
            if count != 0 && !files.is_empty() {
                let mut slots: Vec<Option<String>> = vec![Some(String::new()); count as usize];
                self.enumerate_record_files(Some(&mut slots), count);
                for x in slots.iter_mut().flatten() {
                    *x = x.to_ascii_lowercase();
                }
                let mut removed = 0u32;
                files.retain(|f| match slots.iter().position(|s| s.as_deref() == Some(f.as_str())) {
                    Some(i) => {
                        slots[i] = None;
                        removed += 1;
                        false
                    }
                    None => true,
                });
                if removed < count {
                    for s in slots.iter().flatten() {
                        self.add_file(s, false);
                    }
                    changed = true;
                }
                if !files.is_empty() {
                    changed = true;
                    for f in &files {
                        self.add_file(f, true);
                    }
                }
            }
        }
        if self.st.get().file_change_detection {
            let p = self.st.get().check_period;
            let secs = self.random.borrow_mut().random_sint32_range_uniform(p.cast_signed(), (p << 1).cast_signed());
            self.timer.start_one_shot((secs.cast_unsigned()).wrapping_mul(1000), None);
        }
        changed
    }

    // ---- records --------------------------------------------------------------------------

    /// Returns None when no flags are given or the segment is not initialized. An existing entry with open records refuses flags 2 and 3, and flag 1 when its first record is not read-only. A missing entry refuses flag 1.
    /// The file name is the key's generated name plus `.` and the extension for flag 3, otherwise the entry's stored name (empty if none). The path is the directory joined with that name.
    /// A new `DBSDFRecord` is initialized with the key, path and flags (failing gives None) and added to the entry's records. A missing entry is created and named first. Returns the record.
    fn open_record_internal(&self, key: &PersistResourceKey, flags: u32) -> Option<Rc<dyn PersistDBRecord>> {
        if flags == 0 || !self.st.get().init {
            return None;
        }
        let exists = {
            let map = self.records.borrow();
            if let Some(e) = map.get(&ko(key)) {
                if !e.records.is_empty() && ((flags | 1) == 3 || e.records[0].mode() != SDF_READ) {
                    return None;
                }
                true
            } else {
                if flags == SDF_READ {
                    return None;
                }
                false
            }
        };
        let name = if flags == SDF_WRITE {
            // createFileNameFromKey's result is not looked at: both strings stay empty on failure.
            let (n, e) = self.name_and_ext_from_key(key).unwrap_or_default();
            format!("{n}.{e}")
        } else {
            self.get_file_name_from_key(key).unwrap_or_default()
        };
        let full = format!("{}{}", self.path.borrow(), name);
        let rec = DBSDFRecord::new(self.as_segment());
        if !PersistDBSDFRecord::init(&*rec, key, &EngineString::from_str(&full), flags) {
            return None;
        }
        {
            let mut map = self.records.borrow_mut();
            let e = map.entry(ko(key)).or_default();
            e.records.push(rec.clone());
            if !exists {
                e.name = name;
            }
        }
        // The interface lookup (PersistDBRecord) hands the caller its reference; the local one goes.
        Some(rec as Rc<dyn PersistDBRecord>)
    }

    /// The entry of `rec`'s key and the position of `rec` among its records.
    fn find_record(&self, rec: &dyn PersistDBRecord) -> Option<(KeyOrder, usize)> {
        let key = ko(&rec.get_key());
        let addr = std::ptr::from_ref::<dyn PersistDBRecord>(rec).cast::<()>();
        let map = self.records.borrow();
        let e = map.get(&key)?;
        let i = e.records.iter().position(|r| Rc::as_ptr(r).cast::<()>() == addr)?;
        Some((key, i))
    }

    /// Removes the record from the list, releasing its reference.
    fn erase_record(&self, key: KeyOrder, i: usize) {
        let mut map = self.records.borrow_mut();
        // the removed `Rc` is the Release
        let _ = map.get_mut(&key).map(|e| e.records.remove(i));
    }

    /// Finds the entry for the record's key, closes the record through its internal close path, and removes the entry from the list. Returns true if this happens, otherwise false.
    pub fn do_close_record(&self, rec: &dyn PersistDBRecord) -> bool {
        let Some((key, i)) = self.find_record(rec) else { return false };
        let r = self.records.borrow()[&key].records[i].clone();
        r.close_internal();
        self.erase_record(key, i);
        true
    }

    /// Like `do_close_record`, but aborts the record instead of closing it.
    pub fn do_abort_record(&self, rec: &dyn PersistDBRecord) -> bool {
        let Some((key, i)) = self.find_record(rec) else { return false };
        let r = self.records.borrow()[&key].records[i].clone();
        r.abort_internal();
        self.erase_record(key, i);
        true
    }

    /// The file of an entry: directory + name.
    fn file_of(&self, key: &PersistResourceKey) -> Option<String> {
        self.records.borrow().get(&ko(key)).map(|e| format!("{}{}", self.path.borrow(), e.name))
    }

    /// Opens the record for the key. Bit 1 of `mode` requests read-write access. Otherwise, if bit 0 is clear, no access flag is passed; if bit 0 is set, the record is opened with flag 1.
    pub fn do_open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        if mode & 2 != 0 {
            return self.open_record_internal(key, SDF_READ_WRITE);
        }
        if mode & 1 == 0 {
            return None;
        }
        self.open_record_internal(key, SDF_READ)
    }

    /// Opens the record for the key with read-write access.
    pub fn do_open_record_for_write(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        self.open_record_internal(key, SDF_READ_WRITE)
    }

    /// Creates a new record for the key, opened in write mode.
    pub fn do_create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        self.open_record_internal(key, SDF_WRITE)
    }

    /// Returns whether the key has an entry.
    pub fn do_test_for_record(&self, key: &PersistResourceKey) -> bool {
        self.records.borrow().contains_key(&ko(key))
    }

    /// When the segment is initialized and the key's entry has no open records, removes the entry and deletes its file, returning true.
    pub fn do_delete_record(&self, key: &PersistResourceKey) -> bool {
        if !self.st.get().init {
            return false;
        }
        {
            let map = self.records.borrow();
            match map.get(&ko(key)) {
                Some(e) if e.records.is_empty() => {}
                _ => return false,
            }
        }
        let file = self.file_of(key).expect("entry");
        self.records.borrow_mut().remove(&ko(key));
        let _ = std::fs::remove_file(file);
        true
    }

    /// Returns -1 if the segment is not initialized or the key has no entry. If the entry has an open write record (modes 2 and 3), returns that record's size. Otherwise returns the file's length, which is -1 for a missing file.
    pub fn do_get_record_size(&self, key: &PersistResourceKey) -> u32 {
        if !self.st.get().init {
            return u32::MAX;
        }
        let mut size = u32::MAX;
        {
            let map = self.records.borrow();
            let Some(e) = map.get(&ko(key)) else { return u32::MAX };
            for r in &e.records {
                if r.mode() & !1 == SDF_READ_WRITE {
                    size = av_iface::PersistDBSerialRecord::get_size(&**r);
                }
            }
        }
        if size != u32::MAX {
            return size;
        }
        let file = self.file_of(key).expect("entry");
        std::fs::metadata(file).map_or(u32::MAX, |m| m.len().trunc::<u32>())
    }

    /// Returns -1 and sets `size` to 0 if the segment is not initialized, the key has no entry, or the entry holds exactly one record which is a write record. If `buf` is null, sets `size` to 0 and returns the file's length. Otherwise opens the file for reading; if that fails, returns -1 and sets `size` to 0. Otherwise sets `size` to the smaller of the file length and the requested size, fills the buffer with that many bytes, and returns the value.
    pub fn do_read_record(&self, key: &PersistResourceKey, buf: *mut c_void, size: &mut u32) -> u32 {
        let (ret, got) = (|| {
            if !self.st.get().init {
                return (u32::MAX, 0);
            }
            {
                let map = self.records.borrow();
                let Some(e) = map.get(&ko(key)) else { return (u32::MAX, 0) };
                if e.records.len() == 1 && e.records[0].mode() & !1 == SDF_READ_WRITE {
                    return (u32::MAX, 0);
                }
            }
            let file = self.file_of(key).expect("entry");
            if buf.is_null() {
                return (std::fs::metadata(&file).map_or(u32::MAX, |m| m.len().trunc::<u32>()), 0);
            }
            let Ok(bytes) = std::fs::read(&file) else { return (u32::MAX, 0) };
            let n = (bytes.len().trunc::<u32>()).min(*size) as usize;
            // SAFETY: the caller's buffer holds *size bytes (the original's contract); n <= *size.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), n) };
            (n.trunc::<u32>(), n.trunc::<u32>())
        })();
        *size = got;
        ret
    }

    /// Returns the number of keys, in order, that the filter accepts (all keys when no filter is given). When a list is given, the accepted keys are inserted into it.
    pub fn key_list(
        &self,
        list: Option<&dyn PersistResourceKeyListInterface>,
        filter: Option<&dyn PersistResourceKeyFilter>,
    ) -> u32 {
        let keys: Vec<KeyOrder> = self.records.borrow().keys().copied().collect();
        let mut n = 0;
        for (t, g, i) in keys {
            let k = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
            if filter.is_none_or(|f| f.is_key_included(&k)) {
                if let Some(l) = list {
                    l.insert(&k);
                }
                n += 1;
            }
        }
        n
    }
}

/// Splitpath(path): the file name without its extension and the extension without its '.'.
fn split_name_ext(path: &str) -> (String, String) {
    let p = framework::path::splitpath_c(path.as_bytes());
    let name = String::from_utf8_lossy(&p.fname).into_owned();
    let ext = String::from_utf8_lossy(p.ext.get(1..).unwrap_or(&[])).into_owned();
    (name, ext)
}

/// Enumeration callback for the `CN_DBSDF` config category. It only acts when the key, parsed as hex, equals the segment's default group; otherwise it does nothing.
/// The value is a comma-separated list of `RESID:ext[:flags]` entries. Each token is trimmed, empty tokens are skipped, and the token is lower-cased. The text before the first ':' is the RESID, parsed as hex; the rest is the extension text.
/// A `:filenameasinstanceid` suffix turns on text-as-key for the segment and is cut from the extension text from that point on. The resulting association is stored in the extension map.
pub fn create_db_segment_directory_files_callback(
    key: &EngineString,
    entries: &EngineString,
    segment_ptr: *mut c_void,
) {
    // SAFETY: the callers pass the segment itself, alive for the whole EnumCategory.
    let seg = unsafe { &*(segment_ptr as *const DBSegmentDirectoryFiles) };
    if framework::xglobal::atou32_hex(key.as_str().as_bytes()) != seg.st.get().default_group {
        return;
    }
    let mut rest = entries.as_str().to_string();
    loop {
        let (tok, tail) = match rest.find(',') {
            Some(p) => (rest[..p].to_string(), Some(rest[p + 1..].to_string())),
            None => (rest.clone(), None),
        };
        let tok = tok.trim().to_ascii_lowercase();
        if !tok.is_empty() {
            let (id_text, mut ext) = match tok.find(':') {
                Some(p) => (tok[..p].to_string(), tok[p + 1..].to_string()),
                None => (String::new(), tok.clone()),
            };
            if let Some(p) = ext.find(":filenameasinstanceid") {
                seg.set_allow_text_as_key(true);
                ext.truncate(p);
            }
            seg.ext_map
                .borrow_mut()
                .add_resid_to_extension_association(framework::xglobal::atou32_hex(id_text.as_bytes()), &ext);
        }
        match tail {
            Some(t) if !tok.is_empty() || !t.is_empty() => rest = t,
            _ => break,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// COM faces
// ---------------------------------------------------------------------------------------------

impl Object for DBSegmentDirectoryFiles {
    // Queries an interface. Interface ID 0x856c8cf7 returns the object itself. The persist-segment interface (0x656b8f0c) and the unknown interface return the base persist-segment object. Each successful return adds a reference.
    framework::interfaces! { DBSegmentDirectoryFiles {
        dyn PersistDBSegmentDirectoryFiles,
        dyn PersistDBSegment,
        dyn Object,
    } }
}

impl PersistDBSegmentDirectoryFiles for DBSegmentDirectoryFiles {
    fn set_allowed_id_positions(&self, a: bool, b: bool) -> bool {
        self.set_allowed_id_positions_flags(a, b);
        true
    }
    fn path(&self) -> EngineString {
        EngineString::from_str(&DBSegmentDirectoryFiles::path(self))
    }
    fn get_file_name_from_key(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool {
        match DBSegmentDirectoryFiles::get_file_name_from_key(self, key) {
            Some(name) => {
                out.copy_from(&EngineString::from_str(&name));
                true
            }
            None => false,
        }
    }
}

impl PersistDBSegment for DBSegmentDirectoryFiles {
    fn init(&self) -> bool {
        self.init_1()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn open(&self, read: bool, write: bool) -> bool {
        self.open_mode(read, write)
    }
    /// Reports whether either access bit is set in the mode.
    fn is_open(&self) -> bool {
        self.st.get().mode & 3 != 0
    }
    fn close(&self) -> u32 {
        u32::from(self.close_impl())
    }
    /// Always reports success.
    fn flush(&self) -> bool {
        true
    }
    fn get_path(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.path.borrow());
    }
    fn set_path(&self, path: &EngineString) -> u32 {
        u32::from(self.set_path_str(path.as_str()))
    }
    fn lock(&self) -> bool {
        true
    }
    fn unlock(&self) -> bool {
        true
    }
    /// Returns the stored segment ID.
    fn get_segment_id(&self) -> u32 {
        self.st.get().segment_id
    }
    /// Stores the segment ID. If the default group is still 0, it is also set to the segment ID. Returns true.
    fn set_segment_id(&self, segment_id: u32) -> bool {
        self.set_segment_id_value(segment_id);
        true
    }
    /// Returns the number of keys matching the filter, computed by listing keys with no output list.
    fn get_record_count(&self, filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        self.key_list(None, filter.map(|f| &**f))
    }
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        self.key_list(out_list.map(|l| &**l), filter.map(|f| &**f))
    }
    /// Lists all keys into the given list with no filter, returning true when the count is nonzero.
    fn get_resource_key_list_2(&self, out_list: &dyn PersistResourceKeyListInterface) -> bool {
        self.key_list(Some(out_list), None) != 0
    }
    /// Delegates to the record-existence check.
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.do_test_for_record(key))
    }
    /// Delegates to the record size query.
    fn get_record_size(&self, key: &PersistResourceKey) -> u32 {
        self.do_get_record_size(key)
    }
    /// Delegates to the record open routine.
    fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        self.do_open_record(key, mode)
    }
    /// Delegates to the create-new-record routine.
    fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        self.do_create_new_record(key)
    }
    /// Delegates to the record close routine.
    fn close_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        let r = record.expect("CloseRecord(0): the original dereferences it");
        u32::from(self.do_close_record(&**r))
    }
    /// Closes the record. If it closes successfully, releases the pointer and returns true.
    fn close_record_2(&self, record: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        if self.close_record(record.as_ref()).trunc::<u8>() == 0 {
            return false;
        }
        *record = None;
        true
    }
    /// Delegates to the record abort routine.
    fn abort_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        let r = record.expect("AbortRecord(0): the original dereferences it");
        u32::from(self.do_abort_record(&**r))
    }
    fn abort_record_2(&self, record: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        if self.abort_record(record.as_ref()).trunc::<u8>() == 0 {
            return false;
        }
        *record = None;
        true
    }
    /// Delegates to the delete record routine.
    fn delete_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.do_delete_record(key))
    }
    /// Delegates to the read record routine.
    fn read_record(&self, key: &PersistResourceKey, buffer: *mut c_void, size: &mut u32) -> u32 {
        self.do_read_record(key, buffer, size)
    }
    /// Record writing is a stub that always returns 0.
    fn write_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: u32) -> u32 {
        0
    }
    fn init_2(&self, segment_id: u32, path: Option<&EngineString>, create: bool) -> bool {
        self.init_with_path(segment_id, path, create)
    }
}

impl Drop for DBSegmentDirectoryFiles {
    /// Dropping the segment directory stops its timer when the timer's member destructor runs.
    fn drop(&mut self) {
        self.timer.stop();
    }
}

#[cfg(test)]
mod tests;
