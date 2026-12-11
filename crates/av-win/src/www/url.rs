//! URL parser used by the www handlers and the file loader. It covers the string constructor, the lazily run parse chain (scheme, username and password, server and port, then per-scheme parsing for HTTP, file, FTP, mailto and NNTP), the accessors, setting the full URL, and path conversion.
//! Each component is stored as bytes in a `Vec<u8>`, since a URL is not always UTF-8. The const accessors parse on demand, so the parsed state lives in a `RefCell`.

use framework::cast::*;
use std::cell::RefCell;

/// Values for the URL type field, set during scheme parsing.
pub const URL_TYPE_NONE: u32 = 0;
/// A scheme the parser does not know but that looks like one (`xyz:`).
pub const URL_TYPE_OTHER: u32 = 1;
pub const URL_TYPE_HTTP: u32 = 2;
/// Never produced: "https" matches the "http" test first (`ParseScheme` tests with `find == 0`).
pub const URL_TYPE_HTTPS: u32 = 3;
pub const URL_TYPE_FILE: u32 = 4;
pub const URL_TYPE_FTP: u32 = 5;
pub const URL_TYPE_MAILTO: u32 = 6;
pub const URL_TYPE_NNTP: u32 = 7;
pub const URL_TYPE_IRC: u32 = 8;
/// A string constructed URL with no recognised scheme.
pub const URL_TYPE_UNKNOWN: u32 = 9;

/// `std::string::find(c, from)` as the unsigned 32-bit value the original compares (npos
/// truncated), here `usize::MAX` for npos.
fn find_byte(s: &[u8], c: u8, from: usize) -> usize {
    s.iter().skip(from).position(|&b| b == c).map_or(usize::MAX, |p| p + from)
}

/// `std::string::erase(0, n)` (n clamped).
fn erase_front(s: &mut Vec<u8>, n: usize) {
    let n = n.min(s.len());
    s.drain(..n);
}

/// The parsed components of the URL.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct URLParts {
    /// Whether the components are valid for `full`.
    pub parsed: bool,
    /// The URL type.
    pub url_type: u32,
    /// The whole URL as a string.
    pub full: Vec<u8>,
    pub scheme: Vec<u8>,
    pub username: Vec<u8>,
    pub password: Vec<u8>,
    pub server: Vec<u8>,
    pub path: Vec<u8>,
    pub params: Vec<u8>,
    pub query: Vec<u8>,
    pub fragment: Vec<u8>,
    pub port: i32,
}

/// URL.
#[derive(Debug)]
pub struct URL {
    /// Set by the string constructor; the scheme-less guesses of `ParseScheme` (www., ftp.,
    /// ...) only run while it is clear.
    pub from_string: bool,
    parts: RefCell<URLParts>,
}

impl Default for URL {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for URL {
    fn clone(&self) -> Self {
        URL { from_string: self.from_string, parts: RefCell::new(self.parts.borrow().clone()) }
    }
}

impl URL {
    /// Creates an empty URL: every component is empty and nothing has been parsed yet.
    pub fn new() -> Self {
        URL { from_string: false, parts: RefCell::new(URLParts::default()) }
    }

    /// Creates a URL from a string. The first flag is set and the second cleared. The string is stored unparsed, and parsing happens when a getter needs it.
    // Callers use the inherent constructor; `FromStr` would need an error type for a parse that cannot fail.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }

    pub fn from_bytes(s: &[u8]) -> Self {
        let parts = URLParts { full: s.to_vec(), ..URLParts::default() };
        URL { from_string: true, parts: RefCell::new(parts) }
    }

    /// Copies the flags, type, every component and the port from another URL.
    pub fn assign(&mut self, other: &URL) {
        self.from_string = other.from_string;
        *self.parts.borrow_mut() = other.parts.borrow().clone();
    }

    /// The parse the `const` getters do when `f1` is clear: `ParseURL` on a copy of the full
    /// string (the copy is what the parsers consume).
    fn ensure_parsed(&self) {
        if self.parts.borrow().parsed {
            return;
        }
        let copy = self.parts.borrow().full.clone();
        self.parse_url(copy);
    }

    /// Returns the URL type.
    pub fn get_url_type(&self) -> u32 {
        self.ensure_parsed();
        self.parts.borrow().url_type
    }

    /// Returns the full URL string.
    pub fn get_full_url(&self) -> Vec<u8> {
        self.parts.borrow().full.clone()
    }

    /// Returns the scheme.
    pub fn get_scheme(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().scheme.clone()
    }

    /// Returns the username.
    pub fn get_username(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().username.clone()
    }

    /// Returns the password.
    pub fn get_password(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().password.clone()
    }

    /// Returns the server.
    pub fn get_server(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().server.clone()
    }

    /// Returns the absolute path.
    pub fn get_absolute_path(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().path.clone()
    }

    /// Returns the parameters.
    pub fn get_parameters(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().params.clone()
    }

    /// Returns the query.
    pub fn get_query(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().query.clone()
    }

    /// Returns the fragment.
    pub fn get_fragment(&self) -> Vec<u8> {
        self.ensure_parsed();
        self.parts.borrow().fragment.clone()
    }

    /// Returns the stored port without parsing.
    pub fn get_port(&self) -> i32 {
        self.parts.borrow().port
    }

    /// Sets the full URL string. With `reset` the parsed state is cleared so the string is parsed again.
    pub fn set_full_url(&self, s: &[u8], reset: bool) {
        let mut p = self.parts.borrow_mut();
        if reset {
            p.parsed = false;
        }
        p.full = s.to_vec();
    }

    /// Parsed flag, for the tests and for `ChangeURL`.
    pub fn is_parsed(&self) -> bool {
        self.parts.borrow().parsed
    }

    /// Copy of every component, for `ChangeURL` and the tests.
    pub fn parts(&self) -> URLParts {
        self.parts.borrow().clone()
    }

    /// Replaces every component (`ChangeURL`'s stores into the members).
    pub fn set_parts(&self, p: URLParts) {
        *self.parts.borrow_mut() = p;
    }

    /// Clears the parsed state, type, port, full URL, scheme, password, server and path, then sets the URL from `s`. With no base, or an empty base URL, the string becomes the full URL and is parsed on a copy, returning that result.
    /// With a base, an empty string takes the base's full URL. A string with its own scheme is complete and stays unparsed. Otherwise it is merged with the base: scheme, server, username, password and port come from the base. Path, parameters, query and fragment come from the base only where the string's are empty. A relative path is joined to the base directory and canonicalized. The result is rebuilt from components and assigned to this URL.
    pub fn change_url(&mut self, s: &[u8], base: Option<&URL>) -> bool {
        {
            let mut p = self.parts.borrow_mut();
            p.parsed = false;
            p.url_type = 0;
            p.port = 0;
            p.full.clear();
            p.scheme.clear();
            p.password.clear();
            p.server.clear();
            p.path.clear();
        }
        let base_full = base.map(URL::get_full_url).unwrap_or_default();
        match base {
            Some(_) if !base_full.is_empty() => {}
            _ => {
                self.parts.borrow_mut().full = s.to_vec();
                return self.parse_url(s.to_vec());
            }
        }
        if s.is_empty() {
            self.parts.borrow_mut().full = base_full;
            return true;
        }
        let a = URL::from_bytes(s);
        a.parse_url(s.to_vec());
        let b = URL::from_bytes(&base_full);
        b.parse_url(base_full.clone());
        if !a.get_scheme().is_empty() {
            self.parts.borrow_mut().full = s.to_vec();
            return true;
        }
        let set = |f: &dyn Fn(&mut URLParts)| {
            let mut p = a.parts();
            f(&mut p);
            a.set_parts(p);
        };
        let v = b.get_scheme();
        set(&|p| p.scheme = v.clone());
        if a.get_server().is_empty() {
            let v = b.get_server();
            set(&|p| p.server = v.clone());
        }
        if a.get_username().is_empty() {
            let v = b.get_username();
            set(&|p| p.username = v.clone());
        }
        if a.get_password().is_empty() {
            let v = b.get_password();
            set(&|p| p.password = v.clone());
        }
        if a.parts().port == 0 {
            let v = b.parts().port;
            set(&|p| p.port = v);
        }
        let path = a.get_absolute_path();
        if path.is_empty() {
            let v = b.get_absolute_path();
            set(&|p| p.path = v.clone());
            if a.get_parameters().is_empty() {
                let v = b.get_parameters();
                set(&|p| p.params = v.clone());
                if a.get_query().is_empty() {
                    let v = b.get_query();
                    set(&|p| p.query = v.clone());
                    if a.get_fragment().is_empty() {
                        let v = b.get_fragment();
                        set(&|p| p.fragment = v.clone());
                    }
                }
            }
        } else if path[0] != b'/' {
            let mut joined = b.get_absolute_path();
            // rfind('/'): keep up to and including the last slash (npos erases nothing).
            if let Some(i) = joined.iter().rposition(|&c| c == b'/') {
                joined.truncate(i + 1);
            }
            joined.extend_from_slice(&a.get_absolute_path());
            Self::canonicalize_path(&mut joined);
            set(&|p| p.path = joined.clone());
        }
        a.make_url_string_from_components();
        self.assign(&a);
        true
    }

    /// Resolves `.` and `..` segments in a path in place. Removes `./` segments (a `.` preceded by another `.` is not matched, and each search starts one past the previous match), a trailing `.` after a '/' or on its own, each `x/../`, and a trailing `x/..`. Always returns true.
    pub fn canonicalize_path(s: &mut Vec<u8>) -> bool {
        fn find2(s: &[u8], pat: &[u8], from: usize) -> usize {
            if from > s.len() || s.len() - from < pat.len() {
                return usize::MAX;
            }
            s[from..].windows(pat.len()).position(|w| w == pat).map_or(usize::MAX, |i| i + from)
        }
        let erase = |s: &mut Vec<u8>, at: usize, n: usize| {
            if at < s.len() {
                let e = at.saturating_add(n).min(s.len());
                s.drain(at..e);
            }
        };
        if !s.is_empty() {
            let mut pos = 0usize;
            loop {
                let hit;
                loop {
                    let h = find2(s, b"./", pos);
                    if h >= s.len() {
                        hit = None;
                        break;
                    }
                    pos = h + 1;
                    if h == 0 || s[h - 1] != b'.' {
                        hit = Some(h);
                        break;
                    }
                }
                match hit {
                    None => break,
                    Some(h) => erase(s, h, 2),
                }
            }
        }
        if !s.is_empty() && *s.last().unwrap() == b'.' && (s.len() == 1 || s[s.len() - 2] == b'/') {
            let n = s.len();
            erase(s, n - 1, 1);
        }
        if s.len() >= 4 {
            loop {
                let h = find2(s, b"/../", 0);
                if h >= s.len() {
                    break;
                }
                if h == 0 {
                    erase(s, 0, 3);
                } else {
                    let mut start = h;
                    let mut i = h - 1;
                    loop {
                        if s[i] == b'/' {
                            break;
                        }
                        start -= 1;
                        if start == 0 {
                            break;
                        }
                        i -= 1;
                    }
                    erase(s, start, h + 4 - start);
                }
            }
        }
        if s.len() >= 4 {
            let n = s.len();
            let last = n - 3;
            if s.iter().rposition(|&c| c == b'/') != Some(last) || s[n - 2] != b'.' || s[n - 1] != b'.' {
                return true;
            }
            let mut i = last - 1;
            let mut c = last;
            while c != 0 {
                if s[i] == b'/' {
                    break;
                }
                i = i.wrapping_sub(1);
                c -= 1;
            }
            erase(s, c, last + 3 - c);
        }
        true
    }

    /// Rebuilds the full URL from the components, parsing first if needed. It writes `scheme:`, then `//` (except for mailto), then the username. When a password exists, a ':' and the username again are appended, not the password. An '@' follows when a username or password exists, then the server, then ':port' when the port is non-zero, then path, parameters, query and fragment. Always returns true.
    pub fn make_url_string_from_components(&self) -> bool {
        if !self.parts.borrow().parsed {
            let copy = self.parts.borrow().full.clone();
            self.parse_url(copy);
        }
        let mut p = self.parts.borrow_mut();
        let mut f = p.scheme.clone();
        f.push(b':');
        if p.url_type != URL_TYPE_MAILTO {
            f.extend_from_slice(b"//");
        }
        if !p.username.is_empty() || !p.password.is_empty() {
            f.extend_from_slice(&p.username);
            if !p.password.is_empty() {
                f.push(b':');
                f.extend_from_slice(&p.username);
            }
            f.push(b'@');
        }
        f.extend_from_slice(&p.server);
        if p.port != 0 {
            f.extend_from_slice(format!(":{}", p.port.cast_unsigned()).as_bytes());
        }
        f.extend_from_slice(&p.path);
        f.extend_from_slice(&p.params);
        f.extend_from_slice(&p.query);
        f.extend_from_slice(&p.fragment);
        p.full = f;
        true
    }

    /// Parses the working copy `s` of the full URL, consuming it, and records the result in the parsed flag.
    pub fn parse_url(&self, mut s: Vec<u8>) -> bool {
        {
            let mut p = self.parts.borrow_mut();
            p.url_type = 0;
            p.scheme.clear();
            p.username.clear();
            p.password.clear();
            p.server.clear();
            p.path.clear();
            p.params.clear();
            p.query.clear();
            p.fragment.clear();
            p.port = 0;
        }
        self.parse_scheme(&mut s);
        let ty = self.parts.borrow().url_type;
        let ok = match ty {
            URL_TYPE_HTTP | URL_TYPE_HTTPS | URL_TYPE_IRC | URL_TYPE_UNKNOWN => {
                if ty != URL_TYPE_UNKNOWN {
                    self.parse_username_and_password(&mut s);
                }
                self.parse_server_and_port(&mut s);
                self.parse_url_http(&mut s);
                true
            }
            URL_TYPE_OTHER => {
                let mut p = self.parts.borrow_mut();
                p.path = std::mem::take(&mut s);
                true
            }
            URL_TYPE_FILE => {
                self.parse_server_and_port(&mut s);
                self.parse_url_file(&mut s);
                true
            }
            URL_TYPE_FTP => {
                self.parse_username_and_password(&mut s);
                self.parse_server_and_port(&mut s);
                self.parse_url_ftp(&mut s);
                true
            }
            URL_TYPE_MAILTO => self.parse_url_mailto(&mut s),
            URL_TYPE_NNTP => self.parse_url_nntp(&mut s),
            _ => false,
        };
        self.parts.borrow_mut().parsed = ok;
        ok
    }

    /// Parses the scheme from `s` and consumes it. A leading 'URL:' or 'url:' is stripped. A 'mailto:' prefix sets the scheme to 'mailto', leaves the type at 0 and returns early. A 'scheme://' prefix sets the lower-cased scheme and leaves the string starting with '//'. The type then comes from the scheme: http, https, file, ftp, mailto, news, nntp or irc.
    /// With no scheme and `from_string` clear, 'www.', 'ftp.', 'news.', 'nntp.' and 'irc.' prefixes guess the scheme, and '//' is inserted. With `from_string` set, the type is 9, or 1 when the text before the first ':' is a plausible scheme (letters, digits, '+', '.', '-').
    pub fn parse_scheme(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.url_type = 0;
        p.scheme.clear();
        if s.starts_with(b"URL:") || s.starts_with(b"url:") {
            erase_front(s, 4);
        }
        if s.starts_with(b"mailto:") {
            p.scheme = s[..6].to_vec();
            erase_front(s, 7);
            return true;
        }
        // find("://"): ':' followed by "//"
        let idx = s.windows(3).position(|w| w == b"://").unwrap_or(usize::MAX);
        if idx < s.len() {
            if idx != 0 {
                p.scheme = s[..idx].iter().map(u8::to_ascii_lowercase).collect();
            }
            erase_front(s, idx + 1);
        }
        if !p.scheme.is_empty() {
            let sc = p.scheme.clone();
            let ty = if sc.starts_with(b"http") {
                URL_TYPE_HTTP
            } else if sc.starts_with(b"file") {
                URL_TYPE_FILE
            } else if sc.starts_with(b"ftp") {
                URL_TYPE_FTP
            } else if sc.starts_with(b"mailto") {
                URL_TYPE_MAILTO
            } else if sc.starts_with(b"news") || sc.starts_with(b"nntp") {
                URL_TYPE_NNTP
            } else if sc.starts_with(b"irc") {
                URL_TYPE_IRC
            } else {
                0
            };
            p.url_type = ty;
        }
        if p.url_type != 0 {
            return true;
        }
        if !self.from_string {
            let guess = if s.starts_with(b"www.") {
                URL_TYPE_HTTP
            } else if s.starts_with(b"ftp.") {
                URL_TYPE_FTP
            } else if s.starts_with(b"news.") || s.starts_with(b"nntp.") {
                URL_TYPE_NNTP
            } else if s.starts_with(b"irc.") {
                URL_TYPE_IRC
            } else {
                0
            };
            if guess != 0 {
                p.url_type = guess;
            }
            s.splice(0..0, *b"//");
            return true;
        }
        p.url_type = URL_TYPE_UNKNOWN;
        let c = find_byte(s, b':', 0);
        if c == 0 || c >= s.len() {
            return true;
        }
        if s[..c].iter().all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'.' || b == b'-') {
            p.url_type = URL_TYPE_OTHER;
            p.scheme = s[..c].to_vec();
            erase_front(s, c + 1);
        }
        true
    }

    /// When `s` starts with '//', the text before the first '@' becomes the username and is removed with the '@'. The search starts from the beginning, so the '//' is part of that text. A ':' inside it splits off the password.
    pub fn parse_username_and_password(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.username.clear();
        p.password.clear();
        if !s.starts_with(b"//") {
            return true;
        }
        let at = find_byte(s, b'@', 0);
        if at >= s.len() {
            return true;
        }
        p.username = s[..at].to_vec();
        erase_front(s, at + 1);
        let colon = find_byte(&p.username, b':', 0);
        if colon >= p.username.len() {
            return true;
        }
        p.password = p.username[colon + 1..].to_vec();
        p.username.truncate(colon);
        true
    }

    /// Parses the server and optional port from `s`.
    pub fn parse_server_and_port(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.server.clear();
        p.port = 0;
        if !s.starts_with(b"//") {
            return true;
        }
        erase_front(s, 2);
        let len = s.len();
        if p.url_type == URL_TYPE_FILE {
            return true;
        }
        let colon = find_byte(s, b':', 0);
        let slash = find_byte(s, b'/', 0);
        let end = if slash < colon { len } else { colon };

        let erase_n = if end < len {
            // up to 15 digits after the ':'
            let mut buf: Vec<u8> = Vec::new();
            let mut j = 0usize;
            while end + j + 1 < len {
                let ch = s[end + 1 + j];
                if !ch.is_ascii_digit() {
                    break;
                }
                if j <= 14 {
                    buf.push(ch);
                }
                j += 1;
            }
            if !buf.is_empty() {
                p.port = std::str::from_utf8(&buf).ok().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0).trunc::<i32>();
            }
            p.server = s[..end].to_vec();
            end + 1 + j
        } else if slash < len {
            p.server = s[..slash].to_vec();
            slash
        } else {
            if p.url_type & !1 == URL_TYPE_HTTP {
                for delim in *b";?#" {
                    if p.server.is_empty() {
                        let d = find_byte(s, delim, 0);
                        if d < s.len() {
                            p.server = s[..d].to_vec();
                            erase_front(s, d);
                        }
                    }
                }
            }
            if !p.server.is_empty() {
                return true;
            }
            p.server = s.clone();
            usize::MAX
        };
        erase_front(s, erase_n);
        true
    }

    /// Parses an HTTP-style remainder: the path, then ';parameters', '?query' and '#fragment', each keeping its delimiter. An empty remainder gives the path '/' unless the type is 9. Leaves `s` empty.
    pub fn parse_url_http(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.path.clear();
        p.params.clear();
        p.query.clear();
        p.fragment.clear();
        if s.is_empty() {
            if p.url_type != URL_TYPE_UNKNOWN {
                p.path = b"/".to_vec();
            }
        } else {
            let len = s.len();
            let semi = find_byte(s, b';', 0);
            let q = find_byte(s, b'?', 0);
            let h = find_byte(s, b'#', 0);
            if semi < h && semi < q && semi < len {
                let mut end = q;
                if end >= len {
                    end = if h >= len { len } else { h };
                }
                if p.path.is_empty() {
                    p.path = s[..semi].to_vec();
                }
                p.params = s[semi..end].to_vec();
                erase_front(s, end);
            }
            let len = s.len();
            let q = find_byte(s, b'?', 0);
            let mut h = find_byte(s, b'#', 0);
            if q < h && q < len {
                if h >= len {
                    h = len;
                }
                if p.path.is_empty() {
                    p.path = s[..q].to_vec();
                }
                p.query = s[q..h].to_vec();
                erase_front(s, h);
            }
            let len = s.len();
            let h = find_byte(s, b'#', 0);
            if h < len {
                if p.path.is_empty() {
                    p.path = s[..h].to_vec();
                }
                p.fragment = s[h..].to_vec();
                s.clear();
            }
            if p.path.is_empty() {
                p.path = s.clone();
            }
        }
        s.clear();
        true
    }

    /// Parses a file URL. The server 'localhost' is dropped, and the whole remainder is the path.
    pub fn parse_url_file(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        if p.server == b"localhost" {
            p.server.clear();
        }
        p.params.clear();
        p.query.clear();
        p.fragment.clear();
        p.path = std::mem::take(s);
        true
    }

    /// Parses an FTP remainder: the path runs up to ';', then the parameters follow. An empty remainder leaves the path empty. The working string is set to '/' and immediately erased, so '/' never reaches the path.
    pub fn parse_url_ftp(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.path.clear();
        p.params.clear();
        p.query.clear();
        p.fragment.clear();
        if !s.is_empty() {
            let semi = find_byte(s, b';', 0);
            if semi < s.len() {
                p.path = s[..semi].to_vec();
                p.params = s[semi..].to_vec();
            } else {
                p.path = s.clone();
            }
        }
        s.clear();
        true
    }

    /// Parses a mailto remainder: the whole remainder is the path. Returns true when it is non-empty.
    pub fn parse_url_mailto(&self, s: &mut Vec<u8>) -> bool {
        let mut p = self.parts.borrow_mut();
        p.path.clear();
        p.params.clear();
        p.query.clear();
        p.fragment.clear();
        p.path = std::mem::take(s);
        !p.path.is_empty()
    }

    /// Parses an NNTP remainder the same way as mailto.
    pub fn parse_url_nntp(&self, s: &mut Vec<u8>) -> bool {
        self.parse_url_mailto(s)
    }

    /// Returns the local, decoded form of a URL path.
    pub fn convert_path_from_url_to_local_form(path: &[u8]) -> Vec<u8> {
        Self::convert_path_from_encoded_form(path)
    }

    /// Decodes percent-escapes. '%XY' becomes the byte XY. A '%' whose next two characters are not both ASCII hex digits becomes a space. A '%' with fewer than two characters after it is copied unchanged.
    pub fn convert_path_from_encoded_form(path: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(path.len());
        let n = path.len();
        let mut i = 0usize;
        while i < n {
            if path[i] == b'%' && i + 2 < n {
                let (a, b) = (path[i + 1], path[i + 2]);
                let v =
                    if a.is_ascii_hexdigit() && b.is_ascii_hexdigit() { (hex_val(a) << 4) | hex_val(b) } else { b' ' };
                out.push(v);
                i += 3;
            } else {
                out.push(path[i]);
                i += 1;
            }
        }
        out
    }
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c - b'A' + 10,
    }
}

#[cfg(test)]
mod tests;
