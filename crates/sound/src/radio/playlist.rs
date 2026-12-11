//! Playlist files a radio station may contain (`*.m3u`, `*.pls`), expanded by the station into their entries' paths.
//! Open reads the whole file, turns every NUL byte except the last into a space, and keeps the result in `content`. The first line decides the format: exactly `#EXTM3U` means extended M3U, exactly `[playlist]` means PLS, and anything else is plain M3U parsed from the start of the file. Open returns the parser's result, and plain M3U always succeeds.
//! `get_line` skips spaces, tabs, newlines and carriage returns, cuts at the first newline or carriage return, and trims spaces and tabs only. An unterminated last line is returned without being consumed, so the next call returns it again.
//! Plain M3U: every line is an entry (title = file name without extension, length 0). A branch that prefixes the playlist path for lines starting with ':' and a double backslash is never reached, so it is not implemented.
//! Extended M3U: pairs `#EXTINF:<len>,<title>` with the following path line. Any other line, or an `#EXTINF` with no following line, makes the parse fail, and the station then ignores the whole playlist.
//! PLS: `FileN=` starts an entry, and optional `TitleN=` and `LengthN=` lines follow. A missing one leaves that line as the look-ahead, which also becomes the entry's title when Title is missing. `NumberOfEntries=` ends the parse, which succeeds only if the count matches the entries read so far.
//! Path resolution follows Windows-style rules: segments end at a backslash. A leading backslash (only the first character is tested) or a `X:` drive prefix replaces the base. A segment starting with '.' removes (dots − 1) segments from the base and is dropped. For paths without backslashes, a relative entry is one segment appended to the playlist's directory. A `../x.mp3` entry empties the base, so it is dropped and yields an empty path.
//! Cases that would otherwise be undefined or loop forever:
//! An empty file yields empty content.
//! Plain M3U whose last line has no terminator: that entry is pushed once. A PLS whose unterminated last line is neither `FileN=` nor `NumberOfEntries=` makes the parse fail.
//! An extended M3U whose last line is an unterminated `#EXTINF:…`, or a PLS whose last line is an unterminated `FileN=…`: a parse round that consumes nothing ends the parse (true) after its one entry.
//! Content is decoded as lossy UTF-8. Only non-UTF-8 bytes differ. Such names cannot exist on APFS, so stat and open of that entry fail either way, and entry counts and RNG use are unchanged.

use std::fs;

use crate::radio::libc::atoi;
use crate::radio::rzfs::{self, erase, find, get_path_directory, get_path_name, resize, rfind, strncpy, trim};
use framework::cast::*;

/// PlayListEntry: f0 title (EngineString), f28 path, f50 length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayListEntry {
    pub title: String,
    pub path: String,
    pub length: u32,
}

impl PlayListEntry {
    /// PlayListEntry(length, title, path).
    pub fn new(length: u32, title: &str, path: &str) -> Self {
        PlayListEntry { title: title.to_string(), path: path.to_string(), length }
    }
}

/// PlayList.
#[derive(Clone, Debug, Default)]
pub struct PlayList {
    /// f0: vector<PlayListEntry>
    pub entries: Vec<PlayListEntry>,
    /// f18: the playlist's own path.
    path: String,
    /// f40: its directory (`GetPathDirectory` of f18).
    directory: String,
    /// f68: the not yet parsed text.
    content: String,
}

impl PlayList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// Opens and parses the playlist file at `path`, returning whether parsing succeeded.
    pub fn open(&mut self, path: &str) -> bool {
        self.path = path.to_string();
        self.directory = get_path_directory(&self.path);
        // DiskFile(path).Open(read, open existing, 1), Length, Read, Close.
        let Ok(mut buf) = fs::read(path) else { return false };
        let len = buf.len();
        if len > 0 {
            for b in buf.iter_mut().take(len - 1) {
                if *b == 0 {
                    *b = b' ';
                }
            }
        }
        // Strncpy(buf, len): only the last byte can still be NUL.
        let n = if buf.last() == Some(&0) { len - 1 } else { len };
        self.content = String::from_utf8_lossy(&buf[..n]).into_owned();

        let saved = self.content.clone();
        let mut line = String::new();
        self.get_line(&mut line);
        if line == "#EXTM3U" {
            return self.parse_ext_m3u_format();
        }
        if line == "[playlist]" {
            return self.parse_pls_format();
        }
        self.content = saved;
        self.parse_m3u_format();
        true
    }

    /// _GetLine(content, out): None when only white space is left;
    /// Some(consumed) otherwise (`consumed` is false when the line had no
    /// terminator and stays in `content`).
    fn get_line(&mut self, out: &mut String) -> Option<bool> {
        let ws = b" \t\n\r";
        let nl = b"\n\r";
        let c = self.content.as_bytes();
        let start = c.iter().position(|b| !ws.contains(b))?;
        if start != 0 {
            erase(&mut self.content, 0, start.trunc::<u32>());
        }
        let consumed = if let Some(p) = self.content.as_bytes().iter().position(|b| nl.contains(b)) {
            *out = self.content.clone();
            resize(out, p);
            erase(&mut self.content, 0, p.trunc::<u32>());
            true
        } else {
            *out = self.content.clone();
            false
        };
        trim(out);
        // ConvertStringEncoding(out, -1, out): identity for UTF-8.
        Some(consumed)
    }

    /// _`ParseExtM3UFormat`.
    fn parse_ext_m3u_format(&mut self) -> bool {
        let mut last_len = usize::MAX;
        loop {
            // Unlike the original game, a round that consumes nothing stops here instead of
            // repeating forever.
            if self.content.len() == last_len {
                return true;
            }
            last_len = self.content.len();
            let mut line = String::new();
            if self.get_line(&mut line).is_none() {
                return true;
            }
            if !line.as_bytes().starts_with(b"#EXTINF:") {
                return false;
            }
            let _ = rzfs::split_token(&mut line, ":");
            let len_tok = rzfs::split_token(&mut line, ",");
            let length = atoi(&len_tok);
            let mut path = String::new();
            if self.get_line(&mut path).is_none() {
                return false;
            }
            let abs = make_absolute_path(&self.directory, &path);
            self.entries.push(PlayListEntry::new(length.cast_unsigned(), &line, &abs));
        }
    }

    /// _`ParsePLSFormat`.
    fn parse_pls_format(&mut self) -> bool {
        let mut line = String::new();
        if self.get_line(&mut line).is_none() {
            return true;
        }
        let mut count: i32 = 0;
        let mut last_len = usize::MAX;
        loop {
            // Unlike the original game, a round that consumes nothing stops here instead of
            // repeating forever.
            if self.content.len() == last_len {
                return true;
            }
            last_len = self.content.len();
            loop {
                if line.as_bytes().starts_with(b"NumberOfEntries") {
                    erase(&mut line, 0, 16);
                    return count == atoi(&line);
                }
                if line.as_bytes().starts_with(b"File") {
                    break;
                }
                match self.get_line(&mut line) {
                    None => return false,
                    // The original spins here forever (same line again).
                    Some(false)
                        if !line.as_bytes().starts_with(b"File")
                            && !line.as_bytes().starts_with(b"NumberOfEntries") =>
                    {
                        return false;
                    }
                    Some(_) => {}
                }
            }
            erase_through_equals(&mut line);
            let mut title = String::new();
            let mut tline = String::new();
            if self.get_line(&mut tline).is_none() {
                return false;
            }
            if tline.as_bytes().starts_with(b"Title") {
                erase_through_equals(&mut tline);
            } else {
                title = tline.clone();
            }
            let mut length = 0;
            if title.is_empty() {
                let mut lline = String::new();
                if self.get_line(&mut lline).is_none() {
                    return false;
                }
                if lline.as_bytes().starts_with(b"Length") {
                    erase_through_equals(&mut lline);
                } else {
                    title = lline.clone();
                }
                length = atoi(&lline);
            }
            while title.is_empty() {
                if self.get_line(&mut title).is_none() {
                    return false;
                }
                if line.as_bytes().starts_with(b"File") {
                    break;
                }
            }
            let abs = make_absolute_path(&self.directory, &line);
            self.entries.push(PlayListEntry::new(length.cast_unsigned(), &tline, &abs));
            line = title;
            count += 1;
        }
    }

    /// _`ParseM3UFormat`.
    fn parse_m3u_format(&mut self) -> bool {
        loop {
            let mut line = String::new();
            let Some(consumed) = self.get_line(&mut line) else { break };
            // `if (!line.Find(":") && !line.Find("\\\\"))`: Find returns npos
            // when absent, so this needs a line starting with both — never.
            if find(&line, ":") == 0 && find(&line, "\\\\") == 0 {
                line = format!("{}{}", self.path, line);
            }
            let name = get_path_name(&line, false);
            let abs = make_absolute_path(&self.directory, &line);
            self.entries.push(PlayListEntry::new(0, &name, &abs));
            if !consumed {
                // The original repeats this entry forever.
                break;
            }
        }
        true
    }
}

/// `s.Erase(0, s.Find("=") + 1)` with the 32-bit wrap of the binary
/// (`incl %eax`: npos + 1 = 0 erases nothing).
fn erase_through_equals(s: &mut String) {
    let p = find(s, "=").trunc::<u32>();
    erase(s, 0, p.wrapping_add(1));
}

/// `PlayList::`_MakeAbsolutePath(base, rel, out) → out.
pub fn make_absolute_path(base: &str, rel: &str) -> String {
    let mut work = rel.to_string();
    let mut out = base.to_string();
    while !work.is_empty() {
        if let Some(spec) = is_spec(&mut work) {
            out = spec;
        } else {
            add_next_path_segment(&mut work, &mut out);
        }
    }
    out
}

/// _IsSpec(work, spec): a "\…" (UNC, only one backslash tested) or "X:…"
/// prefix becomes the new base.
fn is_spec(work: &mut String) -> Option<String> {
    let start = if work.as_bytes().starts_with(b"\\") {
        2
    } else if work.len() >= 2 && work.as_bytes()[1] == b':' {
        0
    } else {
        return None;
    };
    let mut spec = String::new();
    if grab_segment(work, &mut spec, start) { Some(spec) } else { None }
}

/// _GrabSegment(src, seg, start): seg = src up to and including the first
/// '\\' at or after `start` (the whole string when there is none), removed
/// from src.
fn grab_segment(src: &mut String, seg: &mut String, start: u32) -> bool {
    let n = src.len();
    if (n.trunc::<u32>()) < start {
        return false;
    }
    let b = src.as_bytes();
    let mut q = start as usize;
    if (start as usize) < n {
        while q < n {
            if b[q] == b'\\' {
                break;
            }
            q += 1;
        }
    }
    let k = q + 1;
    *seg = strncpy(src, k);
    erase(src, 0, k.trunc::<u32>());
    true
}

/// _AddNextPathSegment(work, out).
fn add_next_path_segment(work: &mut String, out: &mut String) {
    let mut seg = String::new();
    if !grab_segment(work, &mut seg, 0) {
        return;
    }
    if seg.as_bytes().starts_with(b".") {
        let b = seg.as_bytes();
        let mut cnt: u32 =
            if b.is_empty() { u32::MAX } else { b.iter().take_while(|&&c| c == b'.').count().trunc::<u32>() };
        loop {
            cnt = cnt.wrapping_sub(1);
            if cnt == 0 {
                break;
            }
            strip_end_segment(out);
        }
    } else {
        out.push_str(&seg);
    }
}

/// _StripEndSegment(s).
fn strip_end_segment(s: &mut String) -> bool {
    if s.as_bytes().ends_with(b"\\") {
        let l = s.len() - 1;
        resize(s, l);
    }
    let pos = rfind(s, "\\").trunc::<u32>();
    if pos != 0 {
        resize(s, pos.wrapping_add(1) as usize);
    } else if s.as_bytes().first() == Some(&b'\\') {
        resize(s, 1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_path_rules() {
        // Mac playlist next to its songs.
        assert_eq!(make_absolute_path("/r/Music/", "song.mp3"), "/r/Music/song.mp3");
        assert_eq!(make_absolute_path("/r/Music/", "sub/song.mp3"), "/r/Music/sub/song.mp3");
        // "../" has no backslash: the base is emptied, the segment dropped.
        assert_eq!(make_absolute_path("/r/Music/", "../song.mp3"), "");
        // A single "./x" segment: one dot strips nothing, segment dropped.
        assert_eq!(make_absolute_path("/r/Music/", "./song.mp3"), "/r/Music/");
        // Windows playlists.
        assert_eq!(make_absolute_path("C:\\Music\\", "a\\b.mp3"), "C:\\Music\\a\\b.mp3");
        assert_eq!(make_absolute_path("C:\\Music\\Rock\\", "..\\b.mp3"), "C:\\Music\\b.mp3");
        assert_eq!(make_absolute_path("C:\\Music\\", "D:\\x\\y.mp3"), "D:\\x\\y.mp3");
        assert_eq!(make_absolute_path("C:\\Music\\", "\\\\srv\\share\\y.mp3"), "\\\\srv\\share\\y.mp3");
        // An absolute Mac path is just appended (no spec on the Mac).
        assert_eq!(make_absolute_path("/r/", "/abs/x.mp3"), "/r//abs/x.mp3");
    }
}
