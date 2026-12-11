//! Splitting paths into drive, directory, name and extension, on strings only.

/// A path held as its parts. The drive is always empty.
pub struct Path {
    drive: String,
    directory: String,
    filename: String,
    extension: String,
}

impl Path {
    pub fn new() -> Self {
        Self { drive: String::new(), directory: String::new(), filename: String::new(), extension: String::new() }
    }

    pub fn from_path(path: &str) -> Self {
        let mut p = Self::new();
        p.set_path(path);
        p
    }

    pub fn set_path(&mut self, path: &str) {
        self.split_path(path);
    }

    /// Splits the path into drive, directory, name and extension. The drive is always empty. The directory is everything up to and including the last '/' (on Windows also '\', see [`splitpath_c`]). The extension runs from the last '.' if it comes after that slash (so "/a/.rc" has an empty name); otherwise the extension is empty and the name runs to the end. Each part is capped at 255 bytes, and a path ending in '/' is all directory.
    /// Not done here: resolving against the current directory first, so a relative path stays relative.
    fn split_path(&mut self, path: &str) {
        let parts = splitpath_c(path.as_bytes());
        let lossy = |s: &[u8]| String::from_utf8_lossy(s).into_owned();
        self.drive = lossy(&parts.drive);
        self.directory = lossy(&parts.dir);
        self.filename = lossy(&parts.fname);
        self.extension = lossy(&parts.ext);
    }

    /// An empty string stays empty. Otherwise a '/' is prepended unless the string already starts with one, and appended unless it already ends with one.
    fn fix_directory_string(dir: &str) -> String {
        let mut d = dir.to_string();
        if d.is_empty() {
            return d;
        }
        if !d.starts_with('/') {
            d.insert(0, '/');
        }
        if !d.ends_with('/') {
            d.push('/');
        }
        d
    }

    /// Ensures extension starts with '.'.
    fn fix_extension_string(ext: &str) -> String {
        if ext.is_empty() {
            return String::new();
        }
        if ext.starts_with('.') { ext.to_string() } else { format!(".{ext}") }
    }

    pub fn drive(&self) -> &str {
        &self.drive
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn extension(&self) -> &str {
        &self.extension
    }

    pub fn full_path(&self) -> String {
        format!("{}{}{}{}", self.drive, self.directory, self.filename, self.extension)
    }

    pub fn set_directory(&mut self, dir: &str) {
        self.directory = Self::fix_directory_string(dir);
    }

    /// Sets the file name. A name equal to the current one is a no-op. With `from_path` false the name is stored as given; with it true only the file-name part of splitting `name` is stored. Always returns `true`.
    pub fn set_filename(&mut self, name: &str, from_path: bool) -> bool {
        if name == self.filename {
            return true;
        }
        if from_path {
            let parts = splitpath_c(name.as_bytes());
            self.filename = String::from_utf8_lossy(&parts.fname).into_owned();
        } else {
            self.filename = name.to_string();
        }
        true
    }

    /// Sets the extension. An `ext` equal to the current one is a no-op. With `from_path` false, `ext` is stored and normalised so it has a leading '.'. With it true, only the extension part of splitting `ext` is stored, without normalising it. Always returns `true`.
    pub fn set_extension(&mut self, ext: &str, from_path: bool) -> bool {
        if ext == self.extension {
            return true;
        }
        if from_path {
            let parts = splitpath_c(ext.as_bytes());
            self.extension = String::from_utf8_lossy(&parts.ext).into_owned();
        } else {
            self.extension = Self::fix_extension_string(ext);
        }
        true
    }
}

impl Default for Path {
    fn default() -> Self {
        Self::new()
    }
}

/// The four parts of a split path, without any NUL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitParts {
    pub drive: Vec<u8>,
    pub dir: Vec<u8>,
    pub fname: Vec<u8>,
    pub ext: Vec<u8>,
}

/// Splits a byte path in one pass. `slash` is the position just past the last separator ([`is_path_separator`]: '/', and on Windows also '\'), and `dot` is the last '.' anywhere in the path. The drive is always empty. The directory is the bytes before `slash`, or empty if there is no slash. If the last '.' is at or after `slash`, the name runs up to it and the extension runs from it to the end; otherwise the name runs to the end and the extension is empty. The path ends at its first NUL, and each part is truncated to 255 bytes.
pub fn splitpath_c(path: &[u8]) -> SplitParts {
    let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let mut slash: Option<usize> = None;
    let mut dot: Option<usize> = None;
    for (i, &c) in path[..end].iter().enumerate() {
        match c {
            c if is_path_separator(c) => slash = Some(i + 1),
            b'.' => dot = Some(i),
            _ => {}
        }
    }
    let cap = |from: usize, len: usize| path[from..from + len.min(255)].to_vec();
    let dir = match slash {
        Some(s) => cap(0, s),
        None => Vec::new(),
    };
    let start = slash.unwrap_or(0);
    let (fname, ext) = match dot {
        Some(d) if d >= start => (cap(start, d - start), cap(d, end - d)),
        _ => (cap(start, end - start), Vec::new()),
    };
    SplitParts { drive: Vec::new(), dir, fname, ext }
}

/// Whether `c` separates folders in a path. '/' does everywhere; on Windows '\' does too, while elsewhere
/// (wasm32 included) '\' is an ordinary file name byte.
pub const fn is_path_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}
