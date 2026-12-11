//! Mirrors the INI loader used at startup. The host opens the INI resource, builds the loader over it, and calls `enum_default_entries`, which applies these in order: [Config] default player classes, [`SndFileDefaultDataSourceClassIds`], [`PackedDbSegments`], the DB segments ([Config] `AllowTextAsKey`, [`DBSegments`], [`DBSegmentDirectoryFiles`]), [`TrackDataBlocks`], [`HitManTypeGroups`], [`SndDataSourceCreators`] (plus the sections they name), [`SndCreators`] (plus their sections), and [`ResourceFactories`].
//! Section names are matched lower-case. Entries are the lines after a section header, up to the next line starting with '[' (after trimming leading whitespace). Empty lines and lines starting with ';' are skipped. Each line splits at the first '=': the key is right-trimmed, the value is trimmed with inline comments kept, and entries with an empty key or value are skipped. Callbacks run in file order.
//! The single-entry read returns the first entry whose lower-cased key matches, even if its value is empty.
//! Case mapping is ASCII only, and bytes are kept as they are (one char per byte).
//! Most Init functions collect a section into a map keyed by the converted key (later duplicates win) and process it in ascending key order.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::com::{self, DynObj, Object};
use crate::ids;
use crate::interfaces::{SndDataSourceCreator, SoundCreator};
use crate::rzutil::convert_to_uint32;

use super::hit_list::split_token;
use super::resource::register_hit_resource_factory;

/// The IniFile subset cHitIniFile uses.
pub struct IniFile {
    lines: Vec<String>,
    /// lower-case section name → index of its header line.
    sections: HashMap<String, usize>,
}

fn is_ws(c: char) -> bool {
    c == ' ' || c == '\t' || c == '\r' || c == '\n'
}

impl IniFile {
    pub fn from_bytes(data: &[u8]) -> Self {
        let text: String = data.iter().map(|&b| b as char).collect();
        let lines: Vec<String> = text.split(['\n', '\r']).map(std::string::ToString::to_string).collect();
        let mut sections = HashMap::default();
        for (i, l) in lines.iter().enumerate() {
            let t = l.trim_start_matches(is_ws);
            if let Some(rest) = t.strip_prefix('[')
                && let Some(end) = rest.find(']')
            {
                sections.entry(rest[..end].to_ascii_lowercase()).or_insert(i);
            }
        }
        Self { lines, sections }
    }

    /// `SectionExists`.
    pub fn section_exists(&self, section: &str) -> bool {
        self.sections.contains_key(&section.to_ascii_lowercase())
    }

    /// The (key, value) entries of a section in file order (`EnumEntries`:
    /// empty keys or values dropped).
    pub fn entries(&self, section: &str) -> Vec<(String, String)> {
        self.raw_entries(section).into_iter().filter(|(k, v)| !k.is_empty() && !v.is_empty()).collect()
    }

    /// Every `key=value` line of a section in file order, empty parts kept.
    fn raw_entries(&self, section: &str) -> Vec<(String, String)> {
        let Some(&h) = self.sections.get(&section.to_ascii_lowercase()) else { return Vec::new() };
        let mut out = Vec::new();
        for l in &self.lines[h + 1..] {
            let mut line = l.trim_start_matches(is_ws).to_string();
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                break;
            }
            let key = split_token(&mut line, "=");
            let key = key.trim_end_matches(is_ws).to_string();
            let value = line.trim_matches(is_ws).to_string();
            out.push((key, value));
        }
        out
    }

    /// EnumEntries(section, callback).
    pub fn enum_entries(&self, section: &str, mut f: impl FnMut(&str, &str)) -> bool {
        if !self.section_exists(section) {
            return false;
        }
        for (k, v) in self.entries(section) {
            f(&k, &v);
        }
        true
    }

    /// ReadEntry(section, key): the first line whose key matches, even with
    /// an empty value.
    pub fn read_entry(&self, section: &str, key: &str) -> Option<String> {
        let k = key.to_ascii_lowercase();
        self.raw_entries(section).into_iter().find(|(e, _)| e.to_ascii_lowercase() == k).map(|(_, v)| v)
    }

    /// `IniFileCallbackAddLineToStringMap` over a section.
    pub fn string_map(&self, section: &str) -> BTreeMap<u32, String> {
        let mut m = BTreeMap::new();
        for (k, v) in self.entries(section) {
            m.insert(convert_to_uint32(&k), v);
        }
        m
    }
}

thread_local! {
    /// Maps each sound creator id to the section that lists its data source groups.
    static SECTION_NAMES: RefCell<BTreeMap<u32, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// The `%DataDirectory%` placeholder tag.
pub const DATA_DIRECTORY_TAG: &str = "%DataDirectory%";

/// `AdjustPathSeparatorsForPlatform`: on the Mac '\\' → '/'; on Windows the path is kept
/// (see [`framework::file::adjust_path_separators_for_platform`]).
pub fn adjust_path_separators(p: &str) -> String {
    framework::file::adjust_path_separators_for_platform(p)
}

pub struct HitIniFile {
    ini: IniFile,
    /// fb0: the sound system's data directory (constructor).
    data_dir: String,
    /// fa0: [Config] `AllowTextAsKey` == "true".
    allow_text_as_keys: Cell<bool>,
    /// f88: segment ids excluded from [`DBSegments`] (filled by
    /// [`PackedDbSegments`] entries).
    hidden_segments: RefCell<BTreeSet<u32>>,
}

impl HitIniFile {
    /// cHitIniFile(FileInterface*) with the file's bytes.
    pub fn new(file_bytes: &[u8]) -> Rc<Self> {
        let data_dir = com::snd_sys().map_or_default(|s| s.data_directory());
        Rc::new(HitIniFile {
            ini: IniFile::from_bytes(file_bytes),
            data_dir,
            allow_text_as_keys: Cell::new(false),
            hidden_segments: RefCell::new(BTreeSet::new()),
        })
    }

    /// `cHitIniFile::Create` (CLSID 1031810407): no file yet.
    pub fn new_empty() -> Rc<Self> {
        Self::new(b"")
    }

    pub fn ini(&self) -> &IniFile {
        &self.ini
    }

    /// fa0, as `InitDBSegments` left it.
    pub fn allow_text_as_keys(&self) -> bool {
        self.allow_text_as_keys.get()
    }

    /// Applies all default INI sections, in the order described above.
    pub fn enum_default_entries(&self) -> bool {
        if let Some(mgr) = com::snd_mgr() {
            if let Some(v) = self.ini.read_entry("Config", "DefaultSndDataSourcePlayer2DClassId") {
                mgr.set_default_snd_data_source_player_2d_class_id(convert_to_uint32(&v));
            }
            if let Some(v) = self.ini.read_entry("Config", "DefaultSndDataSourcePlayer3DClassId") {
                mgr.set_default_snd_data_source_player_3d_class_id(convert_to_uint32(&v));
            }
        }
        if let Some(sys) = com::snd_sys() {
            for (_, mut v) in self.ini.string_map("SndFileDefaultDataSourceClassIds") {
                let tok = split_token(&mut v, ",");
                sys.set_extension_default_data_source_class_id(&v, convert_to_uint32(&tok));
            }
        }
        self.init_packed_db_segments();
        self.init_db_segments();
        self.init_track_data_blocks();
        self.init_hit_man_type_groups();
        self.init_data_source_creators();
        self.init_snd_creators();
        self.init_resource_factories();
        true
    }

    /// `InitPackedDBSegments`: [`PackedDbSegments`] (absent from the game's INI).
    pub fn init_packed_db_segments(&self) -> bool {
        for (k, v) in self.ini.string_map("PackedDbSegments") {
            self.process_packed_db_segment_entry(k, &v);
        }
        true
    }

    /// A path that the file system reports as missing ends the entry with true: nothing is created and the section's keys are not hidden.
    /// Otherwise the class for the clsid must be found (the only failing step). Init runs (its result is ignored),
    /// then the segment is added to `HitMan` and registered with the resource manager. The keys of the named
    /// section become hidden segment ids.
    /// The shipped INI has no [`PackedDbSegments`] section.
    /// Unlike the original game, the segment is a [`PackedDbSegment`] stand-in whose file the core resource
    /// manager reads; the class id is not checked.
    pub fn process_packed_db_segment_entry(&self, id: u32, entry: &str) -> bool {
        let mut rest = entry.to_string();
        let _clsid = split_token(&mut rest, ";");
        let section = split_token(&mut rest, ";");
        let mut path = rest.trim_matches(is_ws).to_string();
        if let Some(p) = path.strip_prefix(DATA_DIRECTORY_TAG) {
            path = adjust_path_separators(&format!("{}{}", self.data_dir, p));
        }
        if !framework::file::file_exists(&framework::string::EngineString::from_str(&path)) {
            return true;
        }
        let seg = PackedDbSegment::new(&path);
        // Init + the resource manager's registration; the result is ignored.
        let _ = crate::resources::add_dat_file(std::path::Path::new(&path));
        if let Some(hm) = super::hm() {
            hm.add_db_segment(id, Some(DbSegment::Packed(seg)));
        }
        for (k, _) in self.ini.string_map(&section) {
            self.hidden_segments.borrow_mut().insert(k);
        }
        true
    }

    /// `InitDBSegments` (vtable fd0).
    pub fn init_db_segments(&self) -> bool {
        // The config key is spelled `AllowTextAsKey`, without a trailing 's'.
        if let Some(v) = self.ini.read_entry("Config", "AllowTextAsKey") {
            self.allow_text_as_keys.set(v == "true");
        }
        let segs = self.ini.string_map("DBSegments");
        let files = self.ini.string_map("DBSegmentDirectoryFiles");
        let hidden = self.hidden_segments.borrow().clone();
        for (id, v) in &segs {
            if !hidden.contains(id) {
                self.process_db_segments_entry_create(*id, v);
            }
        }
        for (id, v) in &files {
            if !hidden.contains(id) {
                self.process_db_segment_directory_files_entry(*id, v);
            }
        }
        for (id, v) in &segs {
            if !hidden.contains(id) {
                self.process_db_segments_entry_init(*id, v);
            }
        }
        true
    }

    /// ProcessDBSegmentsEntryCreate(id, "clsid;path"): the segment object,
    /// SetAllowedIDPositions(1, 1), `SetAllowTextAsKey`, HitMan->AddDBSegment.
    pub fn process_db_segments_entry_create(&self, id: u32, v: &str) -> bool {
        let clsid = convert_to_uint32(v);
        let Some(seg) = com::get_class_object(clsid, super::IID_IGZPERSISTDBSEGMENT).and_then(directory_files_segment)
        else {
            return false;
        };
        seg.set_allowed_id_positions(true, true);
        seg.set_allow_text_as_key(self.allow_text_as_keys.get());
        if let Some(hm) = super::hm() {
            hm.add_db_segment(id, Some(DbSegment::DirectoryFiles(seg)));
        }
        true
    }

    /// ProcessDBSegmentDirectoryFilesEntry(group, "type:ext,…"): each type
    /// gets its extension in the segment and `AddTypeToGroupAssociation(type,
    /// group)` in `HitMan`.
    pub fn process_db_segment_directory_files_entry(&self, id: u32, v: &str) -> bool {
        let Some(hm) = super::hm() else { return false };
        let Some(seg) = hm.find_db_segment(id).and_then(|s| s.directory_files()) else {
            return false;
        };
        let mut value = v.to_string();
        let mut tok = split_token(&mut value, ",");
        while !tok.is_empty() {
            let t = split_token(&mut tok, ":");
            let ty = convert_to_uint32(&t);
            seg.add_extension_association(ty, &tok);
            tok = split_token(&mut value, ",");
            hm.add_type_to_group_association(ty, id);
        }
        let t = split_token(&mut value, ":");
        let ty = convert_to_uint32(&t);
        seg.add_extension_association(ty, &value);
        hm.add_type_to_group_association(ty, id);
        true
    }

    /// ProcessDBSegmentsEntryInit(id, "clsid;path"): Init(id, path, true)
    /// on the segment, then `RegisterDBSegmentBack`. The original does not
    /// check `FindDBSegment`'s result (NULL dereference without a segment).
    pub fn process_db_segments_entry_init(&self, id: u32, v: &str) -> bool {
        let mut rest = v.to_string();
        let _ = split_token(&mut rest, ";");
        let mut path = rest.trim_matches(is_ws).to_string();
        if let Some(p) = path.strip_prefix(DATA_DIRECTORY_TAG) {
            path = adjust_path_separators(&format!("{}{}", self.data_dir, p));
        }
        let Some(hm) = super::hm() else { return true };
        let Some(seg) = hm.find_db_segment(id).and_then(|s| s.directory_files()) else {
            return false;
        };
        seg.init(id, &path, true)
    }

    /// `InitTrackDataBlocks`: HitMan->LoadHitFile(data dir + value) with the
    /// separators adjusted.
    pub fn init_track_data_blocks(&self) -> bool {
        for (_, v) in self.ini.string_map("TrackDataBlocks") {
            let path = adjust_path_separators(&format!("{}{}", self.data_dir, v));
            self.process_track_data_block_entry(&path);
        }
        true
    }

    pub fn process_track_data_block_entry(&self, path: &str) -> bool {
        super::hm().is_some_and(|hm| hm.load_hit_file(path))
    }

    /// `InitHitManTypeGroups`: `AddTypeToGroupAssociation(key, value…)` for
    /// each comma separated value (key first: see `cHitMan::GetHitList`).
    pub fn init_hit_man_type_groups(&self) -> bool {
        let Some(hm) = super::hm() else { return true };
        for (k, mut v) in self.ini.string_map("HitManTypeGroups") {
            let mut tok = split_token(&mut v, ",");
            while !tok.is_empty() {
                hm.add_type_to_group_association(k, convert_to_uint32(&tok));
                tok = split_token(&mut v, ",");
            }
            hm.add_type_to_group_association(k, convert_to_uint32(&v));
        }
        true
    }

    /// `InitDataSourceCreators`: [`SndDataSourceCreators`] in file order
    /// (`IniFileCallbackSndDataSourceCreators`: "section=clsid,id" → the
    /// creator registered with the sound manager under `id`), then every
    /// remembered section (ascending creator id) through
    /// `IniFileCallbackSndDataSourceEntry`: AddSndDataSourceDef(key, value).
    pub fn init_data_source_creators(&self) -> bool {
        let mgr = com::snd_mgr();
        for (section, mut v) in self.ini.entries("SndDataSourceCreators") {
            let tok = split_token(&mut v, ",");
            let clsid = convert_to_uint32(&tok);
            let id = convert_to_uint32(&v);
            let c = com::create::<dyn SndDataSourceCreator>(clsid);
            if let (Some(m), Some(c)) = (&mgr, c) {
                m.register_snd_data_source_creator(c, id);
            }
            SECTION_NAMES.with(|s| s.borrow_mut().insert(id, section.clone()));
        }
        let sections = SECTION_NAMES.with(|s| s.borrow().clone());
        for (id, section) in sections {
            for (k, v) in self.ini.entries(&section) {
                if let Some(c) = mgr.as_ref().and_then(|m| m.get_snd_data_source_creator(id)) {
                    c.add_snd_data_source_def(convert_to_uint32(&k), &v);
                }
            }
        }
        true
    }

    /// `InitSndCreators`: [`SndCreators`] "clsid=section[,parser]": the creator
    /// registered with the sound manager, then RegisterSoundDef(key, value)
    /// for each entry of its section (the parser part is ignored).
    pub fn init_snd_creators(&self) -> bool {
        for (clsid, mut v) in self.ini.string_map("SndCreators") {
            let tok = split_token(&mut v, ",");
            let section = if tok.is_empty() { v.clone() } else { tok };
            let Some(c) = com::create::<dyn SoundCreator>(clsid) else {
                continue;
            };
            let Some(mgr) = com::snd_mgr() else { continue };
            mgr.register_snd_creator(c.clone());
            if !section.is_empty() {
                for (k, val) in self.ini.entries(&section) {
                    c.register_sound_def(convert_to_uint32(&k), &val, 0, None);
                }
            }
        }
        true
    }

    /// `InitResourceFactories`: [`ResourceFactories`] "type=clsid":
    /// RegisterObjectFactory(clsid, type, NULL).
    pub fn init_resource_factories(&self) -> bool {
        for (t, v) in self.ini.string_map("ResourceFactories") {
            register_hit_resource_factory(convert_to_uint32(&v), t);
        }
        true
    }
}

crate::concrete_face!(HitIniFile = super::IID_IHITINIFILE);

impl Object for HitIniFile {
    framework::interfaces! { HitIniFile {
        id super::IID_IHITINIFILE => |s| s.clone() as framework::DynObj,
        dyn Object,
    } }
}

/// The `SndDataSourceCreatorSectionName` map (diagnostics / tests).
pub fn snd_data_source_creator_sections() -> BTreeMap<u32, String> {
    SECTION_NAMES.with(|s| s.borrow().clone())
}

/// Clears `SndDataSourceCreatorSectionName` (tests).
pub fn reset_static_state() {
    SECTION_NAMES.with(|s| s.borrow_mut().clear());
}

// ---------------------------------------------------------------------------
// Directory DB segment stand-in
// ---------------------------------------------------------------------------

/// CLSID of DBSegmentDirectoryFiles (`ResManCOMDirector` `AddCls` -1602630117).
pub const CLSID_GZDBSEGMENTDIRECTORYFILES: u32 = 0xA079_CE1B;

/// The PersistDBSegmentDirectoryFiles / PersistDBSegment slots
/// cHitIniFile calls on a [`DBSegments`] segment. The object behind it is
/// `Persist`'s DBSegmentDirectoryFiles: the application installs its port
/// with [`set_directory_files_class`]; without it (the sound crate on its
/// own) [`DirectoryDbSegment`] stands in.
pub trait HitDirectoryFilesSegment: Object {
    /// The segment as Object (what HitMan->AddDBSegment keeps).
    fn as_unknown(self: Rc<Self>) -> Rc<dyn Object>;
    /// Sets which ID positions are allowed, from the two flags.
    fn set_allowed_id_positions(&self, a: bool, b: bool);
    /// SetAllowTextAsKey(bool).
    fn set_allow_text_as_key(&self, b: bool);
    /// Returns the extension map, then adds an association from a type to an extension.
    fn add_extension_association(&self, t: u32, ext: &str) -> bool;
    /// Initializes the segment from an id, a path and a create flag.
    fn init(&self, id: u32, path: &str, create: bool) -> bool;
}
framework::interface_id!(dyn HitDirectoryFilesSegment = super::IID_IGZPERSISTDBSEGMENT);

/// What an interface lookup of a directory-files segment carries: its
/// [`HitDirectoryFilesSegment`] face.
pub fn directory_files_iface(seg: Rc<dyn HitDirectoryFilesSegment>) -> DynObj {
    framework::answer!(dyn HitDirectoryFilesSegment, seg)
}

/// The segment behind an interface made by [`directory_files_iface`].
#[allow(
    clippy::needless_pass_by_value,
    reason = "used as a function item by Option::and_then callers in other crates, which pass the handle by value"
)]
pub fn directory_files_segment(i: DynObj) -> Option<Rc<dyn HitDirectoryFilesSegment>> {
    com::RoleLookup::role::<dyn HitDirectoryFilesSegment>(&i)
}

thread_local! {
    /// The factory CLSID 0xA079CE1B gets (the application's
    /// DBSegmentDirectoryFiles); `None`: [`DirectoryDbSegment`].
    static DIRECTORY_FILES_CLASS: Cell<Option<com::ClassFactory>> = const { Cell::new(None) };
}

/// Installs the factory [`register_persist_stand_ins`] registers under
/// CLSID 0xA079CE1B (`Persist`'s director's `AddCls` in the game).
pub fn set_directory_files_class(f: Option<com::ClassFactory>) {
    DIRECTORY_FILES_CLASS.with(|c| c.set(f));
}

/// Stand-in for the directory-based DB segment class, used when the application has not installed its own
/// implementation ([`set_directory_files_class`]). It covers only what the INI loader uses: the type-to-extension
/// map, the ID position and text-as-key flags, and `init(id, directory, create)`, which sets the segment id and
/// path, then opens the segment read-write, shutting it down on failure.
/// Opening a writable segment whose directory flag is set fails unless the directory exists. The INI names
/// developer directories (`Sound/HitLists/`, `Sound/TLO/`) that are absent from the install, so init fails there.
/// Unlike the original game, there is no registry or language manager in the sound crate, so registry
/// categories are not enumerated, "%Language%" becomes the getter's "English" default, and opening an existing
/// directory indexes nothing (returns true). Records are served by the application's implementation.
pub struct DirectoryDbSegment {
    extensions: RefCell<BTreeMap<u32, Vec<String>>>,
    allow_text_as_key: Cell<bool>,
    allowed_positions: Cell<(bool, bool)>,
    /// Whether the segment has been initialized.
    initialized: Cell<bool>,
    /// When set, a writable Open requires the directory to exist.
    require_dir_on_write: Cell<bool>,
    /// Open mode: bit 0 is read, bit 1 is write.
    mode: Cell<u8>,
    /// Stored with its trailing '/'.
    path: RefCell<String>,
    /// Group assigned by default.
    default_group: Cell<u32>,
    /// Identifier of the segment.
    segment_id: Cell<u32>,
}

impl DirectoryDbSegment {
    pub fn new() -> Rc<Self> {
        Rc::new(DirectoryDbSegment {
            extensions: RefCell::new(BTreeMap::new()),
            allow_text_as_key: Cell::new(false),
            // Initially only the start position is allowed for IDs.
            allowed_positions: Cell::new((true, false)),
            initialized: Cell::new(false),
            require_dir_on_write: Cell::new(false),
            mode: Cell::new(0),
            path: RefCell::new(String::new()),
            default_group: Cell::new(0),
            segment_id: Cell::new(0),
        })
    }
    pub fn allowed_id_positions(&self) -> (bool, bool) {
        self.allowed_positions.get()
    }
    pub fn allow_text_as_key(&self) -> bool {
        self.allow_text_as_key.get()
    }
    pub fn extensions(&self) -> BTreeMap<u32, Vec<String>> {
        self.extensions.borrow().clone()
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }
    /// `mode` & 3 != 0.
    pub fn is_open(&self) -> bool {
        self.mode.get() & 3 != 0
    }
    /// Returns the stored path.
    pub fn get_path(&self) -> String {
        self.path.borrow().clone()
    }
    /// Returns the segment id.
    pub fn get_segment_id(&self) -> u32 {
        self.segment_id.get()
    }
    pub fn default_group(&self) -> u32 {
        self.default_group.get()
    }

    /// Stores the segment id. The secondary id is also set when it is still zero. Always returns true.
    pub fn set_segment_id(&self, id: u32) -> bool {
        self.segment_id.set(id);
        if self.default_group.get() == 0 {
            self.default_group.set(id);
        }
        true
    }

    /// Refused (returns false) while open. Otherwise stores the path with separators converted to the platform's, and appends a '/' unless it already ends with a separator ('/', and '\' on Windows); an empty path gets one too. Returns true.
    pub fn set_path(&self, p: &str) -> bool {
        if self.is_open() {
            return false;
        }
        let mut s = adjust_path_separators(p);
        if !framework::file::ends_with_path_separator(&s) {
            s.push('/');
        }
        *self.path.borrow_mut() = s;
        true
    }

    /// If already open, returns true. Fails (stays closed, returns false) if not initialized, if no path is set, or if neither mode is requested. The mode is read, plus write when writing. When the directory flag is set and writing, the directory must exist, otherwise it stays closed and returns false. Then the key list is built (see the type's divergences).
    pub fn open(&self, read: bool, write: bool) -> bool {
        if self.is_open() {
            return true;
        }
        if self.initialized.get() && (read || write) && !self.path.borrow().is_empty() {
            self.mode.set(u8::from(read));
            if write {
                self.mode.set(u8::from(read) | 2);
                if self.require_dir_on_write.get()
                    && !framework::directory::DirectoryListing::does_directory_exist(&self.path.borrow())
                {
                    self.mode.set(0);
                    return false;
                }
            }
            return true;
        }
        self.mode.set(0);
        false
    }

    /// If not initialized, returns true. Otherwise closes the segment if open (emptying the extension map), clears the path, resets the default group to 0, restores ID positions to start only, empties the extension map, and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        if self.is_open() {
            self.mode.set(0);
            self.extensions.borrow_mut().clear();
        }
        self.path.borrow_mut().clear();
        self.default_group.set(0);
        self.allowed_positions.set((true, false));
        self.extensions.borrow_mut().clear();
        true
    }

    /// Fails if already initialized. Otherwise sets the two flags, sets the segment id, and stores the path as given, replacing the `%DataDirectory%` tag with the file system's directory and "%Language%" within it. `set_path` and `open(true, true)` must both succeed, otherwise it shuts down and returns false. The create flag is not read.
    pub fn init_with_path(&self, id: u32, path: &str, _create: bool) -> bool {
        if self.initialized.get() {
            return false;
        }
        self.initialized.set(true);
        self.require_dir_on_write.set(true);
        self.set_segment_id(id);
        *self.path.borrow_mut() = path.to_string();
        let mut s = path.to_string();
        if let Some(i) = s.find(DATA_DIRECTORY_TAG) {
            let data = crate::rzutil::ddir();
            s = format!("{}{}{}", &s[..i], data, &s[i + DATA_DIRECTORY_TAG.len()..]);
        }
        const LANGUAGE_TAG: &str = "%Language%";
        if let Some(i) = s.find(LANGUAGE_TAG) {
            s = format!("{}{}{}", &s[..i], "English", &s[i + LANGUAGE_TAG.len()..]);
        }
        if self.set_path(&s) && self.open(true, true) {
            true
        } else {
            self.shutdown();
            false
        }
    }
}

impl HitDirectoryFilesSegment for DirectoryDbSegment {
    fn as_unknown(self: Rc<Self>) -> Rc<dyn Object> {
        self
    }
    fn set_allowed_id_positions(&self, a: bool, b: bool) {
        self.allowed_positions.set((a, b));
    }
    fn set_allow_text_as_key(&self, b: bool) {
        self.allow_text_as_key.set(b);
    }
    fn add_extension_association(&self, t: u32, ext: &str) -> bool {
        self.extensions.borrow_mut().entry(t).or_default().push(ext.to_string());
        true
    }
    fn init(&self, id: u32, path: &str, create: bool) -> bool {
        self.init_with_path(id, path, create)
    }
}

impl Object for DirectoryDbSegment {
    // 1 answers the segment face too (PersistDBSegment is its first base).
    framework::interfaces! { DirectoryDbSegment {
        dyn HitDirectoryFilesSegment,
        id super::IID_IGZPERSISTDBSEGMENT_2 => |s| directory_files_iface(s.clone()),
        id ids::IID_IGZUNKNOWN => |s| directory_files_iface(s.clone()),
    } }
}

/// Stand-in for the packed DBPF segment of a [`PackedDbSegments`] entry.
pub struct PackedDbSegment {
    pub path: String,
}

impl PackedDbSegment {
    pub fn new(path: &str) -> Rc<Self> {
        Rc::new(PackedDbSegment { path: path.to_string() })
    }
}

/// Class id of the packed-file DB segment class this type stands in for.
pub const CLSID_GZDBSEGMENTPACKEDFILE: u32 = 0x086d_4a89;

/// A DB segment the hit manager keeps, by its class.
#[derive(Clone)]
pub enum DbSegment {
    /// The directory-files segment of a `DBSegments` entry.
    DirectoryFiles(Rc<dyn HitDirectoryFilesSegment>),
    /// The packed-file segment of a `PackedDbSegments` entry.
    Packed(Rc<PackedDbSegment>),
}

impl DbSegment {
    /// The directory-files segment; `None` for a packed-file segment.
    pub fn directory_files(&self) -> Option<Rc<dyn HitDirectoryFilesSegment>> {
        match self {
            DbSegment::DirectoryFiles(s) => Some(s.clone()),
            DbSegment::Packed(_) => None,
        }
    }
}

/// Registers CLSID 0xA079CE1B (`Persist`'s director's `AddCls` in the game):
/// the factory [`set_directory_files_class`] installed, else the
/// [`DirectoryDbSegment`] stand-in.
pub fn register_persist_stand_ins() {
    match DIRECTORY_FILES_CLASS.with(std::cell::Cell::get) {
        Some(f) => com::register_class(CLSID_GZDBSEGMENTDIRECTORYFILES, f),
        None => {
            com::register_class(CLSID_GZDBSEGMENTDIRECTORYFILES, || DirectoryDbSegment::new() as Rc<dyn Object>);
        }
    }
}

#[cfg(test)]
mod tests;
