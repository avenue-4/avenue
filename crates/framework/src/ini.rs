use crate::cast::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::rc::Rc;

/// The file interface that the INI reader calls on the file it reads. A file handed in by the caller (for example from `GetResourceAsFile`, a DBPF record) is used directly. The other constructors read from the path through `std::fs` on [`IniFile::path`], with `file` set to None.
pub trait IniFileSource {
    /// Opens the file with the given access, create, and share flags.
    fn open(&self, access: i32, create: i32, share: i32) -> bool;
    /// Reports whether the file is currently open.
    fn is_open(&self) -> bool;
    /// Closes the file.
    fn close(&self) -> bool;
    /// Reports whether the file exists.
    fn exists(&self) -> bool;
    /// Sets the path of the file.
    fn set_path(&self, path: &str);
    /// Returns the access mode the file was opened with.
    fn open_access(&self) -> i32;
    /// Reads the file from the start in chunks until the end. The port reads the whole file at once and walks its lines in memory (`get_file_line`), using the same line rules.
    fn contents(&self) -> Vec<u8>;
    /// The default is for read-only sources (the
    /// INI readers never write).
    fn write(&self, _data: &[u8]) -> bool {
        false
    }
    /// The path that the readers take the file extension from. The default is the empty path.
    fn get_path(&self) -> String {
        String::new()
    }
    /// Exists only in Avenue: reports whether the file is a DBPF record rather than a file on disk.
    /// The image layer's GSTREAM seeks differently on the two (`av_image::stream`). The original gets this from
    /// the object it calls; the port's readers work on the bytes, so they ask.
    fn is_db_record(&self) -> bool {
        false
    }
    // The positioned-read methods used by the tokenizer's line reader. Only the DBPF record, the only file handed out by `GetResourceAsFile`, implements them. The INI readers never call them, so other sources keep the defaults.
    // Returns the current read offset in the file.
    fn position(&self) -> u32 {
        unreachable!("cIGZFile::Position on a source that is not a cGZDBSerialRecordAsIGZFile")
    }
    /// Returns the length of the file.
    fn length(&self) -> u32 {
        unreachable!("cIGZFile::Length on a source that is not a cGZDBSerialRecordAsIGZFile")
    }
    /// Seeks relative to the current position.
    fn seek_to_relative_position(&self, _delta: i32) -> u32 {
        unreachable!("cIGZFile::SeekToRelativePosition on a source that is not a cGZDBSerialRecordAsIGZFile")
    }
    /// Seeks to an absolute position.
    fn seek_to_position(&self, _pos: u32) -> u32 {
        unreachable!("cIGZFile::SeekToPosition on a source that is not a cGZDBSerialRecordAsIGZFile")
    }
    /// Reads bytes into the buffer.
    fn read(&self, _buf: &mut [u8]) -> bool {
        unreachable!("cIGZFile::Read on a source that is not a cGZDBSerialRecordAsIGZFile")
    }
}

/// A file seen through the reader interface the INI reader uses: seek to the beginning, then read up to the length. This is a port seam, until the INI reader stores the `Rc<dyn FileInterface>` itself (T55).
pub struct FileIniSource(pub Rc<dyn crate::file::FileInterface>);

impl IniFileSource for FileIniSource {
    crate::delegate! { to self.0;
        fn open(&self, access: i32, create: i32, share: i32) -> bool;
        fn is_open(&self) -> bool;
        fn close(&self) -> bool;
        fn exists(&self) -> bool;
        fn set_path(&self, path: &str);
    }
    fn open_access(&self) -> i32 {
        let (mut a, mut c, mut s) = (0, 0, 0);
        self.0.get_open_modes(&mut a, &mut c, &mut s);
        a
    }
    fn contents(&self) -> Vec<u8> {
        if self.0.seek_to_begin() != 0 {
            return Vec::new();
        }
        let len = self.0.length();
        let mut buf = vec![0u8; len as usize];
        let mut n = len;
        if !self.0.read_with_count(&mut buf, &mut n) {
            return Vec::new();
        }
        buf.truncate(n as usize);
        buf
    }
    crate::delegate! { to self.0;
        fn write(&self, bytes: &[u8]) -> bool;
        fn get_path(&self) -> String;
    }
    fn is_db_record(&self) -> bool {
        self.0.is_db_serial_record_file()
    }
}

/// INI file parser matching IniFile.
/// Case-insensitive section names (stored lowercased).
/// Sections are tree maps (`BTreeMap`) for sorted key order.
/// `GetFileLine` reads lines, splits on CR/LF.
/// ReadEntry/WriteEntry are the main section+key operations.
pub struct IniFile {
    path: String,
    sections: BTreeMap<String, BTreeMap<String, String>>,
    /// The bytes of the file as the original sees it on disk (None: there is no file).
    /// IniFile edits the file in place on every `WriteEntry`; the port edits these bytes the
    /// same way and `save` writes them out, so the order, case and line ends of the rest of
    /// the file survive (ported divergence: one write at `save` instead of one per entry).
    raw: Option<Vec<u8>>,
    /// The file source of the INI file; None means a file on disk at `path`.
    file: Option<Rc<dyn IniFileSource>>,
    /// The file's bytes and section map that `enum_entries`, `enum_sections` and
    /// `section_exists_in_file` read, built from the file on first use and kept until the file is
    /// re-opened, edited, saved or given a new path. Like IniFile, which builds its section
    /// map once when it opens the file and seeks to the stored offset on each read, so reading
    /// every section of a large file costs one pass over it.
    file_map: RefCell<Option<Rc<FileMap>>>,
    /// How many times the section map was built (tests check it is built once per file).
    #[cfg(test)]
    map_builds: std::cell::Cell<u32>,
}

/// The file's bytes as read for the section reads, with the map from each lowercased section
/// name to the offset of its first header line and the name that header wrote.
struct FileMap {
    data: Vec<u8>,
    offsets: BTreeMap<Vec<u8>, usize>,
    names: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl IniFile {
    pub fn new() -> Self {
        Self::with_parts(String::new(), None)
    }

    fn with_parts(path: String, file: Option<Rc<dyn IniFileSource>>) -> Self {
        Self {
            path,
            sections: BTreeMap::new(),
            raw: None,
            file,
            file_map: RefCell::new(None),
            #[cfg(test)]
            map_builds: std::cell::Cell::new(0),
        }
    }

    /// Drops the cached bytes and section map; the next section read builds them again from the file.
    fn drop_file_map(&self) {
        self.file_map.borrow_mut().take();
    }

    /// The cached bytes and section map, built from the file on first use. None (and nothing
    /// cached) when the file cannot be opened or read.
    fn file_map(&self) -> Option<Rc<FileMap>> {
        if let Some(map) = self.file_map.borrow().as_ref() {
            return Some(Rc::clone(map));
        }
        let data = self.file_data()?;
        let map = Rc::new(FileMap { offsets: section_offsets(&data), names: section_names(&data), data });
        #[cfg(test)]
        self.map_builds.set(self.map_builds.get() + 1);
        *self.file_map.borrow_mut() = Some(Rc::clone(&map));
        Some(map)
    }

    /// Builds the INI reader from a typed file, as handed out by `GetResourceAsFile`.
    pub fn from_gz_file(file: &Rc<dyn crate::file::FileInterface>) -> Self {
        Self::from_igz_file(Some(Rc::new(FileIniSource(file.clone()))))
    }

    /// Starts with an empty path, empty maps, leave-open on and sections not loaded. The file is shared through an `Rc`. Without a file, reads go through `std::fs` on the empty path.
    /// The parsed cache (`sections`/`raw`, which `read_entry` reads) is filled from the file here, through the same open sequence section loading uses, instead of re-reading the file on each operation. This is safe because the files used are DB records, which do not change.
    pub fn from_igz_file(file: Option<Rc<dyn IniFileSource>>) -> Self {
        let mut ini = Self::with_parts(String::new(), file);
        if ini.file.is_some()
            && let Some(data) = ini.file_data()
        {
            ini.parse(&String::from_utf8_lossy(&data));
            ini.raw = Some(data);
        }
        ini
    }

    pub fn from_file(path: &str) -> io::Result<Self> {
        let mut ini = Self::with_parts(path.to_string(), None);
        ini.load()?;
        Ok(ini)
    }

    pub fn load(&mut self) -> io::Result<()> {
        self.drop_file_map();
        let content = std::fs::read(&self.path)?;
        self.parse(&String::from_utf8_lossy(&content));
        self.raw = Some(content);
        Ok(())
    }

    fn parse(&mut self, content: &str) {
        self.sections.clear();
        let mut current_section = String::new();

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                if let Some(end) = line.find(']') {
                    current_section = line[1..end].to_lowercase();
                    self.sections.entry(current_section.clone()).or_default();
                }
            } else if let Some(eq_pos) = line.find('=') {
                let key = line[..eq_pos].trim().to_string();
                let value = line[eq_pos + 1..].trim().to_string();
                if !key.is_empty() {
                    self.sections.entry(current_section.clone()).or_default().insert(key, value);
                }
            }
        }
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&self.path)
    }

    /// Writes the file as the `WriteEntry` calls left it. Without any (no file loaded and
    /// nothing written) the original never touched the disk: nothing is written.
    pub fn save_to(&self, path: &str) -> io::Result<()> {
        self.drop_file_map();
        match &self.raw {
            Some(raw) => std::fs::write(path, raw),
            None => Ok(()),
        }
    }

    pub fn read_entry(&self, section: &str, key: &str) -> Option<&str> {
        self.sections.get(&section.to_lowercase()).and_then(|s| s.get(key)).map(std::string::String::as_str)
    }

    /// Writes an entry into the file bytes. An empty section or key writes nothing and returns false.
    /// With no file, the result is a header line `[Section]` followed by an entry line `Key = Value`. Names keep their case.
    /// If the section is found (looked up by lowercased name), its header line is skipped and the remaining lines are walked. Each line is left-trimmed. Empty and ';' lines are skipped. A '[' line starts the next section, so the entry is inserted just before it. Any other line whose text before '=' (right-trimmed and lowercased; empty without '=') equals the lowercased key is replaced by the new entry, together with the line ending that followed it. At end of file the entry is appended.
    /// If the section is not found, a separator is added at end of file: two line breaks when the file is empty or does not end in CR/LF, one when it does. Then the header and entry follow.
    pub fn write_entry(&mut self, section: &str, key: &str, value: &str) -> bool {
        if section.is_empty() || key.is_empty() {
            return false;
        }
        let entry = format!("{key} = {value}\n").into_bytes();
        let header = format!("[{section}]\n").into_bytes();
        let Some(data) = self.raw.as_mut() else {
            let mut d = header;
            d.extend_from_slice(&entry);
            self.raw = Some(d);
            self.reparse();
            return true;
        };
        let lkey = key.as_bytes().to_ascii_lowercase();
        if let Some(&offset) = section_offsets(data).get(&section.as_bytes().to_ascii_lowercase()) {
            if offset >= data.len() {
                return false;
            }
            let mut pos = offset;
            if get_file_line(data, &mut pos).is_none() {
                return false;
            }
            loop {
                let start = pos;
                let Some(raw) = get_file_line(data, &mut pos) else {
                    data.extend_from_slice(&entry);
                    break;
                };
                let line = ltrim(&raw);
                match line.first() {
                    None | Some(b';') => {}
                    Some(b'[') => {
                        data.splice(start..start, entry.iter().copied());
                        break;
                    }
                    Some(_) => {
                        // Text before the first '=', or empty when there is none.
                        let tok = line.iter().position(|&b| b == b'=').map_or(&[][..], |i| &line[..i]);
                        if rtrim(tok).to_ascii_lowercase() == lkey {
                            data.splice(start..pos, entry.iter().copied());
                            break;
                        }
                    }
                }
            }
        } else {
            let sep: &[u8] = match data.last() {
                Some(b'\n' | b'\r') => b"\n",
                _ => b"\n\n",
            };
            data.extend_from_slice(sep);
            data.extend_from_slice(&header);
            data.extend_from_slice(&entry);
        }
        self.reparse();
        true
    }

    /// Re-reads the parsed cache from the edited bytes and drops the section map, as IniFile
    /// marks its sections unloaded after each write.
    fn reparse(&mut self) {
        self.drop_file_map();
        let raw = self.raw.take().unwrap_or_default();
        self.parse(&String::from_utf8_lossy(&raw));
        self.raw = Some(raw);
    }

    /// An empty section or key writes nothing and returns false. Otherwise the bytes become an upper-case hex string (`convert_binary_data_to_ascii_array`), which is written with `write_entry`.
    pub fn write_binary_entry(&mut self, section: &str, key: &str, bytes: &[u8]) -> bool {
        if section.is_empty() || key.is_empty() {
            return false;
        }
        let hex = convert_binary_data_to_ascii_array(bytes);
        self.write_entry(section, key, &String::from_utf8_lossy(&hex))
    }

    /// Returns 0 if the entry cannot be read. The hex text is cut to `2 * size` characters and converted (`convert_ascii_array_to_binary_data`). The returned count is `len / 2`, or 0 when the text holds a non-hex character. Bytes decoded so far stay in `out` either way.
    pub fn read_binary_entry(&self, section: &str, key: &str, size: u32, out: &mut Vec<u8>) -> u32 {
        let Some(text) = self.read_entry(section, key) else { return 0 };
        let b = text.as_bytes();
        let n = (b.len().trunc::<u32>()).min(size.wrapping_add(size)) as usize;
        let (data, ok) = convert_ascii_array_to_binary_data(&b[..n]);
        *out = data;
        if ok { (n.trunc::<u32>()) >> 1 } else { 0 }
    }

    /// Decodes the entry's hex text into a new buffer of `len / 2` bytes and returns `(count, Some(buffer))`. An unreadable entry or invalid hex returns `(0, None)`.
    pub fn read_binary_entry_alloc(&self, section: &str, key: &str) -> (u32, Option<Vec<u8>>) {
        let Some(text) = self.read_entry(section, key) else { return (0, None) };
        let b = text.as_bytes();
        let (data, ok) = convert_ascii_array_to_binary_data(b);
        if ok { ((b.len().trunc::<u32>()) >> 1, Some(data)) } else { (0, None) }
    }

    pub fn remove_entry(&mut self, section: &str, key: &str) -> bool {
        if let Some(s) = self.sections.get_mut(&section.to_lowercase()) { s.remove(key).is_some() } else { false }
    }

    pub fn read_number(&self, section: &str, key: &str, default: i32) -> i32 {
        self.read_entry(section, key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }

    pub fn read_float(&self, section: &str, key: &str, default: f64) -> f64 {
        self.read_entry(section, key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }

    pub fn read_bool(&self, section: &str, key: &str, default: bool) -> bool {
        match self.read_entry(section, key) {
            Some(v) => matches!(v, "1" | "true" | "yes" | "on"),
            None => default,
        }
    }

    /// Writes the value in decimal through `write_entry`.
    pub fn write_number(&mut self, section: &str, key: &str, value: i32) {
        self.write_entry(section, key, &value.to_string());
    }

    pub fn write_float(&mut self, section: &str, key: &str, value: f64) {
        self.write_entry(section, key, &value.to_string());
    }

    pub fn write_bool(&mut self, section: &str, key: &str, value: bool) {
        self.write_entry(section, key, if value { "1" } else { "0" });
    }

    pub fn has_section(&self, section: &str) -> bool {
        self.sections.contains_key(&section.to_lowercase())
    }

    pub fn has_entry(&self, section: &str, key: &str) -> bool {
        self.read_entry(section, key).is_some()
    }

    pub fn section_names(&self) -> Vec<&str> {
        self.sections.keys().map(std::string::String::as_str).collect()
    }

    pub fn section_entries(&self, section: &str) -> Option<&BTreeMap<String, String>> {
        self.sections.get(&section.to_lowercase())
    }

    pub fn remove_section(&mut self, section: &str) -> bool {
        self.sections.remove(&section.to_lowercase()).is_some()
    }

    pub fn clear(&mut self) {
        self.sections.clear();
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Sets the path and drops the section map (a new path is a new file).
    pub fn set_path(&mut self, path: &str) {
        self.drop_file_map();
        self.path = path.to_string();
    }
}

impl Default for IniFile {
    fn default() -> Self {
        Self::new()
    }
}

/// Bytes stripped by left and right trimming: tab and space only.
fn is_trim_byte(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn ltrim(s: &[u8]) -> &[u8] {
    let i = s.iter().position(|&b| !is_trim_byte(b)).unwrap_or(s.len());
    &s[i..]
}

fn rtrim(s: &[u8]) -> &[u8] {
    let i = s.iter().rposition(|&b| !is_trim_byte(b)).map_or(0, |i| i + 1);
    &s[..i]
}

/// Reads one line starting at `pos`, in chunks of up to 40 bytes. The line ends at the first CR or LF, and every CR/LF right after it is also consumed, so blank lines are never returned. Each chunk is treated as a C string, so a NUL cuts that chunk short. Returns None at end of file.
fn get_file_line(file_bytes: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    if *pos >= file_bytes.len() {
        return None;
    }
    let mut line = Vec::new();
    while *pos < file_bytes.len() {
        let n = (file_bytes.len() - *pos).min(40);
        let chunk = &file_bytes[*pos..*pos + n];
        let end = chunk.iter().position(|&b| b == b'\r' || b == b'\n');
        let part = &chunk[..end.unwrap_or(n)];
        line.extend_from_slice(&part[..part.iter().position(|&b| b == 0).unwrap_or(part.len())]);
        match end {
            Some(i) => {
                *pos += i;
                while *pos < file_bytes.len() && (file_bytes[*pos] == b'\r' || file_bytes[*pos] == b'\n') {
                    *pos += 1;
                }
                break;
            }
            None => *pos += n,
        }
    }
    Some(line)
}

/// Maps each section name to the offset where its header line starts. A line that starts with `[` after left-trimming, with its first `]` at index 2 or later, names a section. The name is `line[1..j]`, lowercased. The first header of a name wins.
fn section_offsets(file_bytes: &[u8]) -> BTreeMap<Vec<u8>, usize> {
    let mut map = BTreeMap::new();
    let mut pos = 0;
    loop {
        let start = pos;
        let Some(raw) = get_file_line(file_bytes, &mut pos) else { break };
        let line = ltrim(&raw);
        if line.first() == Some(&b'[')
            && let Some(j) = line.iter().skip(1).position(|&b| b == b']').map(|j| j + 1)
            && j >= 2
        {
            map.entry(line[1..j].to_ascii_lowercase()).or_insert(start);
        }
    }
    map
}

impl IniFile {
    /// Calls `f(key, value)` for each entry in the section, in file order, and returns true. Unlike other reads, this reads the file at `path` rather than the parsed cache. Opening loads the section map (once, see `file_map`), and a file that does not open returns false.
    /// The section name is lowercased and looked up. If it is not found, or its offset is at or past end of file, the result is false. From that offset the header line is skipped (false at end of file). Each following line is left-trimmed. Empty and ';' lines are skipped, and a '[' line ends the walk. The key is the text before the first '=' (empty when none), with trailing whitespace removed. The value is trimmed. Empty keys or values are skipped.
    /// Pairs are collected during the walk and passed to `f` only afterwards. Keys and values keep their case, and a repeated key is passed each time. Non-UTF-8 bytes are converted lossily, since the game's INI files are ASCII.
    pub fn enum_entries(&self, section: &str, mut f: impl FnMut(&str, &str)) -> bool {
        let Some(map) = self.file_map() else { return false };
        let data = &map.data;
        let Some(&offset) = map.offsets.get(&section.as_bytes().to_ascii_lowercase()) else {
            return false;
        };
        if offset >= data.len() {
            return false;
        }
        let mut pos = offset;
        if get_file_line(data, &mut pos).is_none() {
            return false;
        }
        let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        while let Some(raw) = get_file_line(data, &mut pos) {
            let line = ltrim(&raw);
            match line.first() {
                None | Some(b';') => continue,
                Some(b'[') => break,
                _ => {}
            }
            let Some(eq) = line.iter().position(|&b| b == b'=') else { continue };
            let key = rtrim(&line[..eq]);
            let value = rtrim(ltrim(&line[eq + 1..]));
            if key.is_empty() || value.is_empty() {
                continue;
            }
            pairs.push((key.to_vec(), value.to_vec()));
        }
        for (k, v) in &pairs {
            f(&String::from_utf8_lossy(k), &String::from_utf8_lossy(v));
        }
        true
    }

    /// Opens the file if the section map is not loaded, and returns false if it does not open. Then looks up the lowercased name in the section map built from the file.
    pub fn section_exists_in_file(&self, section: &str) -> bool {
        let Some(map) = self.file_map() else { return false };
        map.offsets.contains_key(&section.as_bytes().to_ascii_lowercase())
    }

    /// Calls `f(name, "")` for each section and returns true. If sections are not loaded, they are loaded first, and the result is false if that fails.
    /// Sections are visited in lowercased-name order. Each is reported under the name its first header used (from the name map), or the lowercased name when there is none. The callbacks run after the walk, each with an empty second argument.
    pub fn enum_sections(&self, mut f: impl FnMut(&str, &str)) -> bool {
        let Some(map) = self.file_map() else { return false };
        let list: Vec<&[u8]> = map.offsets.keys().map(|k| map.names.get(k).unwrap_or(k).as_slice()).collect();
        for name in list {
            f(&String::from_utf8_lossy(name), "");
        }
        true
    }

    /// The file's bytes. With a file handle: if it is not open, its path is set to this INI's path and it is opened for reading. Returns None if that fails. Without a file handle: reads the file at `path`, returning None if it cannot be read.
    fn file_data(&self) -> Option<Vec<u8>> {
        match &self.file {
            Some(f) => {
                if !f.is_open() {
                    f.set_path(&self.path);
                    if !Self::open_file(&**f) {
                        return None;
                    }
                }
                Some(f.contents())
            }
            None => std::fs::read(&self.path).ok(),
        }
    }

    /// Opens the file for reading. If it is already open with read access, this succeeds. Otherwise it retries: a failed open of a file that does not exist fails at once. Any other failure sleeps 250 ms and retries, giving up after 3 s.
    fn open_file(f: &dyn IniFileSource) -> bool {
        if f.is_open() && f.open_access() == 1 {
            return true;
        }
        // Gets whole seconds since the epoch. Reads the time through the platform clock
        // (crate::clock). Unlike the original game, in deterministic mode the retry budget counts
        // 250 ms sleeps, since the time is fixed there and the loop would never give up.
        let tries = std::cell::Cell::new(0i64);
        let time0 = || {
            if crate::clock::deterministic() {
                tries.set(tries.get() + 1);
                return tries.get() / 4;
            }
            crate::clock::c_time()
        };
        let start = time0();
        loop {
            if f.open(1, 2, 1) {
                return true;
            }
            if !f.exists() {
                return false;
            }
            let t = time0();
            std::thread::sleep(std::time::Duration::from_millis(250));
            if t - start >= 3 {
                return false;
            }
        }
    }
}

/// Closes the file if it is open, before the shared reference is released.
impl Drop for IniFile {
    fn drop(&mut self) {
        if let Some(f) = &self.file
            && f.is_open()
        {
            f.close();
        }
    }
}

/// Maps each lowercased section name to the name as its first header wrote it (`line[1..j]`). The first header of a name wins.
fn section_names(file_bytes: &[u8]) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut map = BTreeMap::new();
    let mut pos = 0;
    while let Some(raw) = get_file_line(file_bytes, &mut pos) {
        let line = ltrim(&raw);
        if line.first() == Some(&b'[')
            && let Some(j) = line.iter().skip(1).position(|&b| b == b']').map(|j| j + 1)
            && j >= 2
        {
            map.entry(line[1..j].to_ascii_lowercase()).or_insert_with(|| line[1..j].to_vec());
        }
    }
    map
}

/// Converts each byte to two upper-case hex digits.
pub fn convert_binary_data_to_ascii_array(bytes: &[u8]) -> Vec<u8> {
    let digit = |n: u8| {
        let c = n | 0x30;
        if c > 57 { c + 7 } else { c }
    };
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(digit(b >> 4));
        out.push(digit(b & 0xf));
    }
    out
}

/// Converts every two characters into one output byte, giving `ceil(len / 2)` bytes. A missing character counts as the NUL terminator, which is invalid. Digits '0'-'9', 'A'-'F' and 'a'-'f' make a nibble. Any other character counts as 0 and clears the success flag.
pub fn convert_ascii_array_to_binary_data(text: &[u8]) -> (Vec<u8>, bool) {
    let mut ok = true;
    let mut out = Vec::with_capacity(text.len() / 2 + 1);
    let mut i = 0;
    while i < text.len() {
        let mut byte = 0u8;
        for k in 0..2 {
            let c = text.get(i + k).copied().unwrap_or(0).cast_signed();
            let nib = if c < 48 {
                ok = false;
                0
            } else if c >= 71 {
                if (c.cast_unsigned()).wrapping_add(159) >= 6 {
                    ok = false;
                    0
                } else {
                    (c.cast_unsigned()).wrapping_add(217).wrapping_sub(48)
                }
            } else if (c.cast_unsigned()).wrapping_sub(58) >= 7 {
                if c > 64 { (c.cast_unsigned()).wrapping_add(249).wrapping_sub(48) } else { c.cast_unsigned() - 48 }
            } else {
                ok = false;
                0
            };
            byte = byte.wrapping_add(nib << (4 * (1 - k)));
        }
        out.push(byte);
        i += 2;
    }
    (out, ok)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_write_entry;

#[cfg(test)]
mod tests_binary_entry;

#[cfg(test)]
mod tests_file_map;

#[cfg(test)]
mod tests_section_read_speed {
    use super::IniFile;
    use std::time::{Duration, Instant};

    /// Reading every section of a large rules file must stay linear in the file size. One
    /// copy and rescan of the file per section takes many seconds on this input.
    #[test]
    fn reading_every_section_of_a_large_file_is_fast() {
        const SECTIONS: usize = 2_000;
        const ENTRIES: usize = 20;
        let mut text = String::new();
        let mut expected = Vec::with_capacity(SECTIONS * ENTRIES);
        for s in 0..SECTIONS {
            let section = format!("Section{s:04}");
            text.push_str(&format!("[{section}]\r\n"));
            // Keys descend, so that file order differs from sorted order.
            for e in (0..ENTRIES).rev() {
                let (key, value) = (format!("Key{e:02}"), format!("value-{s:04}-{e:02}"));
                text.push_str(&format!("{key} = {value}\r\n"));
                expected.push((section.clone(), key, value));
            }
        }
        let path = std::env::temp_dir().join(format!("avenue_ini_speed_{}.ini", std::process::id()));
        std::fs::write(&path, &text).unwrap();
        let ini = IniFile::from_file(path.to_str().unwrap()).unwrap();

        let mut got = Vec::with_capacity(SECTIONS * ENTRIES);
        let start = Instant::now();
        assert!(ini.enum_sections(|section, _| {
            assert!(ini.enum_entries(section, |k, v| got.push((section.to_string(), k.to_string(), v.to_string()))));
        }));
        let elapsed = start.elapsed();
        let _ = std::fs::remove_file(&path);

        assert_eq!(got.len(), SECTIONS * ENTRIES);
        assert!(got == expected, "sections or entries are missing or out of order");
        assert_eq!(ini.map_builds.get(), 1);
        assert!(elapsed < Duration::from_millis(500), "reading every section took {elapsed:?}");
    }
}
