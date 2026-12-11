//! Directory listing uses `opendir`, `readdir`, `fnmatch` and `stat` through [`crate::os`], so entries come back in the order `readdir` returns them on the host file system. On Windows, listing uses `FindFirstFile` through std instead.
use std::fs;
use std::path::Path;

/// Directory entry type matching original's flags (4=dir, 8=file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
}

/// A single directory entry. Its name and its flags are kept as separate values.
#[derive(Debug, Clone)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: EntryKind,
}

/// A directory listing. It holds the list of entries, the entry count, the path, the entry filter,
/// and whether to include ".." and ".".
pub struct DirectoryListing {
    path: String,
    filter: String,
    entries: Vec<DirectoryEntry>,
    /// `count` is bumped with each push; `GetNthEntry` walks only this many.
    count: u32,
    include_parent: bool,
    include_current: bool,
}

/// Default filter pattern: `*`, which matches every name.
pub const SZ_DEFAULT_FILTER: &str = "*";
/// Name of the current directory entry, `.`.
pub const SZ_CURRENT_DIR_NAME: &str = ".";
/// Name of the parent directory entry, `..`.
pub const SZ_PARENT_DIR_NAME: &str = "..";

/// Data for a file search result. It holds the found name, whether it is a directory,
/// the search pattern, and the directory being searched.
pub struct FileFindData {
    name: String,
    is_dir: bool,
    pattern: Vec<u8>,
    dir_path: Vec<u8>,
    /// Finishes a find by closing the directory stream, which happens when it is dropped.
    dir: crate::os::DirStream,
}

/// Starts a find for `spec`. Splits `spec` at the last separator ('/', and '\' on Windows, see
/// [`crate::file::is_path_separator`]): the directory keeps the separator, and the rest is the
/// fnmatch pattern. Without one the directory is "./" and the pattern is the whole string. Opens
/// the directory and runs one next-entry search: returns None when opening fails or nothing matches.
pub fn file_find_first(spec: &str) -> Option<FileFindData> {
    let b = spec.as_bytes();
    let (dir_path, pattern) = match crate::file::file_name_start(b) {
        0 => (b"./".to_vec(), b.to_vec()),
        p => (b[..p].to_vec(), b[p..].to_vec()),
    };
    // EngineString/std::string stop at the first NUL in the C calls (c_str()).
    let dir = crate::os::DirStream::open(&cut_nul(&dir_path))?;
    let mut data = FileFindData { name: String::new(), is_dir: false, pattern: cut_nul(&pattern), dir_path, dir };
    if file_find_next(&mut data) { Some(data) } else { None }
}

fn cut_nul(b: &[u8]) -> Vec<u8> {
    b.iter().take_while(|&&c| c != 0).copied().collect()
}

/// Advances to the next entry: calls `readdir` until a name passes `fnmatch(pattern, name, 0x10)` (`FNM_CASEFOLD`), then stats `dir + name` to get the directory flag. A failed stat (a dangling link) returns false, which ends the listing there.
pub fn file_find_next(find_data: &mut FileFindData) -> bool {
    loop {
        let Some(name) = find_data.dir.next_name() else { return false };
        if !crate::os::fnmatch_casefold(&find_data.pattern, &name) {
            continue;
        }
        find_data.name = String::from_utf8_lossy(&name).into_owned();
        let mut full = cut_nul(&find_data.dir_path);
        full.extend_from_slice(&name);
        match crate::os::stat_is_dir(&full) {
            Some(is_dir) => find_data.is_dir = is_dir,
            None => return false,
        }
        return true;
    }
}

/// `ReadDirectorySpecificEntriesIntoStringList` flag: "." (1), ".." (2), directories (4), files (8).
pub const ENTRY_CURRENT: u32 = 1;
pub const ENTRY_PARENT: u32 = 2;
pub const ENTRY_DIRECTORIES: u32 = 4;
pub const ENTRY_FILES: u32 = 8;

impl DirectoryListing {
    pub fn new(path: &str, read_now: bool, include_parent: bool, include_current: bool) -> Self {
        let mut dir = Self {
            path: path.to_string(),
            filter: SZ_DEFAULT_FILTER.to_string(),
            entries: Vec::new(),
            count: 0,
            include_parent,
            include_current,
        };
        dir.make_sure_path_ends_with_separator();
        if read_now {
            dir.read_directory_entries();
        }
        dir
    }

    /// Appends '/' unless the path already ends with a separator ('/', and '\' on Windows, see
    /// [`crate::file::is_path_separator`]); an empty path becomes "/".
    pub fn make_sure_path_ends_with_separator(&mut self) {
        if !crate::file::ends_with_path_separator(&self.path) {
            self.path.push('/');
        }
    }

    pub fn directory_entry_count(&self) -> usize {
        self.count as usize
    }

    fn push_entry(&mut self, name: &str, kind: EntryKind, front: bool) {
        let e = DirectoryEntry { name: name.to_string(), kind };
        if front {
            self.entries.insert(0, e);
        } else {
            self.entries.push(e);
        }
        self.count += 1;
    }

    /// Clears the list, then lists `path + filter` with the find: files are added with flag 8, directories with flag 4. The first "." and the first ".." are added only when their include flag is set; later ones are always added. After the listing, when the filter is "*", a missing ".." and then "." are put at the front (if not already present) when their flag is set. Returns false when the find finds nothing.
    pub fn read_directory_entries(&mut self) -> bool {
        self.entries.clear();
        self.count = 0;
        let spec = format!("{}{}", self.path, self.filter);
        let Some(mut find) = file_find_first(&spec) else { return false };
        let (mut seen_current, mut seen_parent) = (false, false);
        loop {
            let name = find.name.clone();
            if !find.is_dir {
                self.push_entry(&name, EntryKind::File, false);
            } else if !seen_current && name == SZ_CURRENT_DIR_NAME {
                seen_current = true;
                if self.include_current {
                    self.push_entry(&name, EntryKind::Directory, false);
                }
            } else if !seen_parent && name == SZ_PARENT_DIR_NAME {
                seen_parent = true;
                if self.include_parent {
                    self.push_entry(&name, EntryKind::Directory, false);
                }
            } else {
                self.push_entry(&name, EntryKind::Directory, false);
            }
            if !file_find_next(&mut find) {
                break;
            }
        }
        drop(find);
        for (seen, include, name) in [
            (seen_parent, self.include_parent, SZ_PARENT_DIR_NAME),
            (seen_current, self.include_current, SZ_CURRENT_DIR_NAME),
        ] {
            if !seen && include && self.filter == SZ_DEFAULT_FILTER && !self.does_directory_list_contain_entry(name) {
                self.push_entry(name, EntryKind::Directory, true);
            }
        }
        true
    }

    /// Appends to `list` (not cleared) the names of `path + filter` in find order: files with flag 8; directories with flag 4, where the first "." needs flag 1 and the first ".." needs flag 2. Then, with the filter "*", a missing ".." (flag 2) and then "." (flag 1) go to the front. Returns false when the find finds nothing.
    pub fn read_directory_specific_entries_into_string_list(&self, list: &mut Vec<String>, flags: u32) -> bool {
        let spec = format!("{}{}", self.path, self.filter);
        let Some(mut find) = file_find_first(&spec) else { return false };
        let (mut seen_current, mut seen_parent) = (false, false);
        loop {
            if !find.is_dir {
                if flags & ENTRY_FILES != 0 {
                    list.push(find.name.clone());
                }
            } else if flags & ENTRY_DIRECTORIES != 0 {
                if !seen_current && find.name == SZ_CURRENT_DIR_NAME {
                    seen_current = true;
                    if flags & ENTRY_CURRENT != 0 {
                        list.push(find.name.clone());
                    }
                } else if !seen_parent && find.name == SZ_PARENT_DIR_NAME {
                    seen_parent = true;
                    if flags & ENTRY_PARENT != 0 {
                        list.push(find.name.clone());
                    }
                } else {
                    list.push(find.name.clone());
                }
            }
            if !file_find_next(&mut find) {
                break;
            }
        }
        drop(find);
        if flags & ENTRY_PARENT != 0 && !seen_parent && self.filter == SZ_DEFAULT_FILTER {
            list.insert(0, SZ_PARENT_DIR_NAME.to_string());
        }
        if flags & ENTRY_CURRENT != 0 && !seen_current && self.filter == SZ_DEFAULT_FILTER {
            list.insert(0, SZ_CURRENT_DIR_NAME.to_string());
        }
        true
    }

    /// Lists only files: calls the specific-entries listing with flag 8.
    pub fn read_directory_file_entries_into_string_list(&self, list: &mut Vec<String>) -> bool {
        self.read_directory_specific_entries_into_string_list(list, ENTRY_FILES)
    }

    /// Lists directory entries: calls the specific-entries listing with `flags | 4`.
    pub fn read_directory_directory_entries_into_string_list(&self, list: &mut Vec<String>, flags: u32) -> bool {
        self.read_directory_specific_entries_into_string_list(list, flags | ENTRY_DIRECTORIES)
    }

    /// Always returns true.
    pub fn change_directory(&mut self, new_path: &str, read_now: bool) -> bool {
        self.path = new_path.to_string();
        self.make_sure_path_ends_with_separator();
        if read_now {
            self.read_directory_entries();
        }
        true
    }

    pub fn does_directory_exist(path: &str) -> bool {
        Path::new(path).is_dir()
    }

    /// Create directory (and parents). Original: `CreateDirectoryA`.
    pub fn create_directory(path: &str) -> bool {
        fs::create_dir_all(path).is_ok()
    }

    pub fn remove_directory(path: &str) -> bool {
        fs::remove_dir(path).is_ok()
    }

    /// Returns the entry at `index`, considering only the first `directoryEntryCount` entries.
    pub fn get_nth_entry(&self, index: usize) -> Option<&DirectoryEntry> {
        if index >= self.count as usize { None } else { self.entries.get(index) }
    }

    /// Checks for an entry with exactly this name; the comparison is exact and case-sensitive.
    pub fn does_directory_list_contain_entry(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// Returns true if a find for `pattern` finds at least one entry.
    pub fn does_any_entry_exist_that_matches_pattern(pattern: &str) -> bool {
        file_find_first(pattern).is_some()
    }

    /// Split path into parent directory and leaf.
    pub fn split_directory_path(path: &str) -> Option<(String, String)> {
        let p = Path::new(path);
        let parent = p.parent()?.to_string_lossy().to_string();
        let leaf = p.file_name()?.to_string_lossy().to_string();
        Some((parent, leaf))
    }

    /// Sets the filter; an empty filter becomes "*".
    pub fn set_filter(&mut self, filter: &str, read_now: bool) {
        self.filter = if filter.is_empty() { SZ_DEFAULT_FILTER.to_string() } else { filter.to_string() };
        if read_now {
            self.read_directory_entries();
        }
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.path)
    }

    pub fn entries(&self) -> &[DirectoryEntry] {
        &self.entries[..(self.count as usize).min(self.entries.len())]
    }
}

#[cfg(test)]
mod tests;
