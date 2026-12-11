//! The list of regions under the regions directory, and which one is active.
//! Init loads one [`Region`] per subdirectory that holds a region.ini, sorted by name, and initialises each.
//! Provides the directory, region count, active index and active region lookups, and setting the active region.
//! Not implemented here: reading simulator tunable values, copying new user regions, and reading the region setting from preferences; the active index starts at 0.
//! The COM object itself is [`NationImpl`] at the end of this file; this `Nation` is the region screen's read path.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::region::Region;

pub struct Nation {
    pub directory: RefCell<String>,
    pub regions: RefCell<Vec<(String, Rc<Region>)>>,
    pub active: Cell<i32>,
}

impl Nation {
    /// Created once during application start-up.
    pub fn new() -> Rc<Nation> {
        Rc::new(Nation {
            directory: RefCell::new(String::new()),
            regions: RefCell::new(Vec::new()),
            active: Cell::new(-1),
        })
    }

    /// Loads the regions found in the app's regions directory (`SL::spSC4->GetRegionsDirectory()`).
    pub fn init(&self) -> bool {
        match crate::app_statics::regions_directory() {
            Some(dir) => self.init_with_directory(&dir),
            None => false,
        }
    }

    /// Init with the regions directory given (the port's testable core).
    pub fn init_with_directory(&self, dir: &str) -> bool {
        *self.directory.borrow_mut() = dir.to_string();
        self.load_regions()
    }

    /// `LoadRegions` (:577).
    pub fn load_regions(&self) -> bool {
        let dir = self.directory.borrow().clone();
        let Ok(it) = std::fs::read_dir(&dir) else { return false };
        let mut dirs: Vec<std::path::PathBuf> = it
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join("region.ini").is_file())
            .collect();
        dirs.sort();
        let mut regions = Vec::new();
        for d in dirs {
            let r = Region::new();
            if let Some(s) = d.to_str()
                && r.init(s)
            {
                let name = d.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
                regions.push((name, r));
            }
        }
        let n = regions.len();
        *self.regions.borrow_mut() = regions;
        self.active.set(if n > 0 { 0 } else { -1 });
        true
    }

    pub fn get_region_directory(&self) -> String {
        self.directory.borrow().clone()
    }
    pub fn get_region_count(&self) -> i32 {
        self.regions.borrow().len().trunc::<i32>()
    }
    pub fn get_active_region_index(&self) -> i32 {
        self.active.get()
    }
    pub fn set_active_region(&self, i: i32) -> bool {
        if i >= 0 && i < self.get_region_count() {
            self.active.set(i);
            true
        } else {
            false
        }
    }
    pub fn get_region(&self, i: i32) -> Option<Rc<Region>> {
        self.regions.borrow().get(usize::try_from(i).ok()?).map(|(_, r)| r.clone())
    }
    /// The directory names, in index order.
    pub fn region_names(&self) -> Vec<String> {
        self.regions.borrow().iter().map(|(n, _)| n.clone()).collect()
    }
    /// Returns the currently active region, if any.
    pub fn get_active_region(&self) -> Option<Rc<Region>> {
        self.get_region(self.active.get())
    }
}

// ---------------------------------------------------------------------------------------------
// NationImpl as the original lays it out (sheet R-O0-06). The `Nation` above stays as the read
// path of the region screen (ui/region_screen.rs downcasts to it); this is the COM object.
// ---------------------------------------------------------------------------------------------

use framework::cast::*;
pub use nation::*;

/// Empties a list filled by `get_all_cities`, which holds a counted reference on each city.
pub fn release_city_list(cities: &mut Vec<Rc<dyn av_iface::RegionalCityInterface>>) {
    for city in cities.drain(..) {
        framework::refcount::release(&*city);
    }
}

mod nation {
    use av_api::prelude::RoleLookup;
    use av_iface::msg::{self, MessageId};
    use av_iface::prelude::ctx;
    use framework::cast::*;

    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::{Rc, Weak};

    use av_iface::*;
    use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

    use super::release_city_list;
    use crate::region::region::RegionImpl;

    /// The class identifier for this nation object.
    pub const CLSID_NATION: u32 = 0xc9dc_0477;
    /// Interface ID of the secondary message-target interface, returned by the interface lookup.
    pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
    /// The three messages registered on init and removed on shutdown; `do_message` acts only on the last.
    pub const MSG_NATION_A: u32 = <msg::CityPostInit as MessageId>::ID;
    pub const MSG_NATION_B: u32 = <msg::CityPreShutdown as MessageId>::ID;
    pub const MSG_RESET_TUTORIAL_CITIES: u32 = <msg::GamePrefsExit as MessageId>::ID;
    /// Property keys for the simulator tunables: the exemplar ID, interface ID, demand-type list, per-demand-type curve properties (base key plus index) and the float vector.
    pub const TUNABLES_KEY: PersistResourceKey =
        PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0x4a1f_6115 };
    pub const IID_ISC_RES_EXEMPLAR_NATION: u32 = 0xa521_60f5;
    pub const PROP_DEMAND_TYPES: u32 = 0x4a1f_629f;
    pub const PROP_CURVE_BASE: u32 = 0x4a1f_62a0;
    pub const PROP_DIFFICULTY_MODIFIERS: u32 = 0x4a1f_6300;
    /// Name of the download folder under the regions directory; `load_regions` skips it.
    pub const K_REGION_DOWNLOAD_DIR_NAME: &str = "Downloads";

    thread_local! {
        /// Whether the static setup has run.
        static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    }

    /// msRegionDirectory (the port's seam for tests: what `StaticInit` fills from spSC4).
    pub fn region_directory() -> String {
        crate::thread_state::THREAD_STATE.with(|tls| tls.region_directory.borrow().clone())
    }
    pub fn set_region_directory(s: &str) {
        crate::thread_state::THREAD_STATE.with(|tls| *tls.region_directory.borrow_mut() = s.to_string());
    }

    /// `SL::spMS2` as a MessageServer2Interface (as `view_input_control_city_situations.rs`).
    fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
        ctx().try_ms2()
    }

    /// Case-insensitive ASCII comparison of two strings.
    fn is_equal_nocase(a: &str, b: &str) -> bool {
        a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| x.eq_ignore_ascii_case(&y))
    }

    /// Lowercases a copy of the string.
    fn lower(s: &str) -> String {
        s.to_ascii_lowercase()
    }

    /// Recursively lists every file under `dir` into `out`.
    /// Files directly in the directory come first, then each subdirectory is descended into, in the order the filesystem returns entries.
    /// Each path is the directory (with a trailing '/' added if missing) followed by the entry name. No filter is applied.
    /// Only the recursive form is needed here, so the flag is always true.
    fn read_files_recursive(dir: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            let Some(s) = p.to_str() else { continue };
            if p.is_dir() {
                subdirs.push(format!("{s}/"));
            } else {
                out.push(s.to_string());
            }
        }
        for d in subdirs {
            read_files_recursive(&d, out);
        }
    }

    /// Copies a file to the destination, then restricts the copy to mode 0600 (owner read/write only).
    fn copy_file_and_set_attribute(src: &str, dst: &str) {
        let _ = std::fs::copy(src, dst);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o600));
        }
    }

    /// Copies every file under `src`, recursively, into `dst`, keeping each path relative to `src`.
    /// Creates the target's parent directory first if it is missing.
    pub fn copy_region_files(dst: &str, src: &str) {
        let mut files = Vec::new();
        read_files_recursive(src, &mut files);
        let n = src.len();
        for f in files {
            let rel = f.get(n..).unwrap_or("");
            let target = format!("{dst}{rel}");
            if let Some((d, _)) = framework::directory::DirectoryListing::split_directory_path(&target)
                && !framework::directory::DirectoryListing::does_directory_exist(&d)
            {
                framework::directory::DirectoryListing::create_directory(&d);
            }
            copy_file_and_set_attribute(&f, &target);
        }
    }

    /// Returns the language subdirectory name from the language manager, which `copy_new_user_regions` appends.
    /// Returns None when no language manager is available. For an unknown language the name is empty.
    fn lm_language_directory() -> Option<String> {
        let lm = av_iface::prelude::ctx().try_language_manager()?;
        let name = lm.borrow().get_language_directory_name(0).unwrap_or("").to_string();
        Some(name)
    }

    /// ID of the region screen.
    pub const REGION_SCREEN_ID: u32 = 0xea65_9793;
    /// The type and group of the record saved for each tutorial city by `reset_tutorial_cities`; the instance is the tutorial GUID.
    pub const TUTORIAL_CITY_TYPE: u32 = 0x6a5b_7bf5;
    pub const TUTORIAL_CITY_GROUP: u32 = 0x6a5b_7b57;

    /// Removes a directory and everything under it. A missing directory is a no-op.
    /// Unlike the framework's non-recursive removal, this removes the contents too.
    pub(crate) fn remove_directory_recursive(path: &str) {
        let _ = std::fs::remove_dir_all(path);
    }

    /// Marks a tutorial as active or inactive in the registry; the result is ignored.
    fn tutorial_registry_set_active(registry: &AppTutorialRegistry, guid: i32, on: bool) {
        registry.set_active(guid, on);
    }

    /// Date used for the economy modifier, set to the simulation start (1 January 2000).
    /// Year and month are derived from the Julian day.
    struct NationDate {
        jday: Cell<u32>,
    }

    // SharedDate's Object is never asked here (no interface lookup, count of a stack value): the
    // trait defaults.
    impl Object for NationDate {}

    impl DateInterface for NationDate {
        fn set(&self, _index: u32, _count: u32) -> u32 {
            unreachable!()
        }
        fn set_2(&self, month: u32, day: u32, year: u32) {
            self.jday.set(framework::date::JulianDate::to_jday(month, day, year));
        }
        fn set_3(&self, _time: &Time) -> u32 {
            unreachable!()
        }
        fn set_4(&self, day_number: u32) {
            self.jday.set(day_number);
        }
        fn set_5(&self, _month_name: &str, _day: u32, _year: u32) {
            unreachable!()
        }
        fn copy(&self, _other: &dyn DateInterface) -> &dyn DateInterface {
            unreachable!()
        }
        fn clone(&self) -> Rc<dyn DateInterface> {
            unreachable!()
        }
        fn between(&self, _start: &dyn DateInterface, _end: &dyn DateInterface) -> u32 {
            unreachable!()
        }
        fn compare_to(&self, _other: &dyn DateInterface) -> u32 {
            unreachable!()
        }
        fn week_day(&self) -> u32 {
            unreachable!()
        }
        fn year(&self) -> u32 {
            framework::date::JulianDate::from_jday(self.jday.get()).year()
        }
        fn day_of_year(&self) -> u32 {
            unreachable!()
        }
        fn day_of_month(&self) -> u32 {
            unreachable!()
        }
        fn first_day_of_month(&self) -> u32 {
            unreachable!()
        }
        fn first_day_of_month_2(&self, _month: u32) -> u32 {
            unreachable!()
        }
        fn hash(&self) -> u32 {
            unreachable!()
        }
        fn is_valid(&self) -> bool {
            unreachable!()
        }
        fn leap(&self) -> u32 {
            unreachable!()
        }
        fn max_date(&self, _first: &dyn DateInterface, _second: &dyn DateInterface) -> u64 {
            unreachable!()
        }
        fn min_date(&self, _first: &dyn DateInterface, _second: &dyn DateInterface) -> u64 {
            unreachable!()
        }
        fn month(&self) -> u32 {
            framework::date::JulianDate::from_jday(self.jday.get()).month()
        }
        fn previous(&self, _week: u32, _date: &dyn DateInterface) -> u64 {
            unreachable!()
        }
        fn year_last_two_digits(&self) -> u32 {
            unreachable!()
        }
        fn day_number(&self) -> u32 {
            self.jday.get()
        }
        fn lt(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn le(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn gt(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn ge(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn eq(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn ne(&self, _other: &dyn DateInterface) -> bool {
            unreachable!()
        }
        fn sub_date(&self, _other: &dyn DateInterface) -> u32 {
            unreachable!()
        }
        fn add_date(&self, _other: &dyn DateInterface) -> u32 {
            unreachable!()
        }
        fn sub_days(&self, _days: i32) -> u32 {
            unreachable!()
        }
        fn add_days(&self, _days: i32) -> u32 {
            unreachable!()
        }
        fn inc(&self) -> &dyn DateInterface {
            unreachable!()
        }
        fn dec(&self) -> &dyn DateInterface {
            unreachable!()
        }
        fn add_assign_days(&self, _days: i32) -> &dyn DateInterface {
            unreachable!()
        }
        fn sub_assign_days(&self, _days: i32) -> &dyn DateInterface {
            unreachable!()
        }
        fn date_string(&self, _out_string: &mut EngineString, _format: u32) {
            unreachable!()
        }
        fn day_within_month(&self, _month: u32, _day: u32, _year: u32) -> u32 {
            unreachable!()
        }
        fn days_in_year(&self, _year: u32) -> u32 {
            unreachable!()
        }
        fn jday(&self, _month: u32, _day: u32, _year: u32) -> u32 {
            unreachable!()
        }
        fn leap_year(&self, _year: u32) -> bool {
            unreachable!()
        }
    }

    /// Evaluates a response curve at `x` using its stored points, since the interface curve lacks this method.
    fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
        let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
            c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
        let mut lc = ::av_lib::response_curve::ResponseCurve::new();
        lc.set_data(&pts);
        lc.get_output_value(x)
    }

    /// Reads a float-list property from the holder into `out`. Returns true when the property exists; otherwise `out` is left untouched.
    fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
        let Some(p) = h.get_property(id) else { return false };
        let var = p.get_property_value();
        let n = var.get_count() as usize;
        out.clear();
        out.extend_from_slice(&var.float32_values());
        out.resize(n, 0.0);
        true
    }

    /// The nation object, exposed through COM interfaces.
    pub struct NationImpl {
        /// Self handle: `target` (the message-target subobject that Init and Shutdown hand to MS2)
        /// runs from `&self` interface methods the game calls through `&dyn`; no `Rc` reaches them.
        me: Weak<NationImpl>,
        /// Set once Init has run; Shutdown clears it.
        pub initialized: Cell<bool>,
        /// The COM reference count.
        pub ref_count: framework::refcount::RefCount,
        /// A list of region handles, each reference-counted.
        pub regions: RefCell<Vec<Option<Rc<dyn RegionInterface>>>>,
        pub active_region_index: Cell<i32>,
        /// A map from demand type to response curve.
        pub economy_curves: RefCell<BTreeMap<u32, Box<ResponseCurve>>>,
        /// A list of floats, indexed by the city's difficulty level.
        pub difficulty_modifiers: RefCell<Vec<f32>>,
    }

    impl NationImpl {
        /// The messages the nation listens to, in subscription order.
        const SUBSCRIPTIONS: msg::Subscriptions =
            msg::subscriptions![msg::CityPostInit, msg::CityPreShutdown, msg::GamePrefsExit];

        /// Creates a nation with the flag cleared, no regions, active index 0, and empty maps and lists.
        pub fn new() -> Rc<NationImpl> {
            Rc::new_cyclic(|me| NationImpl {
                me: me.clone(),
                initialized: Cell::new(false),
                ref_count: framework::refcount::RefCount::new(0),
                regions: RefCell::new(Vec::new()),
                active_region_index: Cell::new(0),
                economy_curves: RefCell::new(BTreeMap::new()),
                difficulty_modifiers: RefCell::new(Vec::new()),
            })
        }

        /// The message-target subobject that Init and Shutdown hand to MS2.
        fn target(&self) -> Option<TargetRef> {
            Some(self.me.upgrade()? as TargetRef)
        }

        fn region_at(&self, i: usize) -> Rc<dyn RegionInterface> {
            self.regions.borrow()[i].clone().expect("null cISC4Region in cSC4Nation+0x20")
        }

        /// Runs once: takes the regions directory from the app, creating it if missing, and sets the downloads directory inside it (with a trailing '/'), creating it if missing. Returns true.
        pub fn static_init() -> bool {
            if STATIC_INITIALIZED.with(|c| c.replace(true)) {
                return true;
            }
            let Some(app) = ctx().try_sc4() else { return true };
            let mut s = EngineString::new();
            app.get_regions_directory(&mut s);
            let dir = s.as_str().to_string();
            set_region_directory(&dir);
            if !framework::directory::DirectoryListing::does_directory_exist(&dir) {
                framework::directory::DirectoryListing::create_directory(&dir);
            }
            let dl = format!("{dir}{K_REGION_DOWNLOAD_DIR_NAME}/");
            crate::thread_state::THREAD_STATE.with(|tls| *tls.region_download_directory.borrow_mut() = dl.clone());
            if !framework::directory::DirectoryListing::does_directory_exist(&dl) {
                framework::directory::DirectoryListing::create_directory(&dl);
            }
            true
        }

        /// Reads the simulator tunables: the float list is resized to three zeros, the exemplar is loaded from the resource manager, and for each demand type its curve is set (created if absent) from the indexed property.
        /// The float list is re-read on every pass. Returns 0 in both the success and failure cases.
        pub fn read_simulator_tunable_values(&self) -> u64 {
            self.difficulty_modifiers.borrow_mut().resize(3, 0.0);
            let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return 0 };
            let Some(res) = rm.get_resource(&TUNABLES_KEY, IID_ISC_RES_EXEMPLAR_NATION) else { return 0 };
            let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return 0 };
            let Some(holder) = ex.as_isc_property_holder() else { return 0 };
            self.apply_tunables(&*holder);
            0
        }

        /// Loops over the demand types, reading each one's property values from the holder.
        pub fn apply_tunables(&self, holder: &dyn PropertyHolderInterface) {
            let Some(p) = holder.get_property(PROP_DEMAND_TYPES) else { return };
            let var = p.get_property_value();
            let data = var.uint32_values();
            let n = var.get_count().cast_signed();
            for i in 0..n.max(0) {
                let k = data[i.wrap::<usize>()];
                self.economy_curves.borrow_mut().entry(k).or_insert_with(|| Box::new(ResponseCurve::new()));
                if let Some(cp) = holder.get_property(PROP_CURVE_BASE.wrapping_add(i.cast_unsigned())) {
                    let mut m = self.economy_curves.borrow_mut();
                    m.get_mut(&k).expect("just inserted").set_response_curve_data_from_property(Some(&*cp));
                }
                prop_f32s(holder, PROP_DIFFICULTY_MODIFIERS, &mut self.difficulty_modifiers.borrow_mut());
            }
        }

        /// Creates one region for each subdirectory of the regions directory except Downloads (matched case-insensitively), sets its name and directory name, and loads its config.
        /// Returns true when at least one region was added.
        pub fn load_regions(&self) -> bool {
            let dir = framework::directory::DirectoryListing::new(&region_directory(), true, false, false);
            let mut added = 0u32;
            for e in dir.entries() {
                if e.kind != framework::directory::EntryKind::Directory {
                    continue;
                }
                if is_equal_nocase(&e.name, K_REGION_DOWNLOAD_DIR_NAME) {
                    continue;
                }
                let r: Rc<dyn RegionInterface> = RegionImpl::new();
                self.regions.borrow_mut().push(Some(r.clone()));
                let name = EngineString::from_str(&e.name);
                r.set_name(&name);
                r.set_directory_name(&name);
                r.load_config();
                added += 1;
            }
            added != 0
        }

        /// Returns false if the regions directory is empty or missing.
        /// Otherwise copies region files from the data directory's Regions folder and, when a language manager is available, from its language subfolder's Regions folder, then returns the result of `load_regions`.
        pub fn copy_new_user_regions(&self) -> bool {
            let dir = region_directory();
            if dir.is_empty() || !framework::directory::DirectoryListing::does_directory_exist(&dir) {
                return false;
            }
            let mut s = EngineString::new();
            ::av_lib::sl_accessor::data_directory(&mut s);
            let base = s.as_str().to_string();
            copy_region_files(&dir, &format!("{base}Regions/"));
            if let Some(lang) = lm_language_directory() {
                copy_region_files(&dir, &format!("{base}{lang}/Regions/"));
            }
            self.load_regions()
        }

        /// Chooses the active region when the preferences name none. The first index is the default active one.
        /// Each region is initialised and, if it has a city with a tutorial GUID other than -1, is queued; then it is shut down.
        /// The first queued region whose lowercased directory name equals `tutorial` becomes active.
        fn choose_active_without_preferences(&self, count: i32, tutorial: &str) {
            let mut queue: std::collections::VecDeque<i32> = std::collections::VecDeque::new();
            for i in 0..count {
                if self.active_region_index.get() < 0 {
                    self.active_region_index.set(i);
                }
                let r = self.region_at(i.wrap::<usize>());
                if r.init() {
                    let mut cities = Vec::new();
                    r.get_all_cities(&mut cities);
                    for c in &cities {
                        if c.get_tutorial_guid() != -1 {
                            queue.push_back(i);
                            break;
                        }
                    }
                    release_city_list(&mut cities);
                    r.shutdown();
                }
            }
            while let Some(i) = queue.pop_front() {
                let name = lower(self.region_at(i.wrap::<usize>()).get_directory_name().as_str());
                if name == tutorial {
                    self.active_region_index.set(i);
                    break;
                }
            }
        }

        /// Operates on the 64-byte region setting read from the preferences.
        /// Returns the index of the region whose name matches the setting, or `None` when no region does.
        pub fn index_of_region_named(&self, raw: &[u8]) -> Option<i32> {
            let pref = match raw.iter().position(|&b| b == 0) {
                Some(n) => &raw[..n],
                None => raw,
            };
            let count = NationInterface::get_region_count(self).trunc::<i32>();
            for i in 0..count {
                let r = NationInterface::get_region(self, i.cast_unsigned())
                    .expect("null region (the original calls through it)");
                let name = r.get_name();
                let b = name.as_str().as_bytes();
                let head = &b[..b.len().min(64)];
                if head == pref {
                    return Some(i);
                }
            }
            None
        }

        /// Rebuilds the tutorial cities' regions from the tutorial registry. Does nothing if the app is unavailable or a city is open.
        /// Region directory names are taken from the registry in order, except that the first one matching the current expansion pack's default tutorial region is moved to the end.
        /// The region screen (ID 0xea659793) is closed first and reopened at the end if it was open.
        /// For each name, the first region whose directory name matches (case-insensitively) is looked at:
        /// - No match: the directory is removed recursively and a region is added with that name.
        /// - Match, but its directory is missing or lacks a `*.sc4` file or `region.ini`: the region is deleted and a new one added.
        /// - The new region is fetched by index; if it is null, return at once without reopening the region screen. Every file under the data directory's Regions folder for that name is copied recursively into the region's directory.
        ///   Then the region is made active. For each tutorial item of the region, in order, a record (type 0x6a5b7bf5, group 0x6a5b7b57, the item's GUID) is saved as `Tutorial-City-<GUID as 8 hex digits>.sc4` in the region directory and read back.
        ///   On success the city's save path is set, it is moved into the region at its position, shut down and released, and the tutorial is set active; on any failure it is set inactive.
        fn reset_tutorial_cities_impl(&self) {
            let Some(app) = ctx().try_sc4() else { return };
            if ctx().try_city().is_some() {
                return;
            }
            let registry = app.get_tutorial_registry();
            // The windowed the game app object.
            let win = crate::app_statics::win_app();
            let region_screen = win
                .as_ref()
                .and_then(|_| crate::app_statics::win_app_current_screen())
                .is_some_and(|s| s.get_id() == REGION_SCREEN_ID);
            let mut v = Vec::new();
            registry.get_region_dir_names(&mut v);
            let mut names: std::collections::VecDeque<String> = v.iter().map(|s| s.as_str().to_string()).collect();
            let fm = app.get_feature_manager().expect("GetFeatureManager (the original calls through it)");
            let default = registry.get_tutorial_region_default_dir_name(fm.get_current_expansion_pack());
            if let Some(p) = names.iter().position(|n| n.as_bytes() == default.as_str().as_bytes()) {
                let s = names.remove(p).expect("position");
                names.push_back(s);
            }
            if region_screen {
                win.as_ref().expect("region screen").destroy_current_screen();
            }
            while let Some(name) = names.pop_front() {
                let mut found: Option<(u32, Rc<dyn RegionInterface>)> = None;
                let mut i: u32 = 0;
                while i < NationInterface::get_region_count(self).trunc::<u32>() {
                    if let Some(r) = NationInterface::get_region(self, i)
                        && lower(r.get_directory_name().as_str()) == name
                    {
                        found = Some((i, r));
                        break;
                    }
                    i += 1;
                }
                let base = NationInterface::get_region_directory(self).as_str().to_string();
                let kept = match found {
                    None => {
                        remove_directory_recursive(&format!("{base}{name}/"));
                        None
                    }
                    Some((i, r)) => {
                        let dir = format!("{base}{}/", r.get_directory_name().as_str());
                        let ok = framework::directory::DirectoryListing::does_directory_exist(&dir)
                            && framework::directory::DirectoryListing::does_any_entry_exist_that_matches_pattern(
                                &format!("{dir}*.sc4"),
                            )
                            && framework::directory::DirectoryListing::does_any_entry_exist_that_matches_pattern(
                                &format!("{dir}region.ini"),
                            );
                        if ok {
                            Some((i, r))
                        } else {
                            NationInterface::delete_region(self, i);
                            None
                        }
                    }
                };
                let (index, region, copy) = if let Some((i, r)) = kept {
                    (i, r, false)
                } else {
                    let i = NationInterface::add_new_region(self, &EngineString::from_str(&name)).cast_unsigned();
                    match NationInterface::get_region(self, i) {
                        Some(r) => (i, r, true),
                        None => return,
                    }
                };
                let dst = format!(
                    "{}{}/",
                    NationInterface::get_region_directory(self).as_str(),
                    region.get_directory_name().as_str()
                );
                if copy {
                    let mut d = EngineString::new();
                    ::av_lib::sl_accessor::data_directory(&mut d);
                    let src = format!("{}Regions/{name}/", d.as_str());
                    let mut files = Vec::new();
                    read_files_recursive(&src, &mut files);
                    for f in files {
                        let rel =
                            f.get(src.len()..).expect("basic_string(str, pos): pos past the end (the original throws)");
                        copy_file_and_set_attribute(&f, &format!("{dst}{rel}"));
                    }
                }
                NationInterface::set_active_region(self, index);
                let mut items = Vec::new();
                registry.get_items(&mut items, Some(&*region));
                let prefix = format!("{dst}Tutorial-City");
                for item in &items {
                    let guid = item.id;
                    let key = PersistResourceKey {
                        type_id: TUTORIAL_CITY_TYPE,
                        group_id: TUTORIAL_CITY_GROUP,
                        instance_id: guid.cast_unsigned(),
                    };
                    let path = EngineString::from_str(&format!("{prefix}-{:08x}.sc4", guid.cast_unsigned()));
                    let mut ok = false;
                    if ::av_lib::load_save_help_extra::read_binary_record_by_key(&key, &path) != u32::MAX
                        && let Some(city) = ::av_lib::load_save_help_extra::read_regional_city_path(&path)
                    {
                        city.set_city_save_file_path(&path);
                        let (mut x, mut z) = (0, 0);
                        city.get_position(&mut x, &mut z);
                        region.move_city(Some(&region), Some(&city), x, z);
                        city.shutdown();
                        // Releases the city read back from the saved record.
                        framework::refcount::release(&*city); // Releases the city.
                        ok = true;
                    }
                    tutorial_registry_set_active(&registry, guid, ok);
                }
            }
            if region_screen {
                win.as_ref().expect("region screen").create_region_screen();
            }
        }
    }

    impl MessageTarget2Interface for NationImpl {
        /// Entry point for messages sent through this type; handled the same way as the interface's `do_message`.
        fn do_message(&self, msg: &MessageRef) -> bool {
            // Same logic as the interface's `do_message`; this receives a message type that differs from the framework's message type used by the interface.
            msg::match_msg!(msg {
                msg::GamePrefsExit(_) => NationInterface::reset_tutorial_cities(self),
                _ => {}
            });
            true
        }
    }

    impl Object for NationImpl {
        // Answers the interface lookup for the message-target ID (returning the message-target subobject),
        // for ID 1 and 0x89d2c366 (returning this).
        // AddRef increments the count. Release decrements it while the count is 2 or more; at 1 it shuts
        // down, freeing the vectors and map nodes but dropping the curves. The Rc keeps the memory.
        framework::interfaces! { NationImpl [ref_count signed => |o| { NationInterface::shutdown(o); }] {
            dyn MessageTarget2Interface,
            dyn Object,
            dyn NationInterface,
        } }
    }

    impl NationInterface for NationImpl {
        /// Runs once. Performs static initialisation, reads the simulator tunable values and empties the region list.
        /// Loads the regions from disk. If that does not succeed, copies the new user regions instead, and failing that creates and adds a starter region.
        /// The active region index starts at -1. The tutorial directory name comes from the tutorial registry for the current expansion pack. The active region is taken from the preferences' region setting, or chosen without preferences.
        /// Initialises the active region and registers three message notifications.
        /// If the active region initialised, tutorial cities are reset only when no region's lowercased directory name matches the tutorial name and this is the first run after install. If initialisation failed or there is no active region, tutorial cities are always reset.
        /// Returns true.
        fn init(&self) -> bool {
            if self.initialized.get() {
                return true;
            }
            self.initialized.set(true);
            NationImpl::static_init();
            self.read_simulator_tunable_values();
            self.regions.borrow_mut().clear();
            if !self.load_regions() && !self.copy_new_user_regions() {
                let r: Rc<dyn RegionInterface> = RegionImpl::create_starter_region();
                self.regions.borrow_mut().push(Some(r));
            }
            let count = self.regions.borrow().len().trunc::<i32>();
            let app = ctx().sc4();
            let fm = ctx().feature_manager();
            let tutorial = app
                .get_tutorial_registry()
                .get_tutorial_region_default_dir_name(fm.get_current_expansion_pack())
                .as_str()
                .to_string();
            self.active_region_index.set(-1);
            let mut pref = 0i32;
            if NationInterface::get_index_of_current_region_setting_in_preferences(self, &mut pref) {
                self.active_region_index.set(pref);
            } else {
                self.choose_active_without_preferences(count, &tutorial);
            }
            let active = self.active_region_index.get();
            let failed = if active < 0 { true } else { !self.region_at(active.wrap::<usize>()).init() };
            if let (Some(ms2), Some(t)) = (ms2(), self.target()) {
                Self::SUBSCRIPTIONS.add(&*ms2, &t);
            }
            if failed {
                NationInterface::reset_tutorial_cities(self);
            } else {
                let n = self.regions.borrow().len();
                let mut missing = true;
                for i in 0..n {
                    let name = lower(self.region_at(i).get_directory_name().as_str());
                    missing = name != tutorial;
                    if !missing {
                        break;
                    }
                }
                if missing && app.is_run_first_time_after_install() {
                    NationInterface::reset_tutorial_cities(self);
                }
            }
            true
        }

        /// Runs once after Init. Removes the three message notifications and shuts down the active region.
        /// Releases the regions from the back of the list, deletes the curves and empties the curve map. Returns true.
        fn shutdown(&self) -> bool {
            if !self.initialized.get() {
                return true;
            }
            self.initialized.set(false);
            if let (Some(ms2), Some(t)) = (ms2(), self.target()) {
                Self::SUBSCRIPTIONS.remove(&*ms2, &t);
            }
            // With no active region (an empty regions folder) there is none to shut down.
            if let Some(region) = NationInterface::get_active_region(self) {
                region.shutdown();
            }
            {
                let mut v = self.regions.borrow_mut();
                while v.pop().is_some() {}
            }
            self.economy_curves.borrow_mut().clear();
            true
        }

        /// Returns the shared region directory name.
        fn get_region_directory(&self) -> EngineString {
            EngineString::from_str(&region_directory())
        }

        /// Returns the number of regions.
        fn get_region_count(&self) -> u64 {
            self.regions.borrow().len() as u64
        }

        /// Returns the active region index.
        fn get_active_region_index(&self) -> i32 {
            self.active_region_index.get()
        }

        /// Returns the active region, or None when the index is out of range (such as -1).
        fn get_active_region(&self) -> Option<Rc<dyn RegionInterface>> {
            let i = usize::try_from(self.active_region_index.get()).ok()?;
            self.regions.borrow().get(i).cloned().flatten()
        }

        /// Makes the region at the given index active. Does nothing if it is already active.
        /// Otherwise shuts down the previously active region, records the new index and initialises the new region.
        /// An out-of-range index panics.
        fn set_active_region(&self, index: u32) {
            if self.active_region_index.get() == index.cast_signed() {
                return;
            }
            let old = usize::try_from(self.active_region_index.get())
                .expect("active index -1 (the original reads regions[-1])");
            self.region_at(old).shutdown();
            self.active_region_index.set(index.cast_signed());
            self.region_at(index as usize).init();
        }

        /// Reads the region name stored in the preferences (a 64-byte field, read up to the first NUL).
        /// Sets the output to 0 by default, then to the index of the first region whose name matches in its first 64 characters. Returns true if a match was found.
        fn get_index_of_current_region_setting_in_preferences(&self, out_index: &mut i32) -> bool {
            let app = ctx().sc4();
            let prefs = app.get_preferences();
            let raw: Vec<u8> = match Some(&prefs) {
                Some(p) => p.bytes_mut()[0xebc..0xefc].to_vec(),
                None => panic!("GetPreferences is not the avenue SC4Preferences"),
            };
            let found = self.index_of_region_named(&raw);
            *out_index = found.unwrap_or(0);
            found.is_some()
        }

        /// Returns the region at the index, or None if it is out of range.
        fn get_region(&self, index: u32) -> Option<Rc<dyn RegionInterface>> {
            self.regions.borrow().get(index as usize).cloned().flatten()
        }

        /// Makes the region at the index active, then deletes it.
        /// If it is still active after deletion, activates the previous region when it was the last one, otherwise the next one.
        /// Removes its name from the directory, erases it from the list, and decrements the active index if it was above the deleted index.
        fn delete_region(&self, index: u32) {
            self.set_active_region(index);
            let r = self.region_at(index as usize);
            r.delete();
            if self.active_region_index.get() == index.cast_signed() {
                let last = self.regions.borrow().len().wrap::<i64>() - 1;
                let next =
                    if last == i64::from(index.cast_signed()) { index.wrapping_sub(1) } else { index.wrapping_add(1) };
                NationInterface::set_active_region(self, next);
            }
            let path = format!("{}{}", region_directory(), r.get_directory_name().as_str());
            // `RemoveDirectory(.., false)` as the original: the region's Delete above already
            // removed it recursively (RegionImpl::delete), so this one finds nothing.
            framework::directory::DirectoryListing::remove_directory(&path);
            self.regions.borrow_mut().remove(index as usize);
            if (self.active_region_index.get().cast_unsigned()) > index {
                self.active_region_index.set(self.active_region_index.get().wrapping_sub(1));
            }
        }

        /// Creates a new region with the given name, appends it, and returns its index (the last position).
        fn add_new_region(&self, name: &EngineString) -> i32 {
            let r: Rc<dyn RegionInterface> = RegionImpl::create_region(name);
            self.regions.borrow_mut().push(Some(r));
            self.regions.borrow().len().trunc::<i32>() - 1
        }

        /// Resets tutorial cities.
        fn reset_tutorial_cities(&self) {
            self.reset_tutorial_cities_impl();
        }

        /// Returns the shared region download directory name.
        fn get_region_download_directory(&self) -> EngineString {
            EngineString::from_str(
                &crate::thread_state::THREAD_STATE.with(|tls| tls.region_download_directory.borrow().clone()),
            )
        }

        /// Returns the economy modifier for a demand type.
        /// The base value is the number of months since the simulation start date, computed as (year difference × 12 + month difference) in 32 bits and converted to f32.
        /// Uses the curve for the demand type. If there is none, uses the type-0 curve when this is the map's first key; otherwise the map's end sentinel is reached, which is invalid and causes a panic.
        /// With a city, the modifier for the current difficulty level is added to the result.
        fn get_economy_modifier(&self, demand_type: DemandSimulator_DemandType) -> f32 {
            let sim = ctx().simulator();
            let start = NationDate { jday: Cell::new(0) };
            sim.get_sim_start_date(&start);
            let now = sim.get_sim_date().expect("GetSimDate");
            let months = now
                .year()
                .wrapping_sub(start.year())
                .wrapping_shl(2)
                .wrapping_mul(3)
                .wrapping_add(now.month())
                .wrapping_sub(start.month());
            let key = demand_type.0;
            let curves = self.economy_curves.borrow();
            let curve = match curves.get(&key) {
                Some(c) => c,
                None => match curves.iter().next() {
                    Some((&0, c)) => c,
                    _ => panic!("cSC4Nation::GetEconomyModifier: no curve (the original reads this+0x70)"),
                },
            };
            let mut v = curve_output(curve, months.to_f32_lossy());
            if let Some(city) = ctx().try_city() {
                let d = city.get_difficulty_level();
                v += self.difficulty_modifiers.borrow()[i64::from(d).wrap::<usize>()];
            }
            v
        }

        /// Writes a format version of 1 to the stream. Returns true if no stream error occurred.
        fn write(&self, ostream: &dyn OStream) -> bool {
            ostream.set_uint16(1);
            !ostream.get_error()
        }

        /// Reads the format version from the stream, which must be 1. Returns true only if it is 1 and no stream error occurred.
        /// If the read fails, the version is treated as 0.
        fn read(&self, istream: &dyn IStream) -> bool {
            let mut v = 0u16;
            istream.get_uint16(&mut v);
            if v != 1 {
                return false;
            }
            !istream.get_error()
        }

        /// Returns the class ID of this type.
        fn get_gzclsid(&self) -> i32 {
            CLSID_NATION.cast_signed()
        }

        /// Handles messages. On the tutorial-reset message type `0xac3b3fa6`, resets tutorial cities.
        /// Always returns true.
        fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
            let m = message.expect("null message (the original calls through it)");
            if m.get_type() == <msg::GamePrefsExit as MessageId>::ID {
                NationInterface::reset_tutorial_cities(self);
            }
            true
        }
    }
}

#[cfg(test)]
mod tests_current_region_index;

#[cfg(test)]
mod tests_nation;
