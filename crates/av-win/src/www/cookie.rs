//! Cookie jar owned by the WWW system: a reference-counted manager that holds cookies and persists them to a data file.
//! Implemented: construction, reference counting, init and shutdown, the data file path, removing all and expired cookies, clearing, reading and writing the data file, and the identity encrypt and decrypt.
//! Also implemented: adding cookies (both forms), parsing cookie text, finding an equivalent cookie, and removing the oldest cookies, using the binary ini entries that are used when the data file is encrypted.
//! Cookies only arrive from HTTP replies, and no request is ever started, so the jar normally stays empty. The way cookies get in is a CookieData.ini written by an earlier run that had cookies.

use std::cell::{Cell, RefCell};
use std::path::Path;

use framework::ini::IniFile;

use super::http::{c_atoi, get_separated_string_list, time_string_to_seconds};
use super::url::URL;
use framework::cast::*;

/// The default cookie data file name. The manager starts with this as its path (`path`).
pub const DEFAULT_COOKIE_DATA_INI_FILE_NAME: &str = "CookieData.ini";
/// Name of the cookie data file, appended to the cache directory when it is set.
pub const WWW_SYSTEM_COOKIE_DATA_INI_FILE_NAME: &str = "CookieData.ini";
/// kDefaultCookieDataIniFileSection.
pub const DEFAULT_COOKIE_DATA_INI_FILE_SECTION: &str = "CookieData";
/// The `[Admin]` section and `Binary` key ReadCookieDataFile/WriteCookieDataFile use to mark
/// an encrypted file (the value written is "1").
pub const ADMIN_SECTION: &str = "Admin";
pub const BINARY_KEY: &str = "Binary";
/// `expires` value of a session cookie (never removed by `RemoveExpiredCookies`, never saved).
pub const SESSION_COOKIE_EXPIRES: u32 = 2;

/// `CookieData`: the cookie text, the name/value pairs, four strings (comment, comment URL,
/// domain, path), a flag word, the expiry (seconds, or 2 for a session cookie), and the ports
/// (`ports`) the cookie is limited to (0 ends the list).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieData {
    pub text: String,
    pub pairs: Vec<(String, String)>,
    pub comment: String,
    pub comment_url: String,
    pub domain: String,
    pub path: String,
    pub flags: u32,
    pub expires: u32,
    /// The ports (at most 16; a 0 ends the list, and an empty list is a leading 0).
    pub ports: Vec<u32>,
    /// The `Secure` attribute.
    pub secure: u32,
}

/// CookieManager (sizeof 0x68).
pub struct CookieManager {
    /// Whether Init has run.
    initialized: Cell<bool>,
    /// The reference count.
    /// Kept as a real count (observable): the www system tests read it after `WWWSystem` `AddRefs` the manager (system/tests.rs).
    ref_count: Cell<u32>,
    /// Set by the setter that controls whether the cookie data file is encrypted.
    should_encrypt: Cell<bool>,
    /// The most cookies kept (16384).
    pub max_cookies: Cell<u32>,
    /// The cookies.
    cookies: RefCell<Vec<CookieData>>,
    /// The data file path.
    path: RefCell<String>,
    now: Cell<Option<u32>>,
}

fn unix_now() -> u32 {
    // time(0) through the platform clock (framework::clock; fixed in deterministic mode).
    framework::clock::c_time().trunc::<u32>()
}

impl Default for CookieManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CookieManager {
    /// Starts uninitialized with a count of 0, no encryption, room for 16384 cookies, and the path `CookieData.ini`.
    pub fn new() -> Self {
        CookieManager {
            initialized: Cell::new(false),
            ref_count: Cell::new(0),
            should_encrypt: Cell::new(false),
            max_cookies: Cell::new(16384),
            cookies: RefCell::new(Vec::new()),
            path: RefCell::new(DEFAULT_COOKIE_DATA_INI_FILE_NAME.to_string()),
            now: Cell::new(None),
        }
    }

    /// Fixes `time(0)` for a test.
    pub fn set_time_for_test(&self, t: Option<u32>) {
        self.now.set(t);
    }

    fn time_now(&self) -> u32 {
        self.now.get().unwrap_or_else(unix_now)
    }

    /// Increments the reference count under the lock.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }

    /// Decrements the reference count while it is above 1. At 0 or 1 the object deletes itself (the owner's `Rc` drop does this here) and 0 is returned.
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

    /// Initializes the manager once. Reads the data file when the jar is empty.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if self.cookies.borrow().is_empty() {
            self.read_cookie_data_file();
        }
        self.initialized.set(true);
        true
    }

    /// When initialized, writes the cookie data file and empties the jar.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.write_cookie_data_file();
        self.cookies.borrow_mut().clear();
        self.initialized.set(false);
        true
    }

    /// Sets whether the cookie data file is encrypted.
    pub fn set_should_encrypt_cookie_data_file(&self, b: bool) {
        self.should_encrypt.set(b);
    }

    /// Returns the path of the cookie data file.
    pub fn get_cookie_data_file_path(&self) -> String {
        self.path.borrow().clone()
    }

    /// A path different from the current one replaces it, and the file is read (reading empties the jar first). The same path does nothing. Always returns true.
    pub fn set_cookie_data_file_path(&self, path: &str) -> bool {
        if *self.path.borrow() != path {
            *self.path.borrow_mut() = path.to_string();
            self.read_cookie_data_file();
        }
        true
    }

    /// The cookies (a copy), for the tests and the HTTP code.
    pub fn cookies(&self) -> Vec<CookieData> {
        self.cookies.borrow().clone()
    }

    /// Pushes a cookie as the vector's `push_back` does (what `AddCookie` ends with).
    pub fn push_cookie(&self, c: CookieData) {
        self.cookies.borrow_mut().push(c);
    }

    /// Empties the jar. Returns true.
    pub fn remove_all_cookies(&self) -> bool {
        self.cookies.borrow_mut().clear();
        true
    }

    /// Removes every cookie whose expiry is before now, except session cookies (expiry marker 2). The rest shift down. Returns how many were removed.
    pub fn remove_expired_cookies(&self) -> u32 {
        let now = self.time_now();
        let mut c = self.cookies.borrow_mut();
        let before = c.len();
        c.retain(|k| !(k.expires < now && k.expires != SESSION_COOKIE_EXPIRES));
        (before - c.len()).trunc::<u32>()
    }

    /// Encrypts a string. Currently this is an identity copy.
    pub fn encrypt_string(input: &[u8]) -> Vec<u8> {
        input.to_vec()
    }

    /// Decrypts a string. Currently this is an identity copy.
    pub fn decrypt_string(input: &[u8]) -> Vec<u8> {
        input.to_vec()
    }

    /// Removes the cookie data file if it exists. Returns true when there is no file, otherwise the result of the removal.
    pub fn clear_cookie_data_file(&self) -> bool {
        let p = self.path.borrow().clone();
        if Path::new(&p).exists() {
            return std::fs::remove_file(&p).is_ok();
        }
        true
    }

    /// Empty text is refused. Otherwise a `CookieData` holding the text is parsed (false if parsing fails), and the result is added with the URL through the cookie overload.
    pub fn add_cookie_text(&self, text: &str, url: Option<&str>) -> bool {
        if text.is_empty() {
            return false;
        }
        let mut c = CookieData { text: text.to_string(), ..Default::default() };
        if !self.parse_cookie_text(&mut c, url) {
            return false;
        }
        self.add_cookie(&c, url)
    }

    /// Returns the index of the first stored cookie whose first pair has the same name as `c`'s, and whose domain and path also match. Byte strings are compared exactly. Returns `u32::MAX` when none matches.
    pub fn get_equivalent_cookie_data_index(&self, c: &CookieData) -> u32 {
        let jar = self.cookies.borrow();
        for (i, k) in jar.iter().enumerate() {
            if let (Some(a), Some(b)) = (k.pairs.first(), c.pairs.first())
                && a.0 == b.0
                && k.domain == c.domain
                && k.path == c.path
            {
                return i.trunc::<u32>();
            }
        }
        u32::MAX
    }

    /// The URL checks AddCookie(CookieData, url) makes (`v31 == 0` in the original): the
    /// cookie's path must be a prefix of the URL's path (and not empty); its domain at least 3
    /// characters, not ending in '.', with a '.' (a second one when it starts with '.'), found
    /// in the URL's server exactly at the end of it with no '.' of the server before that
    /// point; and the URL's port (80 when 0) among the cookie's first 16 ports unless the list
    /// is empty.
    fn url_accepts(c: &CookieData, url: &str) -> bool {
        let u = URL::from_bytes(url.as_bytes());
        let upath = u.get_absolute_path();
        let p = c.path.as_bytes();
        if p.is_empty() || !upath.starts_with(p) {
            return false;
        }
        let server = u.get_server();
        let d = c.domain.as_bytes();
        if d.len() < 3 || d[d.len() - 1] == b'.' {
            return false;
        }
        let find = |from: usize| d.iter().skip(from).position(|&x| x == b'.').map_or(usize::MAX, |i| i + from);
        if find(0) >= d.len() {
            return false;
        }
        if d[0] == b'.' && find(1) >= d.len() {
            return false;
        }
        let pos = if server.len() >= d.len() {
            server.windows(d.len()).position(|w| w == d).map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>)
        } else {
            u32::MAX
        };
        if !((pos as usize) < server.len() && pos as usize == server.len() - d.len()) {
            return false;
        }
        let first_dot = server.iter().position(|&x| x == b'.').map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
        if first_dot < pos {
            return false;
        }
        let port = u.get_port();
        let want = if port != 0 { port } else { 80 };
        match c.ports.first() {
            None | Some(0) => true,
            _ => {
                for &p in c.ports.iter().take(16) {
                    if p == 0 {
                        return false;
                    }
                    if p.cast_signed() == want {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// A cookie with no pairs is refused when its text is empty. Otherwise its text is parsed into a fresh `CookieData`, which is added in turn. A parse that yields no pair is refused rather than recursing without bound.
    /// With pairs: when a URL is given, the cookie must be accepted for it (`url_accepts`). The equivalent stored cookie is erased. A cookie that has already expired (expires <= now, other than session marker 2) is refused. At `max_cookies`, the oldest cookies are removed (4 wanted, no domain kept). The cookie is then pushed. Returns true when stored.
    pub fn add_cookie(&self, c: &CookieData, url: Option<&str>) -> bool {
        if c.pairs.is_empty() {
            if c.text.is_empty() {
                return false;
            }
            let mut n = CookieData { text: c.text.clone(), ..Default::default() };
            self.parse_cookie_text(&mut n, url);
            if n.pairs.is_empty() {
                return false;
            }
            return self.add_cookie(&n, url);
        }
        if let Some(u) = url
            && !Self::url_accepts(c, u)
        {
            return false;
        }
        let idx = self.get_equivalent_cookie_data_index(c);
        {
            let mut jar = self.cookies.borrow_mut();
            if (idx as usize) < jar.len() {
                jar.remove(idx as usize);
            }
        }
        let now = self.time_now();
        if now >= c.expires && c.expires != SESSION_COOKIE_EXPIRES {
            return false;
        }
        if self.cookies.borrow().len().trunc::<u32>() >= self.max_cookies.get() {
            self.remove_oldest_cookies(4, None);
        }
        self.cookies.borrow_mut().push(c.clone());
        true
    }

    /// Removes expired cookies first. Returns that count when it already reached `want`, when the jar is empty, or when the count is not below `min(jar size, want - removed)`.
    /// Otherwise searches for the oldest expiry (a session cookie counts as now) among cookies whose domain is not contained in `keep_domain`. All cookies are candidates when it is absent or empty. A cookie without a domain is skipped when one is given.
    /// The search never actually removes a candidate, so it would otherwise repeat forever. Instead this returns the expired count.
    pub fn remove_oldest_cookies(&self, want: u32, keep_domain: Option<&str>) -> u32 {
        let now = self.time_now();
        let removed = self.remove_expired_cookies();
        if removed >= want {
            return removed;
        }
        let jar = self.cookies.borrow();
        if jar.is_empty() {
            return removed;
        }
        let left = want - removed;
        let count = jar.len() as u64;
        let cap = if count < u64::from(left) { count.trunc::<u32>() } else { left };
        if removed >= cap || count.trunc::<u32>() == 0 {
            return removed;
        }
        let mut oldest = u32::MAX;
        for c in jar.iter().take(count.trunc::<u32>() as usize) {
            let consider = match keep_domain {
                Some(d) if !d.is_empty() => {
                    let dom = c.domain.as_bytes();
                    let pos = if dom.is_empty() {
                        0
                    } else {
                        d.as_bytes().windows(dom.len()).position(|w| w == dom).unwrap_or(u32::MAX as usize)
                    };
                    pos >= d.len()
                }
                _ => true,
            };
            if consider {
                let e = if c.expires == SESSION_COOKIE_EXPIRES { now } else { c.expires };
                if e < oldest {
                    oldest = e;
                }
            }
        }
        removed
    }

    /// Clears the cookie's pairs, comment, comment URL, domain and path. Sets version 0, expiry 2 (session), no ports, and not secure.
    /// Splits the text at ';' (quotes honoured, pieces trimmed, at most 40). Each piece is split at its first '=' into a (name, value) pair. All pieces become pairs, attributes included.
    /// Each pair is matched case-insensitively against these attributes: Comment, `CommentURL`, Domain (a leading '.' is added), Path, Secure, Version (parsed with atoi), Discard (expiry 1), Expires (parsed as a time string; 0 means now + 86400), Max-Age (now + atoi), and Port.
    /// Port is a comma-separated list of at most 16 items, and the last item is not stored. An empty value means the URL's port or 80.
    /// With no Domain, the URL's server name up to its first '.' is dropped, and the rest becomes the domain. A domain is then also appended to the text as `;  domain=...`. With no Path, it is "/" or the URL's path, appended as `; path=...`. Always returns true.
    pub fn parse_cookie_text(&self, c: &mut CookieData, url: Option<&str>) -> bool {
        let now = self.time_now();
        let u = URL::new();
        if let Some(s) = url {
            u.set_full_url(s.as_bytes(), true);
        }
        c.pairs.clear();
        c.comment.clear();
        c.comment_url.clear();
        c.domain.clear();
        c.path.clear();
        c.flags = 0;
        c.expires = SESSION_COOKIE_EXPIRES;
        c.ports.clear();
        c.secure = 0;
        let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let (n, items) = get_separated_string_list(c.text.as_bytes(), 40, true, b';', true);
        for item in items.iter().take(n as usize) {
            let (name, value) = match item.iter().position(|&x| x == b'=') {
                Some(i) => (lossy(&item[..i]), lossy(&item[i + 1..])),
                None => (lossy(item), String::new()),
            };
            c.pairs.push((name, value));
        }
        let default_expires = now.wrapping_add(86400);
        for k in 0..c.pairs.len() {
            let (name, value) = c.pairs[k].clone();
            let is = |a: &str| name.as_bytes().eq_ignore_ascii_case(a.as_bytes());
            if is("Comment") {
                c.comment = value;
            } else if is("CommentURL") {
                c.comment_url = value;
            } else if is("Domain") {
                c.domain = value;
                if !c.domain.is_empty() && !c.domain.starts_with('.') {
                    c.domain.insert(0, '.');
                }
            } else if is("Path") {
                c.path = value;
            } else if is("Secure") {
                c.secure = 1;
            } else if is("Version") {
                c.flags = c_atoi(value.as_bytes()).cast_unsigned();
            } else if is("Discard") {
                c.expires = 1;
            } else if is("Expires") {
                let t = time_string_to_seconds(value.as_bytes());
                c.expires = if t == 0 { default_expires } else { t.cast_unsigned() };
            } else if is("Max-Age") {
                c.expires = (c_atoi(value.as_bytes()).cast_unsigned()).wrapping_add(now);
            } else if is("Port") {
                let (m, parts) = get_separated_string_list(value.as_bytes(), 16, false, b',', true);
                if m == 0 {
                    let p = if url.is_none() {
                        80
                    } else {
                        let g = u.get_port();
                        if g == 0 { 80 } else { g }
                    };
                    c.ports = vec![p.cast_unsigned()];
                } else {
                    c.ports = parts.iter().take(m as usize - 1).map(|s| c_atoi(s).cast_unsigned()).collect();
                }
            }
        }
        if c.domain.is_empty() {
            if url.is_some() {
                let mut d = u.get_server();
                if !d.is_empty() && d[0] != b'.' {
                    while !d.is_empty() && d[0] != b'.' {
                        d.remove(0);
                    }
                }
                c.domain = lossy(&d);
            }
            if !c.domain.is_empty() {
                c.text.push_str(";  domain=");
                let d = c.domain.clone();
                c.text.push_str(&d);
            }
        }
        if c.path.is_empty() {
            c.path = if url.is_none() { "/".to_string() } else { lossy(&u.get_absolute_path()) };
            if !c.path.is_empty() {
                c.text.push_str("; path=");
                let p = c.path.clone();
                c.text.push_str(&p);
            }
        }
        true
    }

    /// Empties the jar. If the data file is present, reads `Admin/Binary` to decide text or binary format, then reads entries `CookieData00000` through `CookieData09999` until one is missing. Each is added as text with no URL; binary entries are decrypted first. Always returns true.
    pub fn read_cookie_data_file(&self) -> bool {
        self.cookies.borrow_mut().clear();
        let p = self.path.borrow().clone();
        if !Path::new(&p).exists() {
            return true;
        }
        let Ok(ini) = IniFile::from_file(&p) else { return true };
        let binary = ini.read_entry(ADMIN_SECTION, BINARY_KEY).is_some();
        for i in 0..10000u32 {
            let key = format!("CookieData{i:05}");
            if binary {
                let mut buf = Vec::new();
                let n = ini.read_binary_entry(DEFAULT_COOKIE_DATA_INI_FILE_SECTION, &key, 16384, &mut buf);
                if n == 0 {
                    break;
                }
                let text = Self::decrypt_string(&buf[..n as usize]);
                self.add_cookie_text(&String::from_utf8_lossy(&text), None);
            } else {
                let Some(text) = ini.read_entry(DEFAULT_COOKIE_DATA_INI_FILE_SECTION, &key) else { break };
                let text = text.to_string();
                self.add_cookie_text(&text, None);
            }
        }
        true
    }

    /// Clears the data file. If the jar has cookies, rewrites it: writes `Admin/Binary=1` when encrypting, then writes a `CookieData` entry with a five-digit index for each cookie whose expiry is after now. Session cookies are not saved. Only written entries are counted. Always returns true.
    pub fn write_cookie_data_file(&self) -> bool {
        self.clear_cookie_data_file();
        let cookies = self.cookies.borrow().clone();
        if cookies.is_empty() {
            return true;
        }
        let p = self.path.borrow().clone();
        let mut ini = IniFile::new();
        ini.set_path(&p);
        let now = self.time_now();
        if self.should_encrypt.get() {
            ini.write_entry(ADMIN_SECTION, BINARY_KEY, "1");
        }
        let mut n = 0u32;
        for c in &cookies {
            if c.expires > now {
                let key = format!("CookieData{n:05}");
                n += 1;
                if self.should_encrypt.get() {
                    let enc = Self::encrypt_string(c.text.as_bytes());
                    ini.write_binary_entry(DEFAULT_COOKIE_DATA_INI_FILE_SECTION, &key, &enc);
                } else {
                    ini.write_entry(DEFAULT_COOKIE_DATA_INI_FILE_SECTION, &key, &c.text);
                }
            }
        }
        let _ = ini.save();
        true
    }
}

/// Shuts the manager down when it is dropped.
impl Drop for CookieManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
