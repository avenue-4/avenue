//! Tokenizer for the HTML document text: `get_token`, `parse_cdata`, `split_tag` and `parse_attribute_list`, plus the static tables they look up.
//! Strings are byte buffers and positions are byte offsets.
//! Unlike the original game, [`make_upper`] only converts ASCII letters (bytes below 127), using the C locale. Bytes 127 and up are left unchanged rather than converted through Unicode case tables. Tag and attribute names in the game's
//! HTML are ASCII.

use super::shared::{html_advance, html_is_space};
use super::tables::{ESCAPES, TAG_LIST};
use framework::cast::*;

/// Token values the tokenizer itself sets.
pub mod token {
    /// No tag found (or an unknown tag name).
    pub const NONE: i32 = 0;
    /// End of the document text.
    pub const EOF: i32 = 1;
    /// `<!DOCTYPE ...>` (`TAG_LIST`).
    pub const DOCTYPE: i32 = 2;
    /// Text before the next tag (GetToken(false) with CDATA).
    pub const CDATA: i32 = 3;
}

/// cHTMLDocument: the parser state. The offsets are those of the 840-byte original.
#[derive(Default, Clone)]
pub struct HTMLDocument {
    /// The services reached through the game's global services object, the font system,
    /// the window and the WWW system.
    pub env: Option<std::rc::Rc<dyn super::elements::HtmlEnv>>,
    /// The root of the element tree, the BODY element.
    pub body: Option<super::elements::HTMLElement>,
    /// Set once initialization is done.
    pub inited: bool,
    /// Whether page layout is done.
    pub layout_done: bool,
    /// The default variable-width face and size.
    pub variable_face: Vec<u8>,
    pub variable_font_size: u32,
    /// The default fixed-width face and size.
    pub fixed_face: Vec<u8>,
    pub fixed_font_size: u32,
    /// The DOCTYPE version and language.
    pub doctype_version: Vec<u8>,
    pub doctype_language: Vec<u8>,
    /// The TITLE element.
    pub title: Vec<u8>,
    /// META elements with a CONTENT.
    pub metas: Vec<super::elements::HTMLElement>,
    /// The base URL; null until it is set.
    pub base_url: Option<Vec<u8>>,
    /// LINK elements.
    pub links: Vec<super::elements::HTMLElement>,
    /// The anchors with a NAME (element ids).
    pub anchors: Vec<u32>,
    /// OL and UL counters.
    pub ol_count: i32,
    pub ul_count: i32,
    /// The current font attributes, and the stack of saved font attributes.
    pub font: super::elements::FontAttributes,
    pub font_stack: Vec<super::elements::FontAttributes>,
    /// The current output style, and its stack.
    pub output_style: i32,
    pub style_stack: Vec<i32>,
    /// How many element parsers are running inside each other (bounded by `parser::MAX_NESTING`).
    pub nesting: u32,
    /// The font size table (7 entries).
    pub font_sizes: [u32; 7],
    /// element ids handed out (the original's pointer identity)
    pub next_id: u32,
    /// The current token is put back: the next `get_token` call returns it again.
    pub token_pushed_back: bool,
    /// The tag name of the last tag (upper case).
    pub tag: Vec<u8>,
    /// The token kind of the last `get_token` call.
    pub token: i32,
    /// The attribute text of the last tag (`parse_attribute_list` empties it).
    pub attr_text: Vec<u8>,
    /// The text before the last tag (`parse_cdata`).
    pub cdata: Vec<u8>,
    /// The attributes of the last tag, kept in insertion order: the original only looks up
    /// and erases entries, so the bucket order of the libc++ table is never observable.
    pub attributes: Vec<(Vec<u8>, Vec<u8>)>,
    /// The document text.
    pub text: Vec<u8>,
    /// The parse position in `text`.
    pub pos: u32,
}

/// `text[i]`, with the `std::string` terminator (0) at and past the end.
fn at(s: &[u8], i: u64) -> u8 {
    s.get(i.wrap::<usize>()).copied().unwrap_or(0)
}

/// libc++ `std::string::find(const char*, pos)`: npos when `pos > size`.
fn find(s: &[u8], pat: &[u8], from: usize) -> Option<usize> {
    if from > s.len() {
        return None;
    }
    s[from..].windows(pat.len()).position(|w| w == pat).map(|i| i + from)
}

/// `std::string::substr(pos, n)` as `assign(data + pos, min(size - pos, n))`.
fn substr(s: &[u8], pos: usize, n: usize) -> Vec<u8> {
    let pos = pos.min(s.len());
    s[pos..pos + n.min(s.len() - pos)].to_vec()
}

/// Upper-cases the ASCII letters in place; other bytes are left alone (see the module docs).
pub fn make_upper(s: &mut [u8]) {
    for c in s.iter_mut() {
        if *c < 127 {
            *c = c.to_ascii_uppercase();
        }
    }
}

/// Strips leading and trailing whitespace bytes in place. Leading ones are skipped with `html_advance`, then trailing ones are removed one byte at a time.
pub fn strip_white_space(s: &mut Vec<u8>) {
    if s.is_empty() {
        return;
    }
    let mut i = 0i32;
    loop {
        if !html_is_space(s, i) {
            break;
        }
        i = html_advance(s, i);
        if i.wrap::<usize>() >= s.len() {
            break;
        }
    }
    if i != 0 {
        s.drain(..(i.wrap::<usize>()).min(s.len()));
    }
    let n = s.len();
    if n == 0 {
        return;
    }
    let mut j = n.wrap::<i64>() - 1;
    for _ in 0..n {
        if !html_is_space(s, j.trunc::<i32>()) {
            return;
        }
        s.remove(j.wrap::<usize>());
        j -= 1;
    }
}

/// Splits a tag at the first whitespace byte: everything after it goes to `attr` and `tag` is cut there. Both parts are stripped and the tag is upper-cased. With no whitespace, `attr` is emptied.
pub fn split_tag(tag: &mut Vec<u8>, attr: &mut Vec<u8>) {
    let len = tag.len().trunc::<i32>();
    let mut i = 0i32;
    while i < len {
        let sp = html_is_space(tag, i);
        let n = html_advance(tag, i);
        if sp {
            *attr = substr(tag, n.wrap::<usize>(), (len - n).wrap::<usize>());
            tag.truncate(i.wrap::<usize>());
            strip_white_space(tag);
            make_upper(tag);
            strip_white_space(attr);
            return;
        }
        i = n;
    }
    attr.clear();
    strip_white_space(tag);
    make_upper(tag);
    strip_white_space(attr);
}

/// The sTagList lookup of `GetToken` (`unordered_map::find` on the tag name up to its first NUL,
/// `strlen` of the `c_str()`).
pub fn lookup_tag(name: &[u8]) -> Option<i32> {
    let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
    TAG_LIST.binary_search_by(|(k, _)| k.as_bytes().cmp(name)).ok().map(|i| TAG_LIST[i].1)
}

/// Looks up an HTML entity name (such as `amp` or `eacute`) in a table built on first use. Its Latin-1 character is converted to the framework encoding (UTF-8 on Mac). Unknown names give `?`.
pub fn get_string_for_escape(name: &[u8]) -> Vec<u8> {
    match ESCAPES.binary_search_by(|(k, _)| k.as_bytes().cmp(name)) {
        Ok(i) => {
            let c = ESCAPES[i].1 as char;
            let mut b = [0u8; 4];
            c.encode_utf8(&mut b).as_bytes().to_vec()
        }
        Err(_) => b"?".to_vec(),
    }
}

impl HTMLDocument {
    fn len(&self) -> u64 {
        self.text.len() as u64
    }

    /// Skips a `<!--` comment whose "<!--" starts at `pos - 4`: past the "-->" or to the end.
    fn skip_comment_body(&mut self) {
        let p = self.pos as usize;
        self.pos = match find(&self.text, b"-->", p) {
            Some(e) => (e + 3).trunc::<u32>(),
            None => self.text.len().trunc::<u32>(),
        };
    }

    /// Clears `cdata` and copies text up to the next tag, skipping `<!-- -->` comments. Stops at a `<` that does not start a comment. Returns true if any text was copied.
    pub fn parse_cdata(&mut self) -> bool {
        self.cdata.clear();
        let mut p = u64::from(self.pos);
        loop {
            if self.len() <= p {
                break;
            }
            // find('<', p) as `unsigned int`: npos is 0xffffffff
            let lt = self.text[p.wrap::<usize>()..]
                .iter()
                .position(|&c| c == b'<')
                .map_or(u64::from(u32::MAX), |i| i as u64 + p);
            if lt >= self.len() {
                let start = self.pos as usize;
                let tail = substr(&self.text, start, self.text.len() - start.min(self.text.len()));
                self.cdata.extend_from_slice(&tail);
                self.pos = self.text.len().trunc::<u32>();
                break;
            }
            if p != lt {
                let part = substr(&self.text, p.wrap::<usize>(), (lt - p).wrap::<usize>());
                self.cdata.extend_from_slice(&part);
                self.pos = lt.trunc::<u32>();
                p = lt;
                continue;
            }
            if self.len() - lt >= 4
                && at(&self.text, lt + 1) == b'!'
                && at(&self.text, lt + 2) == b'-'
                && at(&self.text, lt + 3) == b'-'
            {
                p = lt + 4;
                self.pos = p.trunc::<u32>();
                if self.len() <= p {
                    continue;
                }
                self.skip_comment_body();
                p = u64::from(self.pos);
                continue;
            }
            break;
        }
        !self.cdata.is_empty()
    }

    /// Returns the next token. A pushed-back token is returned again, unless `want_tag` is set and it was CDATA.
    /// Text before the next tag is token 3 when `want_tag` is not set. When `want_tag` is set, that text is dropped.
    /// `<!-- -->` comments are skipped.
    /// For a tag, sets `tag`, `attr_text` (via [`split_tag`]), the token from the tag table (0 when unknown), and the attributes (via [`parse_attribute_list`]).
    /// A `<` without a matching `>` leaves token 0 and advances the position just past the `<`.
    pub fn get_token(&mut self, want_tag: bool) {
        if self.token_pushed_back {
            self.token_pushed_back = false;
            if !want_tag || self.token != token::CDATA {
                return;
            }
        }
        self.token = token::NONE;
        loop {
            let had = self.parse_cdata();
            if !had {
                if self.len() <= u64::from(self.pos) {
                    self.token = token::EOF;
                    return;
                }
            } else if !want_tag {
                self.token = token::CDATA;
                return;
            }
            let p = u64::from(self.pos);
            if self.len().wrapping_sub(p) >= 4
                && at(&self.text, p + 1) == b'!'
                && at(&self.text, p + 2) == b'-'
                && at(&self.text, p + 3) == b'-'
            {
                self.pos += 4;
                if self.len() >= u64::from(self.pos) {
                    self.skip_comment_body();
                } else {
                    self.pos = self.text.len().trunc::<u32>();
                }
                continue;
            }
            if at(&self.text, p) == b'<' {
                break;
            }
        }
        let start = self.pos + 1;
        self.pos = start;
        let len = self.text.len().trunc::<i32>();
        let mut j = start.cast_signed();
        if j >= len {
            return;
        }
        loop {
            if at(&self.text, j.wrap::<u64>()) == b'>' {
                break;
            }
            j = html_advance(&self.text, j);
            if j >= len {
                return;
            }
        }
        self.tag = substr(&self.text, start as usize, (j.cast_unsigned() - start) as usize);
        self.pos = j.cast_unsigned() + 1;
        split_tag(&mut self.tag, &mut self.attr_text);
        if let Some(t) = lookup_tag(&self.tag) {
            self.token = t;
        }
        self.parse_attribute_list();
    }

    /// Unless the token is `!DOCTYPE`, rebuilds `attributes` from `attr_text` and empties it.
    /// A name is its first character followed by letters, `-` and `/`. An `=` (after spaces) introduces a value. A quoted value in double or single quotes ends at the closing quote; the search for it starts one character after the opening quote, so `a=""` runs on to the next quote. An unquoted value runs up to the next space.
    /// A name that starts and ends with `"` loses its second and last characters (`erase(1, 1)`). This is a known quirk, preserved as-is.
    /// Names are upper-cased. Of two equal names, the first one wins.
    pub fn parse_attribute_list(&mut self) {
        if self.token == token::DOCTYPE {
            return;
        }
        self.attributes.clear();
        strip_white_space(&mut self.attr_text);
        let s = std::mem::take(&mut self.attr_text);
        let len = s.len().trunc::<i32>();
        let mut i = 0i32;
        while i < len {
            if html_is_space(&s, i) {
                i = html_advance(&s, i);
                continue;
            }
            let start = i;
            let mut j = html_advance(&s, i);
            loop {
                let c = at(&s, j.wrap::<u64>());
                if !((c & 0xdf).wrapping_sub(65) < 26 || c == b'-' || c == b'/') {
                    break;
                }
                j = html_advance(&s, j);
                if j >= len {
                    break;
                }
            }
            let name_end = j - 1;
            while j < len && html_is_space(&s, j) {
                j = html_advance(&s, j);
            }
            let mut name;
            let mut value = Vec::new();
            if j < len && at(&s, j.wrap::<u64>()) == b'=' {
                let q = j + 1;
                let (vstart, vend, next);
                let quote = at(&s, q.wrap::<u64>());
                if quote == b'"' || quote == b'\'' {
                    vstart = j + 2;
                    let mut last = vstart;
                    let mut k;
                    loop {
                        k = html_advance(&s, last);
                        if k >= len || at(&s, k.wrap::<u64>()) == quote {
                            break;
                        }
                        last = k;
                    }
                    vend = last;
                    next = k + 1;
                } else {
                    vstart = j + 1;
                    let mut last = vstart;
                    let mut k;
                    loop {
                        k = html_advance(&s, last);
                        if k >= len || html_is_space(&s, k) {
                            break;
                        }
                        last = k;
                    }
                    vend = last;
                    next = k;
                }
                name = substr(&s, start.wrap::<usize>(), (1 - start + name_end).wrap::<usize>());
                value = substr(&s, vstart.wrap::<usize>(), (1 - vstart + vend).max(0).wrap::<usize>());
                i = next;
            } else {
                name = substr(&s, start.wrap::<usize>(), (1 - start + name_end).wrap::<usize>());
                i = j;
            }
            if name.first() == Some(&b'"') && name.last() == Some(&b'"') {
                name.remove(1.min(name.len() - 1));
                let n = name.len();
                if n > 0 {
                    name.remove(n - 1);
                }
            }
            make_upper(&mut name);
            if !name.is_empty() && !self.attributes.iter().any(|(k, _)| *k == name) {
                self.attributes.push((name, value));
            }
        }
    }

    /// Returns the value of attribute `name` (upper case) from the last tag, removing it when `erase` is set. Returns None when the attribute is absent; the caller then empties the output.
    pub fn find_attribute(&mut self, name: &str, erase: bool) -> Option<Vec<u8>> {
        let i = self.attributes.iter().position(|(k, _)| k.as_slice() == name.as_bytes())?;
        if erase { Some(self.attributes.remove(i).1) } else { Some(self.attributes[i].1.clone()) }
    }

    /// Calls `get_token(false)` until token `t` is reached. Returns false if the end of the text is hit first.
    pub fn skip_until_token(&mut self, t: i32) -> bool {
        loop {
            if self.len() <= u64::from(self.pos) {
                return false;
            }
            self.get_token(false);
            if self.token == t {
                return true;
            }
        }
    }

    /// Advances past whitespace bytes.
    pub fn skip_document_whitespace(&mut self) {
        while html_is_space(&self.text, self.pos.cast_signed()) {
            self.pos = html_advance(&self.text, self.pos.cast_signed()).cast_unsigned();
        }
    }
}
