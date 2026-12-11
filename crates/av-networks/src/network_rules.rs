//! FileTokenizer, TileEvaluator, TileInfo, TileNeighborhoodBase, TileRule, tCompactNeighborInfo: port of the original game module (sheet R4-O0-06).
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;

/// X offset of each meta position: 25 entries, then zeros, 32 bytes in total.
pub const RELATIVE_X_FOR_META_POS: [i8; 32] =
    [0, -1, -1, 0, 1, 1, 1, 0, -1, -2, -2, -2, -1, 0, 1, 2, 2, 2, 2, 2, 1, 0, -1, -2, -2, 0, 0, 0, 0, 0, 0, 0];
/// Z offset of each meta position, the counterpart of the X table.
pub const RELATIVE_Z_FOR_META_POS: [i8; 32] =
    [0, 0, -1, -1, -1, 0, 1, 1, 1, 0, -1, -2, -2, -2, -2, -2, -1, 0, 1, 2, 2, 2, 2, 2, 1, 0, 0, 0, 0, 0, 0, 0];
/// Rotation result for each flip and rotation pair, indexed flat as `[flip * 4 + rotation]`.
pub const K_RESULT_ROTATION: [u8; 16] = [0, 3, 2, 1, 1, 0, 3, 2, 2, 1, 0, 3, 3, 2, 1, 0];

/// The piece id, the meta position (0 = the cell itself, 1..8 the ring of radius 1,
/// 9..24 the ring of radius 2), and the rotation (bits 0..6) and the flip (bit 7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct TileInfo {
    pub id: u32,
    pub meta: u8,
    pub rotation: u8,
}

impl TileInfo {
    /// Static. The tables are indexed without a bound check, so `meta` must be below 32.
    pub fn convert_meta_to_relative_pos(meta: u8, x: &mut i8, z: &mut i8) {
        *x = RELATIVE_X_FOR_META_POS[meta as usize];
        *z = RELATIVE_Z_FOR_META_POS[meta as usize];
    }

    /// The cell of this meta position around (x, z), with sign-extended offsets and u32 sums.
    pub fn get_cell(&self, x: u32, z: u32, out_x: &mut u32, out_z: &mut u32) {
        let m = self.meta as usize;
        *out_x = (i32::from(RELATIVE_X_FOR_META_POS[m]).cast_unsigned()).wrapping_add(x);
        *out_z = (i32::from(RELATIVE_Z_FOR_META_POS[m]).cast_unsigned()).wrapping_add(z);
    }

    /// The meta position turns by 2 steps per rotation in ring 1 and by 4 in ring 2. Uses C-style `%`, so a negative rotation keeps the sign of the remainder. Unflipped rotations add mod 4; flipped ones go through the rotation table.
    pub fn get_rotational_equivalent(&self, rot: i32, out: &mut TileInfo) {
        let m = self.meta;
        let meta_val = i32::from(m);
        let meta = if meta_val == 0 {
            0
        } else if m <= 8 {
            (meta_val.wrapping_add(rot.wrapping_mul(2)).wrapping_sub(1).wrapping_rem(8) + 1).trunc::<u8>()
        } else if m <= 24 {
            (meta_val.wrapping_add(rot.wrapping_mul(4)).wrapping_sub(9).wrapping_rem(16) + 9).trunc::<u8>()
        } else {
            m
        };
        out.meta = meta;
        out.id = self.id;
        let r = self.rotation & 0x7f;
        let flip = self.rotation & 0x80;
        let new_rot = if flip == 0 {
            (i32::from(r)).wrapping_add(rot).wrapping_rem(4).trunc::<u8>()
        } else {
            K_RESULT_ROTATION[(r as usize) * 4 + rot.wrap::<usize>()]
        };
        out.rotation = new_rot | flip;
    }

    /// Reads four tokens: the meta position (parsed with `atoi`), the id (converted to a pointer-sized unsigned value), the rotation (`atoi`) and the flip (`atoi != 0`, stored in bit 7). Always returns true. A missing token reads as "" here rather than failing.
    pub fn read(&mut self, tok: &mut FileTokenizer) -> bool {
        let t = tok.get_token().unwrap_or_default();
        self.meta = c_atoi(t.as_bytes()).trunc::<u8>();
        let t = tok.get_token().unwrap_or_default();
        self.id = av_win::controls::grid::script::convert_to_uint_ptr_a(t.as_bytes()).trunc::<u32>();
        let t = tok.get_token().unwrap_or_default();
        self.rotation = c_atoi(t.as_bytes()).trunc::<u8>();
        let t = tok.get_token().unwrap_or_default();
        let flip = c_atoi(t.as_bytes()) != 0;
        self.rotation |= (u8::from(flip)) << 7;
        true
    }
}

/// libc `atoi` as Darwin does it (`(int)strtol(s, 0, 10)`): leading spaces, a sign, digits; the
/// long saturates and is truncated to int.
pub fn c_atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let neg = i < s.len() && s[i] == b'-';
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
        i += 1;
    }
    let mut v: i64 = 0;
    let mut over = false;
    while i < s.len() && s[i].is_ascii_digit() {
        match v.checked_mul(10).and_then(|x| x.checked_add(i64::from(s[i] - b'0'))) {
            Some(n) => v = n,
            None => over = true,
        }
        i += 1;
    }
    let l = if over {
        if neg { i64::MIN } else { i64::MAX }
    } else if neg {
        -v
    } else {
        v
    };
    l.trunc::<i32>()
}

/// The file operations this file calls on the resource file. Unlike the original game, the
/// av_iface crate has no file-interface trait yet, so the operations live here until it does.
/// The file object comes from `GetResourceAsFile` as `dyn Any` (see `init`).
pub trait ResourceFile {
    fn open(&self, access: i32, creation: i32, share: i32) -> bool;
    fn is_open(&self) -> bool;
    fn position(&self) -> u32;
    fn length(&self) -> u32;
    fn seek_to_relative_position(&self, delta: i32) -> u32;
    fn seek_to_position(&self, pos: u32) -> u32;
    fn read(&self, buf: &mut [u8]) -> bool;
}

/// Shared handle to a resource file as handed out by the resource lookup.
pub struct FileOf(pub Rc<dyn framework::file::FileInterface>);

impl ResourceFile for FileOf {
    framework::delegate! { to self.0;
        fn open(&self, access: i32, creation: i32, share: i32) -> bool;
        fn is_open(&self) -> bool;
    }
    fn position(&self) -> u32 {
        self.0.position().cast_unsigned()
    }
    fn length(&self) -> u32 {
        self.0.length()
    }
    fn seek_to_relative_position(&self, delta: i32) -> u32 {
        self.0.seek_to_relative_position(delta).cast_unsigned()
    }
    fn seek_to_position(&self, pos: u32) -> u32 {
        self.0.seek_to_position(pos).cast_unsigned()
    }
    fn read(&self, buf: &mut [u8]) -> bool {
        self.0.read(buf)
    }
}

/// Empties `line`, opens the file if needed, then reads 128-byte chunks from the current position up to the length. At the first CR or LF it seeks just past it, reads one more byte and seeks back unless that byte is the other newline character (CRLF and LFCR count as one). The text before the newline is the line. Returns true when a chunk was read, including a last line without a newline.
pub fn read_line(file: &dyn ResourceFile, line: &mut EngineString) -> bool {
    let was_open = file.is_open();
    *line = EngineString::from_str("");
    if !was_open && !file.open(1, 2, 1) {
        return false;
    }
    let mut pos = file.position();
    let len = file.length();
    if len.cast_signed() <= pos.cast_signed() {
        return false;
    }
    let mut left = (len.cast_signed()).wrapping_sub(pos.cast_signed());
    let mut text: Vec<u8> = Vec::new();
    let mut ok = false;
    let mut buf = [0u8; 144];
    while left != 0 {
        let n = (if left < 129 { left } else { 128 }).wrap::<usize>();
        if !file.read(&mut buf[..n]) {
            break;
        }
        let mut i = 0usize;
        let mut newline = false;
        while i < n {
            let c = buf[i];
            if c == 13 || c == 10 {
                file.seek_to_position(pos.wrapping_add(i.trunc::<u32>()).wrapping_add(1));
                let mut next = [0u8; 2];
                if file.read(&mut next[..1]) {
                    let pair = (next[0] == 13 || next[0] == 10) && next[0] != c;
                    if !pair {
                        file.seek_to_relative_position(-1);
                    }
                }
                newline = true;
                break;
            }
            i += 1;
        }
        text.extend_from_slice(&buf[..i]);
        ok = true;
        if newline {
            break;
        }
        pos = file.position();
        left -= n.trunc::<i32>();
    }
    // Converts the text to a string, then stores it in `line`. Unlike the original game, the string
    // holds UTF-8, so bytes that are not valid become U+FFFD.
    *line = EngineString::from_str(&String::from_utf8_lossy(&text));
    ok
}

/// `FileTokenizer`: comma separated tokens of a text resource, `;` comment lines skipped.
#[derive(Default)]
pub struct FileTokenizer {
    /// Whether initialization succeeded.
    pub initialized: bool,
    /// The resource file.
    pub file: Option<Rc<dyn ResourceFile>>,
    /// The result of `GetResourceAsFile`.
    pub got_resource_as_file: bool,
    /// The rest of the current line (a `,` appended after each read).
    pub line: String,
    /// The last token.
    pub token: String,
    /// End of file.
    pub eof: bool,
    /// The last token is handed out again by the next `GetToken`.
    pub pushed_back: bool,
}

impl FileTokenizer {
    /// Returns false when already initialized. Otherwise looks up the resource as a file with the flag `false`. On failure the file is dropped and the handle cleared.
    pub fn init(&mut self, key: &PersistResourceKey) -> bool {
        if self.initialized {
            return false;
        }
        self.file = None;
        self.got_resource_as_file = false;
        self.eof = false;
        self.pushed_back = false;
        // SEAM fixed: the legacy `dyn Any` holds an `Rc<dyn IniFileSource>`, never the
        // `FileHandle` this read it as, so every rule file read as empty; the typed FileInterface is
        // what the original's `FileInterface*` out is
        let file = ::av_lib::utility::get_resource_file(key, false);
        let got = file.is_some();
        self.got_resource_as_file = got;
        if got {
            self.file = file.map(|f| Rc::new(FileOf(f)) as Rc<dyn ResourceFile>);
        }
        self.initialized = got;
        got
    }

    /// The pushed-back token, or the next non-empty token of `line`; an empty line pulls the next one that is not a `;` comment (with `,` appended). None at the end of the file.
    pub fn get_token(&mut self) -> Option<String> {
        if self.pushed_back {
            self.pushed_back = false;
            return Some(self.token.clone());
        }
        while !self.eof {
            if self.line.is_empty() {
                let mut hit_end = false;
                let mut split_now = false;
                loop {
                    let mut l = EngineString::from_str("");
                    let got = match &self.file {
                        Some(f) => read_line(&**f, &mut l),
                        // A null FileInterface* is a crash in the original.
                        None => false,
                    };
                    self.line = l.as_str().to_string();
                    self.eof = !got;
                    if !got {
                        hit_end = true;
                    }
                    if !self.line.is_empty() && !self.line.starts_with(';') {
                        break;
                    }
                    if !hit_end {
                        continue;
                    }
                    if self.eof {
                        return None;
                    }
                    split_now = true;
                    break;
                }
                if !split_now {
                    self.line.push(',');
                    if self.eof {
                        return None;
                    }
                }
            }
            // Splits the next token off `line` at `,`.
            self.token = av_win::controls::file_browser::props::split_token(&mut self.line, ",");
            if !self.token.is_empty() {
                return Some(self.token.clone());
            }
        }
        None
    }
}

// Releases the file when initialized, then frees both strings (the drop of the fields).

/// The meta position of a relative cell, 5x5 indexed `12 + 5*z + x`.
pub const META_FOR_RELATIVE_POS: [u8; 25] =
    [11, 12, 13, 14, 15, 10, 2, 3, 4, 16, 9, 1, 0, 5, 17, 24, 8, 7, 6, 18, 23, 22, 21, 20, 19];

/// The meta position mirrored in x: `sMetaForRelativePos[z][-x]`. Unlike the original game, a meta
/// of 32 or more reads past the 32-byte tables, into the bytes that follow them in the binary's
/// constant data. The files only use 0..24, so here such a meta reads as offset 0 (the cell
/// itself).
fn mirror_meta(meta: u8) -> u8 {
    let x = RELATIVE_X_FOR_META_POS.get(meta as usize).copied().unwrap_or(0);
    let z = RELATIVE_Z_FOR_META_POS.get(meta as usize).copied().unwrap_or(0);
    let mx = 0i8.wrapping_sub(x);
    META_FOR_RELATIVE_POS[(12 + z as isize * 5 + mx as isize).cast_unsigned()]
}

/// The meta position turned `rot` quarter turns: 2 steps per turn in ring 1, 4 in ring 2, with truncating `%`. Same arithmetic as [`TileInfo::get_rotational_equivalent`].
fn rotate_meta(m: u8, rot: i32) -> u8 {
    let meta_val = i32::from(m);
    if meta_val == 0 {
        0
    } else if m <= 8 {
        (meta_val.wrapping_add(rot.wrapping_mul(2)).wrapping_sub(1).wrapping_rem(8) + 1).trunc::<u8>()
    } else if m <= 24 {
        (meta_val.wrapping_add(rot.wrapping_mul(4)).wrapping_sub(9).wrapping_rem(16) + 9).trunc::<u8>()
    } else {
        m
    }
}

/// The edge bytes of `word` turned `rot` quarter turns: byte `i` goes to byte `(rot + i) & 3`. The
/// original computes the shift as `(unsigned char)(r - ((r + adj) & 0x1c)) * 8` and `shl` keeps the
/// count mod 32, so only the low 2 bits of `rot + i` count, negative turns included.
fn rotate_edges(word: u32, rot: i32) -> u32 {
    let mut out = 0u32;
    let mut r = rot;
    let mut i = 0u32;
    while i != 32 {
        let b = u32::from((word >> i).trunc::<u8>());
        let sh = ((r.cast_unsigned()) & 3) * 8;
        out = (b << sh) | (!(255u32 << sh) & out);
        r = r.wrapping_add(1);
        i += 8;
    }
    out
}

/// A condition of a rule: the meta position of the neighbor (the 3 bytes after it are always 0
/// here: every writer zeroes the word first), the edge values it must have, and the mask of the
/// edges that count (0xff per edge, 0 for `?`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TCompactNeighborInfo {
    pub key: u8,
    pub compact: TileNeighborhoodCompact,
    /// The edges that count, stored as a `TileNeighborhoodCompact`, which mirrors the original's
    /// compact neighborhood type.
    pub mask: TileNeighborhoodCompact,
}

impl TCompactNeighborInfo {
    /// Only the key byte of `out` is written. Then both words are mirrored through [`TileNeighborhoodCompact::get_mirror_image_equivalent`].
    pub fn get_mirror_image_equivalent(&self, out: &mut TCompactNeighborInfo) {
        out.key = mirror_meta(self.key);
        self.compact.get_mirror_image_equivalent(&mut out.compact);
        self.mask.get_mirror_image_equivalent(&mut out.mask);
    }

    /// The key turns like a tile meta position, and both words' edge bytes turn.
    pub fn get_rotational_equivalent(&self, rot: i32, out: &mut TCompactNeighborInfo) {
        out.key = rotate_meta(self.key, rot);
        out.compact = TileNeighborhoodCompact(rotate_edges(self.compact.0.cast_unsigned(), rot).cast_signed());
        out.mask = TileNeighborhoodCompact(rotate_edges(self.mask.0.cast_unsigned(), rot).cast_signed());
    }
}

/// `TileNeighborhoodBase` (sizeof 0x28): the data of the abstract base. The two virtual slots are
/// [`TileNeighborhood`].
#[derive(Default)]
pub struct TileNeighborhoodBase {
    /// The neighborhood of the cell itself. [`TileEvaluator::lookup`] searches the rules by this key.
    pub compact: TileNeighborhoodCompact,
    /// A list of `TCompactNeighborInfo`, the cache of `GetCompactRepresentation`.
    pub compact_cache: Vec<TCompactNeighborInfo>,
}

/// Interface for a tile neighborhood. Both methods are pure and implemented by the network neighborhood.
pub trait TileNeighborhood {
    /// The base's members.
    fn base(&mut self) -> &mut TileNeighborhoodBase;

    /// Whether a meta position is a valid solution position. Called when a rule is matched.
    fn is_valid_solution_pos(&mut self, meta: u8) -> bool;

    /// Computes the compact representation for a key. Called by `get_compact_representation` on a cache miss.
    fn compute_compact_representation(&mut self, key: u8, out: &mut TileNeighborhoodCompact);

    /// Linear search of the cache. A miss computes the representation and appends it to the cache.
    fn get_compact_representation(&mut self, key: u8, out: &mut TileNeighborhoodCompact) {
        if let Some(e) = self.base().compact_cache.iter().find(|e| e.key == key) {
            *out = e.compact;
            return;
        }
        let mut info = TCompactNeighborInfo { key, ..Default::default() };
        self.compute_compact_representation(key, &mut info.compact);
        self.base().compact_cache.push(info);
        *out = info.compact;
    }
}

/// `TileRule` (0x40 bytes): a neighborhood, the conditions on the neighbors and the pieces to
/// place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileRule {
    /// The neighborhood of the cell (the multimap key).
    pub compact: TileNeighborhoodCompact,
    /// A list of `TCompactNeighborInfo`.
    pub conditions: Vec<TCompactNeighborInfo>,
    /// A list of `TileInfo`.
    pub solutions: Vec<TileInfo>,
    /// The transforms made when the rule set is transmogrified (bit n: rotation n & 3, mirrored when
    /// n & 4): 255 by default, 15 for `noflip`, 1 for `notrans`.
    pub transforms: i32,
}

/// Multimap from key to rules. Keys compare as unsigned, and equal keys keep insertion order (every insert goes to the upper bound). A vector per key gives the same iteration order.
pub type TileRuleMultimap = std::collections::BTreeMap<u32, Vec<TileRule>>;

/// Insert at the upper bound of the key, as `__find_leaf_high` and the end-hinted insert do.
fn multimap_insert(map: &mut TileRuleMultimap, rule: TileRule) {
    map.entry(rule.compact.0.cast_unsigned()).or_default().push(rule);
}

/// An edge value from a rule file: the token is parsed as `(unsigned char)atoi`, then encoded as `v % 10` OR'd with `(v / 10) & 0xf8`, computed by a multiply-shift. Same encoding as the neighborhood compact reader.
fn edge_value(tok: &str) -> u32 {
    let v = u64::from(c_atoi(tok.as_bytes()).trunc::<u8>());
    let hi = ((v * 3435973837) >> 32) as u32 & 0xf8;
    (v.trunc::<u32>() - (v.trunc::<u32>() / 10) * 10) | hi
}

impl TileRule {
    /// Appends a condition to the rule.
    pub fn add_condition(&mut self, c: &TCompactNeighborInfo) {
        self.conditions.push(*c);
    }

    /// Appends a solution to the rule.
    pub fn add_solution(&mut self, s: &TileInfo) {
        self.solutions.push(*s);
    }

    /// The mirrored neighborhood into `out`, then every condition and solution mirrored and appended (solutions keep the id and toggle the flip bit). `out`'s transforms are left alone.
    pub fn get_mirror_image_equivalent(&self, out: &mut TileRule) {
        self.compact.get_mirror_image_equivalent(&mut out.compact);
        for c in &self.conditions {
            let mut m = TCompactNeighborInfo::default();
            c.get_mirror_image_equivalent(&mut m);
            out.add_condition(&m);
        }
        for s in &self.solutions {
            let m = TileInfo { id: s.id, meta: mirror_meta(s.meta), rotation: s.rotation ^ 0x80 };
            out.add_solution(&m);
        }
    }

    /// The neighborhood's edge bytes turned into `out`, and every condition and solution turned and appended (as in [`TileInfo::get_rotational_equivalent`]). `out`'s transforms are left alone.
    pub fn get_rotational_equivalent(&self, rot: i32, out: &mut TileRule) {
        out.compact = TileNeighborhoodCompact(rotate_edges(self.compact.0.cast_unsigned(), rot).cast_signed());
        for c in &self.conditions {
            let mut r = TCompactNeighborInfo::default();
            c.get_rotational_equivalent(rot, &mut r);
            out.add_condition(&r);
        }
        for s in &self.solutions {
            let mut r = TileInfo::default();
            s.get_rotational_equivalent(rot, &mut r);
            out.add_solution(&r);
        }
    }

    /// Same neighborhood word, and every condition of each side has one on the other with the same key word and edge values (the mask is not compared).
    pub fn is_equivalent_by_condition(&self, other: &TileRule) -> bool {
        if other.compact != self.compact {
            return false;
        }
        let same = |a: &TCompactNeighborInfo, b: &TCompactNeighborInfo| a.key == b.key && a.compact == b.compact;
        for c in &self.conditions {
            if !other.conditions.iter().any(|o| same(o, c)) {
                return false;
            }
        }
        for o in &other.conditions {
            if !self.conditions.iter().any(|c| same(c, o)) {
                return false;
            }
        }
        true
    }

    /// Every condition's masked edges must equal the neighbor's compact representation, and every solution's meta position must be valid (via `is_valid_solution_pos`). Then returns the solutions, or `None` when the rule does not match.
    pub fn match_(&self, nb: &mut dyn TileNeighborhood) -> Option<&Vec<TileInfo>> {
        let mut c = TileNeighborhoodCompact(0);
        for cond in &self.conditions {
            nb.get_compact_representation(cond.key, &mut c);
            if (cond.mask.0 & (cond.compact.0 ^ c.0)) != 0 {
                return None;
            }
        }
        for s in &self.solutions {
            if !nb.is_valid_solution_pos(s.meta) {
                return None;
            }
        }
        Some(&self.solutions)
    }

    /// `[noflip|notrans,] 1, e0..e3`, then items `2, key, c0..c3` (a condition, `?` leaves the edge out of the mask) or `3, <tile info>` (a solution). A token that does not start with an ASCII digit (a negative char fails first), or an item number other than 2 or 3, is pushed back and the rule is complete (true). Returns false when the version is not 1 or the file ends inside an item. At the end of the file, returns true when there is a solution. The neighborhood's Read result is ignored. A missing token at the end of the file reads as "" here.
    pub fn read(&mut self, tok: &mut FileTokenizer) -> bool {
        let t = tok.get_token();
        self.transforms = 255;
        let Some(mut t) = t else { return false };
        if t == "noflip" || t == "notrans" {
            self.transforms = if t == "noflip" { 15 } else { 1 };
            match tok.get_token() {
                Some(n) => t = n,
                None => return false,
            }
        }
        if c_atoi(t.as_bytes()) != 1 {
            return false;
        }
        self.compact.read_with(|| tok.get_token());
        let mut next = tok.get_token();
        while let Some(t) = next {
            let c = t.as_bytes().first().copied().unwrap_or(0);
            if (c.cast_signed()) < 0 || !c.is_ascii_digit() {
                tok.pushed_back = true;
                return true;
            }
            match c_atoi(t.as_bytes()) {
                2 => {
                    let k = tok.get_token().unwrap_or_default();
                    let mut cond =
                        TCompactNeighborInfo { key: c_atoi(k.as_bytes()).trunc::<u8>(), ..Default::default() };
                    let (mut value, mut mask) = (0u32, 0u32);
                    let mut sh = 0u32;
                    for _ in 0..4 {
                        let Some(e) = tok.get_token() else { return false };
                        if e.as_bytes().first() == Some(&b'?') {
                            mask &= !(255u32 << sh);
                        } else {
                            value = (!(255u32 << sh) & value) | (edge_value(&e) << sh);
                            mask |= 255u32 << sh;
                        }
                        sh += 8;
                    }
                    cond.compact = TileNeighborhoodCompact(value.cast_signed());
                    cond.mask = TileNeighborhoodCompact(mask.cast_signed());
                    self.add_condition(&cond);
                }
                3 => {
                    let mut s = TileInfo::default();
                    s.read(tok);
                    self.add_solution(&s);
                }
                _ => {
                    tok.pushed_back = true;
                    return true;
                }
            }
            next = tok.get_token();
        }
        !self.solutions.is_empty()
    }
}

/// The rules grouped by neighborhood. Dropping it drops the multimap.
#[derive(Default)]
pub struct TileEvaluator {
    /// The rules, keyed by neighborhood compact.
    pub rules: TileRuleMultimap,
}

impl TileEvaluator {
    /// Creates an evaluator with an empty multimap.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the solutions of the first matching rule among those under the neighborhood's own key, or `None` when no rule matches.
    pub fn lookup(&self, nb: &mut dyn TileNeighborhood) -> Option<&Vec<TileInfo>> {
        let key = nb.base().compact.0.cast_unsigned();
        self.rules.get(&key)?.iter().find_map(|r| r.match_(nb))
    }

    /// For every rule of `input`, each transform bit `n` set in the rule's transform field (low to high) produces a copy of the rule, mirrored first when `n & 4`, and turned by `n & 3`. A result equivalent by condition to an earlier one of the same rule is dropped. The others get transforms = 1 and are appended to the end of `out`, sorted by key. The bool is not used.
    pub fn transmogrify_rule_set(out: &mut TileRuleMultimap, input: &TileRuleMultimap, _unused: bool) {
        for src in input.values().flatten() {
            let mut rules: Vec<TileRule> = vec![TileRule::default(); 8];
            let mut count = 0usize;
            let mut local = TileRuleMultimap::new();
            for n in 0..8i32 {
                if (src.transforms.cast_unsigned() >> n) & 1 == 0 {
                    continue;
                }
                let tmp = if n & 4 == 0 {
                    src.clone()
                } else {
                    let mut m = TileRule::default();
                    src.get_mirror_image_equivalent(&mut m);
                    m
                };
                let mut r = std::mem::take(&mut rules[count]);
                tmp.get_rotational_equivalent(n & 3, &mut r);
                if rules[..count].iter().any(|q| q.is_equivalent_by_condition(&r)) {
                    // Resets the reused slot to an empty rule.
                    rules[count] = TileRule::default();
                    continue;
                }
                r.transforms = 1;
                multimap_insert(&mut local, r.clone());
                rules[count] = r;
                count += 1;
            }
            for r in local.into_values().flatten() {
                multimap_insert(out, r);
            }
        }
    }

    /// Initializes a tokenizer on the resource (returns 0 when that fails), then reads the rules via [`Self::add_rules_from_tokenizer`]. The bool is not used.
    pub fn add_rules_from_resource(&mut self, key: &PersistResourceKey, _unused: bool) -> i32 {
        let mut tok = FileTokenizer::default();
        if !tok.init(key) {
            return 0;
        }
        self.add_rules_from_tokenizer(&mut tok)
    }

    /// Reads rules from an already-open tokenizer, split out so tests can supply one. The first token must be `#Transmogrify` or start with `#`, otherwise returns 0. Rules are read and inserted until one fails. After `#Transmogrify`, the multimap is replaced by its transmogrified set. The file is released and the tokenizer marked uninitialized. A file without tokens reads as "" here and returns 0.
    pub fn add_rules_from_tokenizer(&mut self, tok: &mut FileTokenizer) -> i32 {
        let first = tok.get_token().unwrap_or_default();
        let transmogrify = first == "#Transmogrify";
        let ret = if transmogrify || first.as_bytes().first() == Some(&b'#') {
            loop {
                let mut rule = TileRule::default();
                if !rule.read(tok) {
                    break;
                }
                multimap_insert(&mut self.rules, rule);
            }
            if transmogrify {
                let mut out = TileRuleMultimap::new();
                Self::transmogrify_rule_set(&mut out, &self.rules, false);
                std::mem::swap(&mut self.rules, &mut out);
            }
            1
        } else {
            0
        };
        if tok.initialized {
            tok.initialized = false;
            if tok.file.take().is_some() {
                tok.got_resource_as_file = false;
            }
        }
        ret
    }
}

#[cfg(test)]
mod tests;
