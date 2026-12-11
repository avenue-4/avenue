//! On-disk cache of downloaded documents, owned by the network system.
//! Only the parts the network system reaches are implemented: the constructor, reference counting, init and shutdown, the cache directory and ini file name, the ini round trip (`read_cache_ini_file` / `update_cache_ini_file` / `ini_file_callback`), removing unused and expired files, clearing the map, `write_data_to_file` and `get_new_cache_file_name`.
//! `add_new_cached_data` and the data getters are only called by the HTTP/FTP jobs, which are not started here.
//! The map is a `Vec` looked up by key rather than a hash map. Iteration order only decides the order of the `CacheEntryNNNNN` keys written by `update_cache_ini_file`, and a hash map's bucket order cannot be reproduced without the same hash and rehash policy. This is a deliberate divergence.

use std::cell::{Cell, RefCell};
use std::path::Path;

use framework::cast::*;
use framework::ini::IniFile;

/// kDefaultIniFileName ("FileCache.ini", the string table next to "Cache Entries").
pub const DEFAULT_INI_FILE_NAME: &str = "FileCache.ini";
/// kDefaultIniFileSection.
pub const DEFAULT_INI_FILE_SECTION: &str = "Cache Entries";
/// kSearchCachedFileExtension / kCachedFileExtension.
pub const SEARCH_CACHED_FILE_EXTENSION: &str = "*.cache";
pub const CACHED_FILE_EXTENSION: &str = ".cache";
/// The directory Init picks under the temp folder when none was set.
pub const DEFAULT_CACHE_SUBDIRECTORY: &str = "Maxis Network Cache/";

/// The value of the map: the file name, the RAM data,
/// and the numbers the ini line carries (the times and expiry).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkFileCacheInfo {
    /// The cache file's name inside the cache directory ("" while only in RAM).
    pub file_name: String,
    /// The data held in RAM.
    pub data: Option<Vec<u8>>,
    pub size: u32,
    pub ini_value_6c: u32,
    pub ini_value_70: u32,
    /// The time the file was created (the ini reader clamps it to the current time)
    pub time_created: i32,
    /// The time the file was last accessed (clamped likewise)
    pub time_accessed: i32,
    /// The expiry time.
    pub expires: i32,
}

/// `NetworkFileCache` (sizeof 0xa0).
pub struct NetworkFileCache {
    /// Reference count (`AddRef` / Release).
    /// Kept as a real count (observable): the www system tests read it after `WWWSystem` `AddRefs` the cache
    /// (system/tests.rs).
    ref_count: Cell<u32>,
    /// Whether Init has run.
    initialized: Cell<bool>,
    /// The cache directory.
    cache_dir: RefCell<String>,
    /// The ini file name.
    ini_file_name: RefCell<String>,
    /// The map.
    map: RefCell<Vec<(String, NetworkFileCacheInfo)>>,
    /// RAM cache size, file cache size, and default expiration (seconds).
    pub ram_cache_size: Cell<u32>,
    pub file_cache_size: Cell<u32>,
    pub default_expiration_time: Cell<u32>,
    /// The clock, replaceable by a test (the original calls `time(0)`).
    now: Cell<Option<i32>>,
}

fn unix_now() -> i32 {
    // time(0) through the platform clock (framework::clock; fixed in deterministic mode).
    framework::clock::c_time().trunc::<i32>()
}

impl Default for NetworkFileCache {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkFileCache {
    /// Creates an uninitialized cache: count 0, empty directory, ini name `FileCache.ini`, empty map, load factor 1.0, sizes 3000000 / 500000, default expiration 432000.
    pub fn new() -> Self {
        NetworkFileCache {
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            cache_dir: RefCell::new(String::new()),
            ini_file_name: RefCell::new(DEFAULT_INI_FILE_NAME.to_string()),
            map: RefCell::new(Vec::new()),
            ram_cache_size: Cell::new(3_000_000),
            file_cache_size: Cell::new(500_000),
            default_expiration_time: Cell::new(432_000),
            now: Cell::new(None),
        }
    }

    /// Fixes `time(0)` for a test.
    pub fn set_time_for_test(&self, t: Option<i32>) {
        self.now.set(t);
    }

    fn time_now(&self) -> i32 {
        self.now.get().unwrap_or_else(unix_now)
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }

    /// Decrements the reference count when it is above 1 and returns the new count.
    /// At 0 or 1 the object is dropped and 0 is returned. The owner dropping its `Rc` is the delete here; when the count reaches 0 the shutdown work runs via [`Drop`].
    pub fn release(&self) -> u32 {
        let c = self.ref_count.get();
        if c >= 2 {
            self.ref_count.set(c - 1);
            return c - 1;
        }
        self.ref_count.set(0);
        0
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }

    /// Initializes once. With no directory set, uses the temp directory plus `Maxis Network Cache/`. Creates the directory when missing, then reads the ini file and removes unused cached files.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if self.cache_dir.borrow().is_empty() {
            let mut t = framework::string::EngineString::new();
            framework::file::get_temp_directory(&mut t);
            let mut d = t.as_str().to_string();
            d.push_str(DEFAULT_CACHE_SUBDIRECTORY);
            *self.cache_dir.borrow_mut() = d;
        }
        let dir = self.cache_dir.borrow().clone();
        if !Path::new(&dir).is_dir() {
            let _ = std::fs::create_dir_all(&dir);
        }
        self.read_cache_ini_file();
        self.remove_unused_cached_files();
        self.initialized.set(true);
        true
    }

    /// Shuts down if initialized: writes the ini file and clears the map.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.update_cache_ini_file();
        self.clear_cache_map();
        self.initialized.set(false);
        true
    }

    /// Returns the cache directory path.
    pub fn get_cache_directory(&self) -> String {
        self.cache_dir.borrow().clone()
    }

    /// Stores the directory first. An empty one returns false. Adds a trailing '/' if missing. Creates the directory if it is missing, and returns false when that fails.
    pub fn set_cache_directory(&self, dir: &str) -> bool {
        *self.cache_dir.borrow_mut() = dir.to_string();
        if dir.is_empty() {
            return false;
        }
        if !dir.ends_with('/') {
            self.cache_dir.borrow_mut().push('/');
        }
        let d = self.cache_dir.borrow().clone();
        if !Path::new(&d).is_dir() && std::fs::create_dir_all(&d).is_err() {
            return false;
        }
        true
    }

    /// Returns the cache ini file name.
    pub fn get_cache_ini_file_name(&self) -> String {
        self.ini_file_name.borrow().clone()
    }

    /// Deletes the old ini file (directory plus old name) if it exists, then replaces the name.
    pub fn set_cache_ini_file_name(&self, name: &str) -> bool {
        let old = format!("{}{}", self.cache_dir.borrow(), self.ini_file_name.borrow());
        if Path::new(&old).exists() {
            let _ = std::fs::remove_file(&old);
        }
        *self.ini_file_name.borrow_mut() = name.to_string();
        true
    }

    /// Stores the RAM cache size, the file cache size and the default expiration time.
    pub fn set_ram_cache_size(&self, n: u32) {
        self.ram_cache_size.set(n);
    }
    pub fn set_file_cache_size(&self, n: u32) {
        self.file_cache_size.set(n);
    }
    pub fn set_default_expiration_time(&self, n: u32) {
        self.default_expiration_time.set(n);
    }

    /// The entries (url, info), for the tests.
    pub fn entries(&self) -> Vec<(String, NetworkFileCacheInfo)> {
        self.map.borrow().clone()
    }

    /// Inserts an entry the way the ini callback does (`unordered_map::insert` keeps an
    /// existing key).
    pub fn insert_entry(&self, url: &str, info: NetworkFileCacheInfo) {
        let mut m = self.map.borrow_mut();
        if !m.iter().any(|(k, _)| k == url) {
            m.push((url.to_string(), info));
        }
    }

    /// Enumerates the `Cache Entries` section of the ini file in the cache directory, passing each entry to [`Self::ini_file_callback`]. Returns the enumeration result.
    pub fn read_cache_ini_file(&self) -> bool {
        let path = format!("{}{}", self.cache_dir.borrow(), self.ini_file_name.borrow());
        let Ok(ini) = IniFile::from_file(&path) else { return false };
        ini.enum_entries(DEFAULT_INI_FILE_SECTION, |k, v| {
            self.ini_file_callback(k, v);
        })
    }

    /// `value` is `url,file,size,f6c,f70,created,accessed,expires`, cut from the right at seven commas, since the URL may contain commas.
    /// An entry whose size is at most 4000000, that expires after now and whose file exists goes into the map, with the two times clamped to now.
    /// Returns false for an empty value, true otherwise.
    pub fn ini_file_callback(&self, _key: &str, value: &str) -> bool {
        if value.is_empty() {
            return false;
        }
        let mut rest = value.to_string();
        let mut fields: [String; 8] = Default::default();
        let mut slot = 7usize;
        let mut idx = rest.len().cast_signed() - 1;
        while idx >= 0 {
            if rest.as_bytes()[idx.cast_unsigned()] == b',' {
                fields[slot] = rest[idx.cast_unsigned() + 1..].to_string();
                rest.truncate(idx.cast_unsigned());
                slot -= 1;
            }
            if slot == 0 || idx <= 0 {
                break;
            }
            idx -= 1;
        }
        if slot != 0 {
            return true;
        }
        fields[0] = rest;
        let atoi = |s: &str| -> i32 {
            let t = s.trim_start();
            let (neg, t) = match t.strip_prefix('-') {
                Some(r) => (true, r),
                None => (false, t.strip_prefix('+').unwrap_or(t)),
            };
            let d: String = t.chars().take_while(char::is_ascii_digit).collect();
            let v = d.parse::<i64>().unwrap_or(0);
            (if neg { -v } else { v }).trunc::<i32>()
        };
        let info_size = atoi(&fields[2]).cast_unsigned();
        let mut info = NetworkFileCacheInfo {
            file_name: fields[1].clone(),
            data: None,
            size: info_size,
            ini_value_6c: atoi(&fields[3]).cast_unsigned(),
            ini_value_70: atoi(&fields[4]).cast_unsigned(),
            time_created: atoi(&fields[5]),
            time_accessed: atoi(&fields[6]),
            expires: atoi(&fields[7]),
        };
        if info_size > 4_000_000 {
            return true;
        }
        let now = self.time_now();
        // The original compares these as unsigned.
        if info.time_created.cast_unsigned() > now.cast_unsigned() {
            info.time_created = now;
        }
        if info.time_accessed.cast_unsigned() > now.cast_unsigned() {
            info.time_accessed = now;
        }
        if info.expires.cast_unsigned() > now.cast_unsigned() {
            let path = format!("{}{}", self.cache_dir.borrow(), fields[1]);
            if Path::new(&path).exists() {
                let url = fields[0].clone();
                self.insert_entry(&url, info);
            }
        }
        true
    }

    /// Removes every `*.cache` file in the cache directory that no map entry names.
    pub fn remove_unused_cached_files(&self) -> bool {
        let dir = self.cache_dir.borrow().clone();
        let Ok(rd) = std::fs::read_dir(&dir) else { return true };
        let mut names: Vec<String> = rd
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(CACHED_FILE_EXTENSION))
            .collect();
        names.sort();
        for n in names {
            let used = self.map.borrow().iter().any(|(_, i)| i.file_name == n);
            if !used {
                self.remove_cached_file(&n);
            }
        }
        true
    }

    /// Returns false for an empty name. Otherwise removes the file at directory plus name and returns true.
    pub fn remove_cached_file(&self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        let _ = std::fs::remove_file(format!("{}{}", self.cache_dir.borrow(), name));
        true
    }

    /// Releases each entry's data and empties the map.
    pub fn clear_cache_map(&self) {
        for (_, i) in self.map.borrow_mut().iter_mut() {
            i.data = None;
        }
        self.map.borrow_mut().clear();
    }

    /// An entry that has not expired (`expires > now`) is present.
    /// An expired entry loses its data, its file (via [`Self::remove_cached_file`]) and its map entry.
    pub fn is_cached_data_present(&self, url: &str) -> bool {
        let found = self.map.borrow().iter().position(|(k, _)| k == url);
        let Some(pos) = found else { return false };
        let (expires, file) = {
            let m = self.map.borrow();
            (m[pos].1.expires, m[pos].1.file_name.clone())
        };
        if expires > self.time_now() {
            return true;
        }
        self.map.borrow_mut()[pos].1.data = None;
        self.remove_cached_file(&file);
        self.map.borrow_mut().remove(pos);
        false
    }

    /// Opens directory plus name for writing, creating or truncating the file, and writes the bytes.
    pub fn write_data_to_file(&self, name: &str, bytes: &[u8]) -> bool {
        let path = format!("{}{}", self.cache_dir.borrow(), name);
        match std::fs::File::create(&path) {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(bytes).is_ok()
            }
            Err(_) => false,
        }
    }

    /// Keeps the URL's extension (the part after the last '.', when it is 2 to 8 characters including the dot), stripped of anything except letters, digits and '.'. Appends `.cache`.
    /// Creates exclusively in the cache directory the file named by formatting the time and that extension as `%d%s`. On a collision the time goes down by one, up to 9999 tries.
    /// Returns the name that was created. The empty file is left in place.
    pub fn get_new_cache_file_name(&self, url: &str) -> Option<String> {
        let mut t = self.time_now();
        let mut ext = String::new();
        if let Some(dot) = url.rfind('.') {
            let n = url.len() - dot;
            if (2..=8).contains(&n) {
                ext = url[dot..].chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
            }
        }
        ext.push_str(CACHED_FILE_EXTENSION);
        for _ in 0..9999 {
            let name = format!("{t}{ext}");
            let path = format!("{}{}", self.cache_dir.borrow(), name);
            if std::fs::OpenOptions::new().write(true).create_new(true).open(&path).is_ok() {
                return Some(name);
            }
            t = t.wrapping_sub(1);
        }
        None
    }

    /// Removes and rewrites the ini file, writing `CacheEntry%05u` = `url,file,size,f6c,f70,created,accessed,expires` for each entry that has a file name.
    /// An entry with data but no file first gets a new file (via [`Self::get_new_cache_file_name`] and [`Self::write_data_to_file`]). A failed write clears the name again.
    pub fn update_cache_ini_file(&self) -> bool {
        let path = format!("{}{}", self.cache_dir.borrow(), self.ini_file_name.borrow());
        let mut ini = IniFile::new();
        ini.set_path(&path);
        let _ = std::fs::remove_file(&path);
        let mut n = 0u32;
        let count = self.map.borrow().len();
        for i in 0..count {
            let (url, mut info) = {
                let m = self.map.borrow();
                (m[i].0.clone(), m[i].1.clone())
            };
            if info.file_name.is_empty()
                && let Some(data) = info.data.clone()
                && let Some(name) = self.get_new_cache_file_name(&url)
            {
                let ok = self.write_data_to_file(&name, &data);
                info.file_name = if ok { name } else { String::new() };
                self.map.borrow_mut()[i].1.file_name = info.file_name.clone();
            }
            if !info.file_name.is_empty() {
                let key = format!("CacheEntry{n:05}");
                let val = format!(
                    "{},{},{},{},{},{},{},{}",
                    url,
                    info.file_name,
                    info.size,
                    info.ini_value_6c,
                    info.ini_value_70,
                    info.time_created,
                    info.time_accessed,
                    info.expires
                );
                ini.write_entry(DEFAULT_INI_FILE_SECTION, &key, &val);
                n += 1;
            }
        }
        if n > 0 {
            let _ = ini.save();
        }
        true
    }
}

/// Runs shutdown, then the fields are dropped.
impl Drop for NetworkFileCache {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
