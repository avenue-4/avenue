//! Nothing runs at load time. The shared constants are plain constants of their owning modules. The tile conflict rules and tile pattern verify rules are empty `Default` statics, declared alongside [`NetworkTypeInfo`], which holds their rule types.

use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::*;

/// The local parser class of `(anonymous namespace)::ReadIntersectionEntries(EngineString const&,
/// EngineString const&, void*)`.
pub struct CheckTypeParser;

impl CheckTypeParser {
    /// Error reporting is a no-op: messages are discarded.
    pub fn error(&self, _message: &EngineString) {}
}

/// A model entry: a trivially copyable 8-byte record with no destructor, so the model lists copy and free without per-element work. Entries added by a resize are zeroed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetworkModelInfo {
    /// Model number (properties 0x482cb443 / 0x482cb449).
    pub id: u32,
    /// One byte (properties 0x482cb444 / 0x482cb44a); the bytes after it are padding.
    pub flags: u8,
}

/// A specialization piece: 20 bytes, copied as a plain value. Filled from `<a, b[, step[, offset]]>[:attr, ...]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BridgePiece {
    /// The current entry of `heights` plus `offset` (plus the `height` statement
    /// at the end of the parse).
    pub height: f32,
    pub a: u32,
    /// `b` is one byte holding the low byte of the value. `rev(...)` flips bit 1 (`^= 2`). Padding bytes after it carry no meaning.
    pub b: u8,
    /// The numeric attribute (-1.0 without one).
    pub value: f32,
    /// 0, 1 (`pylon`) or 2 (`end`).
    pub kind: i32,
}

/// `NetworkBridgeSpecialization`: the value of the bridge's `specializations` map and of the
/// parser's scope maps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkBridgeSpecialization {
    /// A list of `BridgePiece`.
    pub pieces: Vec<BridgePiece>,
    /// A list of floats: 0.0 pushed by every parse, then one entry each time the piece
    /// count reaches a multiple of the parser's `pieces_per_height`.
    pub heights: Vec<f32>,
}

/// Bridge type record. Dropping it releases its map, its string and its eight vectors, in reverse declaration order. The source of each property is described in `read_bridge_type_info`.
pub struct NetworkBridgeTypeInfo {
    /// The ini key.
    pub id: u32,
    pub min_length: u32,
    pub max_length: u32,
    /// Models per span.
    pub models_per_span: u32,
    /// Span count.
    pub span_count: u32,
    pub models_18: Vec<NetworkModelInfo>,
    pub floats_30: Vec<f32>,
    pub value_48: u32,
    /// One byte; the bytes after it are padding.
    pub byte_4c: u8,
    pub value_50: u32,
    pub value_54: u32,
    pub float_58: f32,
    pub count_5c: u32,
    pub models_60: Vec<NetworkModelInfo>,
    pub floats_78: Vec<f32>,
    pub float_90: f32,
    /// `f10 + 1` entries.
    pub floats_98: Vec<f32>,
    pub floats_b0: Vec<f32>,
    /// `floats_98[0]`.
    pub total_length: f32,
    pub last_index_cc: u32,
    /// Four 2D points, then their rotations by 90, 180 and 270 degrees.
    pub floats_d0: Vec<f32>,
    /// The same for a second outline.
    pub floats_e8: Vec<f32>,
    pub flag_100: bool,
    pub flag_101: bool,
    pub floats_104: [f32; 3],
    pub values_110: [u32; 4],
    pub floats_120: [f32; 8],
    /// 1 when the whole block was read.
    pub block_read: u32,
    pub value_144: u32,
    pub float_148: f32,
    /// Four pairs of 3D vectors (x, y, z copied one by one).
    pub vector_pairs_14c: [[[f32; 3]; 2]; 4],
    pub value_1ac: u32,
    pub pair_1b0: [u32; 2],
    pub pair_1b8: [u32; 2],
    /// A string.
    pub name: EngineString,
    /// A map from int to `NetworkBridgeSpecialization`.
    pub specializations: BTreeMap<i32, NetworkBridgeSpecialization>,
}

impl NetworkBridgeTypeInfo {
    /// Builds a blank bridge type before it is pushed into a list: all fields zeroed, the eight vectors empty, and an empty string and map.
    pub fn new_zeroed() -> Self {
        Self {
            id: 0,
            min_length: 0,
            max_length: 0,
            models_per_span: 0,
            span_count: 0,
            models_18: Vec::new(),
            floats_30: Vec::new(),
            value_48: 0,
            byte_4c: 0,
            value_50: 0,
            value_54: 0,
            float_58: 0.0,
            count_5c: 0,
            models_60: Vec::new(),
            floats_78: Vec::new(),
            float_90: 0.0,
            floats_98: Vec::new(),
            floats_b0: Vec::new(),
            total_length: 0.0,
            last_index_cc: 0,
            floats_d0: Vec::new(),
            floats_e8: Vec::new(),
            flag_100: false,
            flag_101: false,
            floats_104: [0.0; 3],
            values_110: [0; 4],
            floats_120: [0.0; 8],
            block_read: 0,
            value_144: 0,
            float_148: 0.0,
            vector_pairs_14c: [[[0.0; 3]; 2]; 4],
            value_1ac: 0,
            pair_1b0: [0; 2],
            pair_1b8: [0; 2],
            name: EngineString::from(""),
            specializations: BTreeMap::new(),
        }
    }
}

impl Clone for NetworkBridgeTypeInfo {
    /// Clones member by member in declaration order. The string is copied into fresh storage. The map is rebuilt by inserting the source's entries in key order, so the content matches.
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            min_length: self.min_length,
            max_length: self.max_length,
            models_per_span: self.models_per_span,
            span_count: self.span_count,
            models_18: self.models_18.clone(),
            floats_30: self.floats_30.clone(),
            value_48: self.value_48,
            byte_4c: self.byte_4c,
            value_50: self.value_50,
            value_54: self.value_54,
            float_58: self.float_58,
            count_5c: self.count_5c,
            models_60: self.models_60.clone(),
            floats_78: self.floats_78.clone(),
            float_90: self.float_90,
            floats_98: self.floats_98.clone(),
            floats_b0: self.floats_b0.clone(),
            total_length: self.total_length,
            last_index_cc: self.last_index_cc,
            floats_d0: self.floats_d0.clone(),
            floats_e8: self.floats_e8.clone(),
            flag_100: self.flag_100,
            flag_101: self.flag_101,
            floats_104: self.floats_104,
            values_110: self.values_110,
            floats_120: self.floats_120,
            block_read: self.block_read,
            value_144: self.value_144,
            float_148: self.float_148,
            vector_pairs_14c: self.vector_pairs_14c,
            value_1ac: self.value_1ac,
            pair_1b0: self.pair_1b0,
            pair_1b8: self.pair_1b8,
            name: EngineString::from(self.name.as_str()),
            specializations: self.specializations.clone(),
        }
    }
}

/// Hasher for specialization-name lookups. It returns 0 for every key, so all keys share one bucket and lookups compare the strings along the chain.
pub struct StringHash;

impl framework::libcxx::LibcxxHash<Vec<u8>> for StringHash {
    fn hash(_key: &Vec<u8>) -> usize {
        0
    }
}

impl framework::libcxx::LibcxxHash<[u8]> for StringHash {
    fn hash(_key: &[u8]) -> usize {
        0
    }
}

/// `std::unordered_map<EngineString, NetworkBridgeSpecialization, StringHash>`: one scope of
/// named specializations. The key is the EngineString's bytes (`equal_to<EngineString>` inlines to a
/// size and byte compare of the `std::string`).
pub type BridgeSpecializationScope = framework::libcxx::UnorderedMap<Vec<u8>, NetworkBridgeSpecialization, StringHash>;

/// The specialization being filled. The caller passes a reference to an entry it has just created in a container that the parse can also search, so a piece list may name the specialization being parsed and read it while appending. The code names the slot instead of borrowing it, and reads the live target in that case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpecSlot<'a> {
    /// `scopes[scope][name]`.
    Scope(usize, &'a [u8]),
    /// `bridge.specializations[key]`.
    Bridge(i32),
}

/// Parser for specialization text, with a stack of scopes. A field the loader stores here is not read by these methods; it is documented with the loader.
pub struct BridgeSpecializationParser {
    /// The parser base: text, cursor, end, pushed-back token, identifier, values.
    pub parser: crate::parser::CParser,
    /// A list of `BridgeSpecializationScope`. `PushScope` appends (`push_back`) and the name
    /// lookup walks it from the front, so the first scope that has the name wins.
    pub scopes: Vec<BridgeSpecializationScope>,
    /// The int argument to the bridge type loading: each time the piece count becomes a
    /// multiple of it, a new entry goes into `heights`.
    pub pieces_per_height: i32,
}

/// Where a piece-list reference points: the specialization being parsed, or another one.
#[derive(Clone, Copy)]
enum Source<'a> {
    Target,
    Other(&'a NetworkBridgeSpecialization),
}

impl<'a> Source<'a> {
    fn get<'b>(self, spec: &'b NetworkBridgeSpecialization) -> &'b NetworkBridgeSpecialization
    where
        'a: 'b,
    {
        match self {
            Source::Target => spec,
            Source::Other(s) => s,
        }
    }
}

/// Reads `heights[i]` at a computed index. Unlike the original game, when the target's piece count
/// before expansion is not a multiple of `pieces_per_height`, the index can run past the source's
/// heights. This reads 0.0 instead of panicking.
fn height_at(heights: &[f32], i: i32) -> f32 {
    usize::try_from(i).ok().and_then(|i| heights.get(i)).copied().unwrap_or(0.0)
}

/// Checks that the piece count is a whole multiple of `pieces_per_height`. A zero divisor would trap, so it panics here.
fn segment_full(pieces: usize, per: i32) -> bool {
    (pieces as u64) % (i64::from(per).cast_unsigned()) == 0
}

/// The value after `height`, `<a, b, ...` or `:`. Float tokens give the float value, integer tokens give their unsigned value converted to float, and anything else fails.
fn number(p: &mut crate::parser::CParser) -> Option<f32> {
    use crate::parser::{TOKEN_FLOAT, TOKEN_INT};
    match p.next_token() {
        TOKEN_FLOAT => Some(p.float_value),
        TOKEN_INT => Some(p.uint_value.to_f32_lossy()),
        _ => None,
    }
}

impl BridgeSpecializationParser {
    /// The parser as `LoadBridgeTypes` sets it up: over `text`, nothing pushed back, empty
    /// identifier, no scope.
    pub fn new(text: &[u8], pieces_per_height: i32) -> Self {
        Self { parser: crate::parser::CParser::new(text), scopes: Vec::new(), pieces_per_height }
    }

    /// Parse errors are ignored: the error callback does nothing.
    pub fn error(&self, _message: &EngineString) {}

    /// Pushes a new empty scope at the back of the scope list.
    pub fn push_scope(&mut self) {
        self.scopes.push(BridgeSpecializationScope::new());
    }

    /// Parses `height`, `piece` and `end` statements into `target`, until `end` or the end of the text. `bridge` may be absent (null) outside a bridge type. `target` must already exist. An item is `[count*]<a, b[, step[, offset]]>[:attr, ...]`, `[count*]name`, `[count*]rev(name)`, `[count*]length(n)` or `[count*]rev(length)(n)`. On failure it returns false and keeps the pieces already appended, without the height offset. On success every piece and every height gets the `height` value added.
    pub fn parse_bridge_specialization(
        &mut self,
        mut bridge: Option<&mut NetworkBridgeTypeInfo>,
        target: SpecSlot<'_>,
    ) -> bool {
        let slot = match target {
            SpecSlot::Scope(i, name) => self.scopes[i].get_mut(name),
            SpecSlot::Bridge(key) => bridge.as_deref_mut().and_then(|b| b.specializations.get_mut(&key)),
        };
        let mut spec = std::mem::take(slot.expect("ParseBridgeSpecialization: target not inserted"));
        let ok = parse(&mut self.parser, &self.scopes, bridge.as_deref(), self.pieces_per_height, &mut spec, target);
        let slot = match target {
            SpecSlot::Scope(i, name) => self.scopes[i].get_mut(name),
            SpecSlot::Bridge(key) => bridge.and_then(|b| b.specializations.get_mut(&key)),
        };
        *slot.expect("ParseBridgeSpecialization: target removed") = spec;
        ok
    }
}

/// The parser body, written against split borrows.
fn parse(
    p: &mut crate::parser::CParser,
    scopes: &[BridgeSpecializationScope],
    bridge: Option<&NetworkBridgeTypeInfo>,
    per: i32,
    spec: &mut NetworkBridgeSpecialization,
    target: SpecSlot<'_>,
) -> bool {
    use crate::parser::{TOKEN_END, TOKEN_FLOAT, TOKEN_IDENT, TOKEN_INT};
    spec.heights.push(0.0);
    // -0x54(%rbp): the `height` value, added at the end.
    let mut height = 0.0f32;
    'statements: loop {
        // End of text finishes the same way as `end`.
        if p.pos >= p.end {
            break;
        }
        let tok = p.next_token();
        if tok != TOKEN_IDENT {
            if tok != TOKEN_END {
                return false;
            }
            continue;
        }
        if p.ident == b"height" {
            let Some(v) = number(p) else { return false };
            height = v;
            if p.next_token() != TOKEN_END {
                return false;
            }
            continue;
        }
        if p.ident == b"end" {
            if p.next_token() != TOKEN_END {
                return false;
            }
            break;
        }
        if p.ident != b"piece" {
            return false;
        }
        loop {
            if p.pos >= p.end {
                continue 'statements;
            }
            let mut tok = p.next_token();
            if tok == TOKEN_END {
                continue 'statements;
            }
            let mut count: u32 = 1;
            if tok == TOKEN_INT {
                count = p.uint_value;
                if p.next_token() != i32::from(b'*') {
                    return false;
                }
                tok = p.next_token();
            }
            if tok != TOKEN_IDENT {
                if tok != i32::from(b'<') || p.next_token() != TOKEN_INT {
                    return false;
                }
                let a = p.uint_value;
                if p.next_token() != i32::from(b',') || p.next_token() != TOKEN_INT {
                    return false;
                }
                let b = p.uint_value.trunc::<u8>();
                let mut step = 0.0f32;
                let mut offset = 0.0f32;
                let mut tok = p.next_token();
                if tok == i32::from(b',') {
                    let Some(v) = number(p) else { return false };
                    step = v;
                    tok = p.next_token();
                    if tok == i32::from(b',') {
                        let Some(v) = number(p) else { return false };
                        offset = v;
                        tok = p.next_token();
                    }
                }
                if tok != i32::from(b'>') {
                    return false;
                }
                let mut value = -1.0f32;
                let mut kind = 0;
                let mut tok = p.next_token();
                if tok == i32::from(b':') {
                    loop {
                        let t = p.next_token();
                        if (t | 1) == TOKEN_FLOAT {
                            // The token is pushed back and read again.
                            p.pushed = t;
                            let Some(v) = number(p) else { return false };
                            value = v;
                        } else if t != TOKEN_IDENT {
                            return false;
                        } else if p.ident == b"pylon" {
                            kind = 1;
                        } else if p.ident == b"end" {
                            kind = 2;
                        } else {
                            return false;
                        }
                        tok = p.next_token();
                        if tok != i32::from(b',') {
                            break;
                        }
                    }
                }
                // The token after the item is pushed back.
                p.pushed = tok;
                while count != 0 {
                    let h = *spec.heights.last().unwrap() + offset;
                    spec.pieces.push(BridgePiece { height: h, a, b, value, kind });
                    count -= 1;
                    if segment_full(spec.pieces.len(), per) {
                        let h = *spec.heights.last().unwrap() + step;
                        spec.heights.push(h);
                    }
                }
                continue;
            }
            let rev = if p.ident == b"rev" {
                if p.next_token() != i32::from(b'(')
                    || p.next_token() != TOKEN_IDENT
                    || p.next_token() != i32::from(b')')
                {
                    return false;
                }
                true
            } else {
                false
            };
            let source = if p.ident == b"length" {
                let Some(bridge) = bridge else { return false };
                if p.next_token() != i32::from(b'(') || p.next_token() != TOKEN_INT {
                    return false;
                }
                let key = p.uint_value.cast_signed();
                if p.next_token() != i32::from(b')') {
                    return false;
                }
                match bridge.specializations.get(&key) {
                    None => return false,
                    Some(_) if target == SpecSlot::Bridge(key) => Source::Target,
                    Some(s) => Source::Other(s),
                }
            } else {
                let found = scopes.iter().enumerate().find_map(|(i, s)| s.get(&p.ident[..]).map(|v| (i, v)));
                match found {
                    None => return false,
                    Some((i, _)) if target == SpecSlot::Scope(i, &p.ident[..]) => Source::Target,
                    Some((_, s)) => Source::Other(s),
                }
            };
            if count == 0 {
                continue;
            }
            expand(spec, source, count, rev, per);
        }
    }
    // Adds the `height` value to every piece and every height.
    for piece in &mut spec.pieces {
        piece.height += height;
    }
    for h in &mut spec.heights {
        *h += height;
    }
    true
}

/// Appends `count` copies of the source's pieces, each moved to the target's current height, and adds the source's height steps. Under `rev` the copies go in reverse, with bit 1 flipped. The source is re-read after every push. If it is the target itself, the piece count is taken from before the loop, but the heights are read live.
fn expand(spec: &mut NetworkBridgeSpecialization, source: Source<'_>, mut count: u32, rev: bool, per: i32) {
    // Takes the piece count once, before the loop.
    let n = source.get(spec).pieces.len().trunc::<i32>();
    loop {
        count -= 1;
        // -0x50(%rbp): the target's last height, once per copy.
        let base = *spec.heights.last().unwrap();
        if rev {
            let mut k = n - 1;
            let mut m = n;
            while m > 0 {
                let piece = source.get(spec).pieces[(m - 1).wrap::<usize>()];
                spec.pieces.push(piece);
                spec.pieces.last_mut().unwrap().b ^= 2;
                let hl = *source.get(spec).heights.last().unwrap();
                let last = spec.pieces.last_mut().unwrap();
                last.height += base - hl;
                if segment_full(spec.pieces.len(), per) {
                    let s = source.get(spec);
                    let h = (height_at(&s.heights, k / per) + base) - *s.heights.last().unwrap();
                    spec.heights.push(h);
                }
                m -= 1;
                k -= 1;
            }
        } else {
            let mut j = 0i32;
            while j < n {
                let piece = source.get(spec).pieces[j.wrap::<usize>()];
                spec.pieces.push(piece);
                let h0 = source.get(spec).heights[0];
                let last = spec.pieces.last_mut().unwrap();
                last.height += base - h0;
                if segment_full(spec.pieces.len(), per) {
                    let s = source.get(spec);
                    let h = (height_at(&s.heights, j / per + 1) + base) - s.heights[0];
                    spec.heights.push(h);
                }
                j += 1;
            }
        }
        if count == 0 {
            break;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// NetworkTypeInfo (sheet R4-O3-01a)
// ---------------------------------------------------------------------------------------------

/// One side of a tile conflict rule: six numbers from an ini line, packed into 12 bytes as id, a byte with the high bit set, an int, and a second byte with the high bit set. Padding between fields is meaningless.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TileConflictRuleSide {
    /// The first `%i`.
    pub id: u32,
    /// Low byte of the second `%i`, bit 7 set when the third (`%d`) is not zero.
    pub a: u8,
    /// The fourth `%i`.
    pub value: i32,
    /// Low byte of the fifth `%i`, bit 7 set when the sixth (`%d`) is not zero.
    pub b: u8,
}

/// NetworkTileConflictRule (0x20 bytes): the key line's numbers, then the value line's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetworkTileConflictRule {
    pub first: TileConflictRuleSide,
    pub second: TileConflictRuleSide,
}

/// Multimap semantics: entries with equal keys keep insertion order, and new ones go after existing entries with the same key.
pub type TileConflictRules = BTreeMap<u32, Vec<NetworkTileConflictRule>>;

/// Global tile conflict rule table. It starts empty and is filled by the ini loader.
pub static TILE_CONFLICT_RULES: std::sync::Mutex<TileConflictRules> = std::sync::Mutex::new(BTreeMap::new());

/// A value of the `supports` map in `NetworkTypeInfo`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkSupportStructInfo {
    /// Property 0xe974eaa2.
    pub ids: Vec<u32>,
    /// Property 0xe974eaa3: four 2D points, then their rotations by 90, 180 and 270 degrees.
    pub points: Vec<f32>,
}

/// Network type settings. Thirteen instances are held by the network tool. Several fields are only filled by `load_placement_params` and start at zero until then.
pub struct NetworkTypeInfo {
    pub value_0: u32,
    /// One byte, 0 from the constructor (the bytes after it stay uninitialized).
    pub load_complete_flag: u8,
    /// A list of `TileEvaluator`, owned (Clear deletes them).
    pub evaluators: Vec<Box<crate::network_rules::TileEvaluator>>,
    /// A list of `NetworkBridgeTypeInfo`.
    pub bridge_types: Vec<NetworkBridgeTypeInfo>,
    /// A map from unsigned integer ids to support structure info, with a max load factor of 1.0.
    pub supports: framework::libcxx::UnorderedMap<u32, NetworkSupportStructInfo>,
    /// Properties 0x879d12e7, 0x279d1707, 0x07b36c71: three angles in degrees,
    /// stored in radians (`LoadPlacementParams`).
    pub angles_80: [f32; 3],
    /// Property 0xc7b36ca4.
    pub float_8c: f32,
    /// Property 0xc7b36ca5.
    pub float_90: f32,
    /// Property 0xc804dd86.
    pub float_94: f32,
    /// Property 0xc804dd87, in radians.
    pub angle_98: f32,
    /// Property 0xc804dd88, in radians.
    pub angle_9c: f32,
    /// Property 0xc804dd89.
    pub float_a0: f32,
    /// Property 0xc804dd90 (bool).
    pub flag_a4: bool,
    /// A single byte, 0 after `LoadPlacementParams`; the next three bytes are not used.
    pub byte_a5: u8,
    /// Property 0xc804dd92.
    pub vector_a8: Vec<u32>,
    /// Properties 0xc804dd93..0xc804dd96.
    pub float_c0: f32,
    pub float_c4: f32,
    pub float_c8: f32,
    pub float_cc: f32,
    /// Property 0xc804dd97 (bool).
    pub flag_d0: bool,
    /// Properties 0xc804dd98, 0xc804dd99.
    pub value_d4: u32,
    pub value_d8: u32,
    /// Property 0xc804dd9b (1000 without it).
    pub value_dc: u32,
    /// Property 0xe974eaa4.
    pub vector_e0: Vec<u32>,
    /// Property 0xe974eaa5 (as many zeros as `vector_e0` has without it).
    pub vector_f8: Vec<u32>,
    /// Property 0xe974eaa6 (as many 10.0 as `vector_e0` has without it).
    pub vector_110: Vec<f32>,
    /// Property 0x4a270db0 (1.5 without it).
    pub float_128: f32,
    /// Property 0x4a270e94 (32.0 without it).
    pub float_12c: f32,
    /// Properties 0x4a271248, 0x4a27124f (0 without them).
    pub value_130: u32,
    pub value_134: u32,
    /// Property 0x4a275748 (1 without it).
    pub value_138: u32,
    /// Property 0x4a2d49b9 (1 without it, or without 0xea86e3b5).
    pub value_13c: u32,
    /// Property 0x8a2d49ea (10 without it).
    pub value_140: u32,
    /// Property 0x8a2d49f0 (20 without it).
    pub value_144: u32,
    /// Property 0x6a2d49f4 (bits 0x3dcccccd, 0.1, without it).
    pub float_148: f32,
    /// Property 0xea86e3b5 (4 bytes: the vector starts at `vector_150`).
    pub value_14c: u32,
    /// Property 0xe974eaa7.
    pub vector_150: Vec<u32>,
    /// 10.0
    pub tan_scaled_80: f32,
    /// 7.0706... (bits 0x40e24630, not the 7.071068 the original prints)
    pub tan_scaled_80_diag: f32,
    /// 10.0
    pub tan_scaled_88: f32,
    /// Same as `tan_scaled_80_diag`.
    pub tan_scaled_88_diag: f32,
    /// 20.0 (the constructor stores the bits 0x41a00000 as an int).
    pub tan_scaled_84: f32,
}

impl Default for NetworkTypeInfo {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkTypeInfo {
    /// Builds the default settings: the loaded flag is zero, the two vectors and the map are empty (map `max_load_factor` 1.0), and the other five vectors are empty. Scalar defaults at the end are 10.0, ≈7.071 (0x40e24630), 10.0, ≈7.071 and 20.0.
    pub fn new() -> Self {
        Self {
            value_0: 0,
            load_complete_flag: 0,
            evaluators: Vec::new(),
            bridge_types: Vec::new(),
            supports: framework::libcxx::UnorderedMap::new(),
            angles_80: [0.0; 3],
            float_8c: 0.0,
            float_90: 0.0,
            float_94: 0.0,
            angle_98: 0.0,
            angle_9c: 0.0,
            float_a0: 0.0,
            flag_a4: false,
            byte_a5: 0,
            vector_a8: Vec::new(),
            float_c0: 0.0,
            float_c4: 0.0,
            float_c8: 0.0,
            float_cc: 0.0,
            flag_d0: false,
            value_d4: 0,
            value_d8: 0,
            value_dc: 0,
            vector_e0: Vec::new(),
            vector_f8: Vec::new(),
            vector_110: Vec::new(),
            float_128: 0.0,
            float_12c: 0.0,
            value_130: 0,
            value_134: 0,
            value_138: 0,
            value_13c: 0,
            value_140: 0,
            value_144: 0,
            float_148: 0.0,
            value_14c: 0,
            vector_150: Vec::new(),
            tan_scaled_80: 10.0,
            tan_scaled_80_diag: f32::from_bits(0x40e2_4630),
            tan_scaled_88: 10.0,
            tan_scaled_88_diag: f32::from_bits(0x40e2_4630),
            tan_scaled_84: f32::from_bits(0x41a0_0000),
        }
    }

    /// Clears the type. Evaluators are removed from the back, bridge types are destroyed from the back, and the support map is cleared. Capacities are kept.
    pub fn clear(&mut self) {
        while let Some(e) = self.evaluators.pop() {
            drop(e);
        }
        while let Some(b) = self.bridge_types.pop() {
            drop(b);
        }
        self.supports.clear();
    }

    /// Adds a new tile evaluator, built from the rules of `key`, at the back of the list. `name` is unused.
    pub fn load_evaluator(&mut self, key: &PersistResourceKey, rules_from_key: bool, _name: &str) {
        let mut ev = Box::new(crate::network_rules::TileEvaluator::new());
        ev.add_rules_from_resource(key, rules_from_key);
        self.evaluators.push(ev);
    }

    /// Loads every entry of the ini `section` as a bridge type. Then it parses the specializations resource (type 0x0a5bcf4b, group 0xaa5bcf57, instance), read whole, with one starting scope. Statements: `stop`; `section <name> ...`, into the last scope; `bridge <id> ; ... end ;`, a block for the bridge type with that id, with its own scope, holding `section <name> ...`, `length <n> ; ...` (n within the bridge's length bounds and not yet in its map), and `end ;`, which pops the scope. Separators are skipped. Anything else, or a failed specialization parse, ends the parse and keeps what was read.
    pub fn load_bridge_types(
        &mut self,
        ini: &framework::ini::IniFile,
        section: &str,
        instance: u32,
        pieces_per_height: i32,
    ) {
        let types = &mut self.bridge_types;
        ini.enum_entries(section, |k, v| read_bridge_type_info(k.as_bytes(), v.as_bytes(), types));
        let key = PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: instance };
        if let Some(file) = ::av_lib::utility::get_resource_file(&key, false) {
            let text = file_contents(&file);
            let mut ps = BridgeSpecializationParser::new(&text, pieces_per_height);
            parse_bridge_types(&mut ps, &mut self.bridge_types);
        }
        // The file's release is the drop of `file`.
    }

    /// Does nothing without the resource manager. Otherwise, each exemplar in the group that the manager lists for type 0x6534284a is read into the supports list.
    pub fn load_supports(&mut self, group: u32) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let filter = ::av_res::res_filter::ResFilterFixedGroupAndTypeId::new(0x6534_284a, group);
        let accept = |k: &PersistResourceKey| filter.is_key_included(k);
        if let Some(keys) = rm.get_available_resource_list(Some(&accept)) {
            for k in &keys {
                read_support_structure_info(k, &mut self.supports);
            }
        }
    }

    /// Loads every entry of `section` as a tile conflict rule into the global conflict table.
    pub fn load_tile_conflict_rules(ini: &framework::ini::IniFile, section: &str) {
        let mut rules = TILE_CONFLICT_RULES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ini.enum_entries(section, |k, v| {
            add_rule_overrides(k.as_bytes(), v.as_bytes(), &mut rules);
        });
    }

    /// Clears the global pattern-verifier table, keeping its bucket count. Then loads every entry of `section` through the verifier callback.
    pub fn load_tile_pattern_verifiers(ini: &framework::ini::IniFile, section: &str) {
        let mut rules = TILE_PATTERN_VERIFY_RULES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        rules.clear();
        ini.enum_entries(section, |k, v| load_verifiers_callback(k, v, &mut rules));
    }

    /// Sets the loaded flag to 1.
    pub fn load_complete(&mut self) {
        self.load_complete_flag = 1;
    }

    /// Loads placement parameters from exemplar `instance` (type 0x6534284a, group 0x084344e0) through the resource manager and its property holder. Without the exemplar, only the tail runs, on the angles already stored. With it, properties are read in order. A missing property leaves its field unchanged unless a default is named. Several lists are emptied before their read. Without 0xe974eaa5 / 0xe974eaa6, those lists get as many 0 / 10.0 entries as the first list holds. Quirk kept: without 0xea86e3b5, the value 1 is written to a neighbouring field, not the named one. Then the property holder is released. The tail sets derived values in f32: tan of the first angle times 16, that times √½, tan of the second angle times 16, that times √½, and tan of the third angle times 16. The tangent is emulated with [`tanf_x86`], because the arm64 `f32::tan` differs by 1 ULP at 30 degrees.
    pub fn load_placement_params(&mut self, instance: u32) {
        // Degrees-to-radians factor (π/180), 16.0 and √2/2, as used below.
        let deg_to_rad = f32::from_bits(0x3c8e_fa35);
        let sixteen = f32::from_bits(0x4180_0000);
        let half_sqrt2 = f32::from_bits(0x3f35_04f3);
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x0843_44e0, instance_id: instance };
        if let Some((ex, holder)) = exemplar_holder(&key) {
            let h = &*holder;
            prop_f32(h, 0x879d_12e7, &mut self.angles_80[0]);
            self.angles_80[0] *= deg_to_rad;
            prop_f32(h, 0x279d_1707, &mut self.angles_80[1]);
            self.angles_80[1] *= deg_to_rad;
            prop_f32(h, 0x07b3_6c71, &mut self.angles_80[2]);
            self.angles_80[2] *= deg_to_rad;
            prop_f32(h, 0xc7b3_6ca4, &mut self.float_8c);
            prop_f32(h, 0xc7b3_6ca5, &mut self.float_90);
            prop_f32(h, 0xc804_dd86, &mut self.float_94);
            prop_f32(h, 0xc804_dd87, &mut self.angle_98);
            self.angle_98 *= deg_to_rad;
            prop_f32(h, 0xc804_dd88, &mut self.angle_9c);
            self.angle_9c *= deg_to_rad;
            prop_f32(h, 0xc804_dd89, &mut self.float_a0);
            prop_bool(h, 0xc804_dd90, &mut self.flag_a4);
            self.byte_a5 = 0;
            if !prop_u32(h, 0xc804_dd9b, &mut self.value_dc) {
                self.value_dc = 1000;
            }
            prop_u32s(h, 0xc804_dd92, &mut self.vector_a8);
            prop_f32(h, 0xc804_dd93, &mut self.float_c0);
            prop_f32(h, 0xc804_dd94, &mut self.float_c4);
            prop_f32(h, 0xc804_dd95, &mut self.float_c8);
            prop_f32(h, 0xc804_dd96, &mut self.float_cc);
            prop_bool(h, 0xc804_dd97, &mut self.flag_d0);
            prop_u32(h, 0xc804_dd98, &mut self.value_d4);
            prop_u32(h, 0xc804_dd99, &mut self.value_d8);
            self.vector_e0.clear();
            prop_u32s(h, 0xe974_eaa4, &mut self.vector_e0);
            self.vector_f8.clear();
            // One push per element of the earlier list.
            if !prop_u32s(h, 0xe974_eaa5, &mut self.vector_f8) {
                for _ in 0..self.vector_e0.len() {
                    self.vector_f8.push(0);
                }
            }
            self.vector_110.clear();
            if !prop_f32s(h, 0xe974_eaa6, &mut self.vector_110) {
                for _ in 0..self.vector_e0.len() {
                    self.vector_110.push(f32::from_bits(0x4120_0000));
                }
            }
            self.vector_150.clear();
            prop_u32s(h, 0xe974_eaa7, &mut self.vector_150);
            self.float_128 = f32::from_bits(0x3fc0_0000);
            prop_f32(h, 0x4a27_0db0, &mut self.float_128);
            self.float_12c = f32::from_bits(0x4200_0000);
            prop_f32(h, 0x4a27_0e94, &mut self.float_12c);
            self.value_130 = 0;
            prop_u32(h, 0x4a27_1248, &mut self.value_130);
            self.value_134 = 0;
            prop_u32(h, 0x4a27_124f, &mut self.value_134);
            let mut f138 = 1;
            prop_u32(h, 0x4a27_5748, &mut f138);
            self.value_138 = f138;
            if !prop_u32(h, 0x4a2d_49b9, &mut self.value_13c) {
                self.value_13c = 1;
            }
            if !prop_u32(h, 0x8a2d_49ea, &mut self.value_140) {
                self.value_140 = 10;
            }
            if !prop_u32(h, 0x8a2d_49f0, &mut self.value_144) {
                self.value_144 = 20;
            }
            if !prop_f32(h, 0x6a2d_49f4, &mut self.float_148) {
                self.float_148 = f32::from_bits(0x3dcc_cccd);
            }
            if !prop_u32(h, 0xea86_e3b5, &mut self.value_14c) {
                self.value_13c = 1;
            }
            drop(holder);
            drop(ex);
        }
        let t = tanf_x86(self.angles_80[0]) * sixteen;
        self.tan_scaled_80 = t;
        self.tan_scaled_80_diag = t * half_sqrt2;
        let t = tanf_x86(self.angles_80[2]) * sixteen;
        self.tan_scaled_88 = t;
        self.tan_scaled_88_diag = t * half_sqrt2;
        self.tan_scaled_84 = tanf_x86(self.angles_80[1]) * sixteen;
    }
}

/// The `x86_64` libm `tanf`, emulated bit for bit in `framework::x86_libm`.
pub use framework::x86_libm::tanf as tanf_x86;

/// An 8-byte entry, as `load_verifiers_callback` builds it and the network rules read it. Bytes 6 and 7 are padding and carry no data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkTileVerificationEntry {
    /// The tile id (second field, parsed as a hex number).
    pub id: u32,
    /// The rotation (third field, parsed as an integer) plus 0x80 when the fourth (parsed as an
    /// integer, low byte) is not 0.
    pub rotation: u8,
    /// Byte 5: the meta position (the first field, parsed with atoi), used to convert it to a relative position.
    pub meta_pos: u8,
}

/// `std::unordered_multimap<unsigned int, std::vector<NetworkTileVerificationEntry>>`
/// (`std::hash<unsigned>`, `max_load_factor` 1.0).
pub type TilePatternVerifyRules = framework::libcxx::UnorderedMultiMap<u32, Vec<NetworkTileVerificationEntry>>;

/// Global tile-pattern verification rules, starting empty.
pub static TILE_PATTERN_VERIFY_RULES: std::sync::LazyLock<std::sync::Mutex<TilePatternVerifyRules>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(TilePatternVerifyRules::new()));

/// Enumeration callback for tile-pattern verifiers: the key is parsed as a hex u32, and the value is split on ',' four fields at a time into entries, until a fourth split finds no further ','. Fields past the end are empty (0). So an empty value still yields one entry, and five fields yield two. The key is inserted with an empty vector first and the entries are pushed into it; nothing reads the map in between, so the finished vector is inserted in one step.
pub fn load_verifiers_callback(key: &str, value: &str, rules: &mut TilePatternVerifyRules) {
    use crate::network_rules::c_atoi;
    use av_win::controls::grid::script::ato_uint32_hex_a;
    use sound::radio::rzfs::split_token_delimited;
    let k = ato_uint32_hex_a(key.as_bytes());
    let mut rest = value.to_string();
    let (mut a, mut b, mut c, mut d) = (String::new(), String::new(), String::new(), String::new());
    let mut entries = Vec::new();
    loop {
        split_token_delimited(&mut rest, ',', &mut a);
        split_token_delimited(&mut rest, ',', &mut b);
        split_token_delimited(&mut rest, ',', &mut c);
        let more = split_token_delimited(&mut rest, ',', &mut d);
        let meta_pos = c_atoi(a.as_bytes()).trunc::<u8>();
        let id = ato_uint32_hex_a(b.as_bytes());
        let rot = c_atoi(c.as_bytes()).cast_unsigned();
        // Only the low byte of the parsed number is tested, so a value such as 256 gives no flip.
        let flip = u32::from(c_atoi(d.as_bytes()).trunc::<u8>() != 0);
        entries.push(NetworkTileVerificationEntry {
            id,
            rotation: (flip << 7).wrapping_add(rot).trunc::<u8>(),
            meta_pos,
        });
        if !more {
            break;
        }
    }
    rules.insert(k, entries);
}

impl Drop for NetworkTypeInfo {
    /// Clears the type info, then releases its vectors, map, bridge and evaluator collections.
    fn drop(&mut self) {
        self.clear();
    }
}

/// Reads the whole file into a byte buffer: its length is taken, a buffer of that size is allocated, and the full contents are read. The file comes from the resource loader as a typed file whose `contents()`, via [`framework::ini::FileIniSource`], is the whole record already read.
fn file_contents(file: &Rc<dyn framework::file::FileInterface>) -> Vec<u8> {
    framework::ini::IniFileSource::contents(&framework::ini::FileIniSource(file.clone()))
}

/// Token loop for bridge types, run on a parser that already holds the text. Any scopes still open at the end are dropped along with the parser.
pub fn parse_bridge_types(ps: &mut BridgeSpecializationParser, types: &mut [NetworkBridgeTypeInfo]) {
    use crate::parser::{TOKEN_END, TOKEN_IDENT, TOKEN_INT};
    ps.push_scope();
    'outer: while ps.parser.pos < ps.parser.end {
        let tok = ps.parser.next_token();
        if tok != TOKEN_IDENT {
            if tok != TOKEN_END {
                break;
            }
            continue;
        }
        if ps.parser.ident == b"stop" {
            break;
        }
        if ps.parser.ident == b"section" {
            if ps.parser.next_token() != TOKEN_IDENT {
                break;
            }
            let name = ps.parser.ident.clone();
            let last = ps.scopes.len() - 1;
            ps.scopes[last].get_or_insert_with(name.clone(), Default::default);
            if !ps.parse_bridge_specialization(None, SpecSlot::Scope(last, &name)) {
                break;
            }
            continue;
        }
        if ps.parser.ident != b"bridge" || ps.parser.next_token() != TOKEN_INT || ps.parser.next_token() != TOKEN_END {
            break;
        }
        // Finds the first bridge type whose id matches, by linear search.
        let id = ps.parser.uint_value;
        let Some(bi) = types.iter().position(|b| b.id == id) else { break };
        ps.push_scope();
        while ps.parser.pos < ps.parser.end {
            let tok = ps.parser.next_token();
            if tok != TOKEN_IDENT {
                if tok != TOKEN_END {
                    break 'outer;
                }
                continue;
            }
            let ok = if ps.parser.ident == b"section" {
                if ps.parser.next_token() != TOKEN_IDENT {
                    break 'outer;
                }
                let name = ps.parser.ident.clone();
                let last = ps.scopes.len() - 1;
                ps.scopes[last].get_or_insert_with(name.clone(), Default::default);
                ps.parse_bridge_specialization(None, SpecSlot::Scope(last, &name))
            } else if ps.parser.ident == b"length" {
                if ps.parser.next_token() != TOKEN_INT || ps.parser.next_token() != TOKEN_END {
                    break 'outer;
                }
                let n = ps.parser.uint_value;
                let bridge = &mut types[bi];
                // Length bounds are compared as unsigned values. A length already present in the map (keyed by signed values) ends the parse.
                if n < bridge.min_length
                    || n > bridge.max_length
                    || bridge.specializations.contains_key(&(n.cast_signed()))
                {
                    break 'outer;
                }
                bridge.specializations.entry(n.cast_signed()).or_default();
                ps.parse_bridge_specialization(Some(bridge), SpecSlot::Bridge(n.cast_signed()))
            } else if ps.parser.ident == b"end" {
                if ps.parser.next_token() != TOKEN_END {
                    break 'outer;
                }
                break;
            } else {
                break 'outer;
            };
            if !ok {
                break 'outer;
            }
        }
        // The bridge's scope is popped when its end is reached or the text ends.
        ps.scopes.pop();
    }
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_f32;
use framework::cast::*;

/// Reads property `id` as a bool into `out` using `get_val_bool`.
fn prop_bool(h: &dyn PropertyHolderInterface, id: u32, out: &mut bool) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_bool(out) != 0,
        None => false,
    }
}

/// The first `count` values of a variant's array (all of them when the array is shorter).
fn variant_slice<T: Copy>(values: &[T], count: u32) -> &[T] {
    &values[..(count as usize).min(values.len())]
}

/// Reads a float-list property from the holder into `out`. If the property is absent, returns false and leaves `out` unchanged. Otherwise fills `out` with the floats and returns true.
fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let data = var.float32_values();
    let n = var.get_count();
    *out = variant_slice(&data, n).to_vec();
    true
}

/// Reads property `id` as a list of unsigned integers into `out`, like `prop_f32s`,
/// using the `u32` array.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let data = var.uint32_values();
    let n = var.get_count();
    *out = variant_slice(&data, n).to_vec();
    true
}

/// Rotates the first four 2D points of `v` about the origin by 90, 180 and 270 degrees, pushing each result as x, y. With fewer than 8 values, missing coordinates are read as 0.0 rather than past the end of the vector.
fn push_rotations(v: &mut Vec<f32>) {
    let at = |v: &Vec<f32>, i: usize| v.get(i).copied().unwrap_or(0.0);
    let pts: [[f32; 2]; 4] = std::array::from_fn(|i| [at(v, 2 * i), at(v, 2 * i + 1)]);
    for k in 1..=3 {
        let angle = k.to_f32_lossy() * 1.570_796_4f32;
        for p in &pts {
            let mut out = [0.0f32; 2];
            ::av_lib::geometry_utilities::GeometryUtilities::rotate_point_2d(&[0.0, 0.0], p, angle, &mut out);
            v.push(out[0]);
            v.push(out[1]);
        }
    }
}

/// The resource for `key`, looked up through the resource manager, as an exemplar and its property
/// holder.
fn exemplar_holder(
    key: &PersistResourceKey,
) -> Option<(Rc<dyn ResExemplarInterface>, Rc<dyn PropertyHolderInterface>)> {
    let ex = av_iface::sl::rm_get::<dyn ResExemplarInterface>(&*av_iface::prelude::ctx().rm(), key)?;
    let holder = ex.as_isc_property_holder().expect("null cISCPropertyHolder* (the original crashes)");
    Some((ex, holder))
}

/// Callback for bridge-type enumeration. A blank bridge type is appended to `types` with `id` set to the key (parsed as an integer). The value is split on ',' into at most 4 fields. With fewer than 4, the bridge keeps only its id. Otherwise the first three are the exemplar's type, group and instance, and the fourth is the name. An exemplar that fails to load removes the bridge. Otherwise every field is read from a property (defaults in the code), in a fixed order.
pub fn read_bridge_type_info(key: &[u8], value: &[u8], types: &mut Vec<NetworkBridgeTypeInfo>) {
    use av_win::controls::grid::script::{convert_to_uint_ptr_a, parse_delimited_text};
    types.push(NetworkBridgeTypeInfo::new_zeroed());
    let n = types.len() - 1;
    types[n].id = convert_to_uint_ptr_a(key).trunc::<u32>();
    let fields = parse_delimited_text(value, b',', 4);
    if fields.len() != 4 {
        return;
    }
    let rk = PersistResourceKey {
        type_id: convert_to_uint_ptr_a(&fields[0]).trunc::<u32>(),
        group_id: convert_to_uint_ptr_a(&fields[1]).trunc::<u32>(),
        instance_id: convert_to_uint_ptr_a(&fields[2]).trunc::<u32>(),
    };
    let Some((_ex, h)) = exemplar_holder(&rk) else {
        types.pop();
        return;
    };
    let h = &*h;
    let b = &mut types[n];
    b.name = EngineString::from(String::from_utf8_lossy(&fields[3]).as_ref());
    if let Some(p) = h.get_property(0x482c_b441) {
        p.get_property_value().get_val_float32(&mut b.float_90);
    }
    if !prop_u32(h, 0x482c_b45f, &mut b.models_per_span) {
        b.models_per_span = 1;
    }
    if !prop_u32(h, 0x482c_b442, &mut b.span_count) {
        b.span_count = 0;
    }
    b.models_18.resize((b.models_per_span.wrapping_mul(b.span_count)) as usize, NetworkModelInfo::default());
    b.floats_98.resize(b.span_count.wrapping_add(1) as usize, 0.0);
    b.floats_b0.resize(b.span_count as usize, 0.0);
    b.floats_30.resize(b.span_count as usize, 0.0);
    if b.span_count == 0 {
        b.last_index_cc = 0;
    } else {
        if let Some(p) = h.get_property(0x482c_b443) {
            let var = p.get_property_value();
            let data = var.uint32_values();
            let m = var.get_count().min(b.span_count.wrapping_mul(b.models_per_span));
            for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                b.models_18[i].id = x;
            }
        }
        if let Some(p) = h.get_property(0x482c_b444) {
            let var = p.get_property_value();
            let data = var.uint8_values();
            // Takes the count's low byte, capped at span count times models per span (wrapping), and truncated to a byte.
            let m = (var.get_count() & 0xff).min(b.span_count.wrapping_mul(b.models_per_span)) & 0xff;
            for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                b.models_18[i].flags = x;
            }
        }
        if let Some(p) = h.get_property(0x482c_b44d) {
            let var = p.get_property_value();
            let data = var.float32_values();
            let count = var.get_count();
            let m = count.min(b.span_count);
            b.last_index_cc = 0;
            if m != 0 {
                for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                    b.floats_30[i] = x;
                }
                // Scans indices from 1 up to the lesser of the count and span count, to find the last one whose value is at least 0.
                for i in 1..count.min(b.span_count) as usize {
                    if b.floats_30[i] >= 0.0 {
                        b.last_index_cc = i.trunc::<u32>();
                    }
                }
            }
        }
    }
    if let Some(p) = h.get_property(0x482c_b445) {
        p.get_property_value().get_val_uint32(&mut b.value_48);
    }
    if let Some(p) = h.get_property(0x482c_b446) {
        p.get_property_value().get_val_uint8(&mut b.byte_4c);
    }
    b.count_5c = 0;
    b.value_50 = 0;
    b.value_54 = 0;
    if let Some(p) = h.get_property(0x482c_b448) {
        p.get_property_value().get_val_uint32(&mut b.count_5c);
        if b.count_5c != 0 {
            b.models_60.resize(b.models_per_span.wrapping_mul(b.count_5c) as usize, NetworkModelInfo::default());
            b.floats_78.resize(b.count_5c as usize, 0.0);
            if let Some(p) = h.get_property(0x482c_b447) {
                p.get_property_value().get_val_uint32(&mut b.value_50);
            }
            if !prop_u32(h, 0x482c_b459, &mut b.value_54) {
                b.value_54 = b.value_50;
            }
            b.float_58 = 0.0;
            prop_f32(h, 0x482c_d465, &mut b.float_58);
            if let Some(p) = h.get_property(0x482c_b449) {
                let var = p.get_property_value();
                let data = var.uint32_values();
                let m = var.get_count().min(b.count_5c.wrapping_mul(b.models_per_span));
                for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                    b.models_60[i].id = x;
                }
            }
            if let Some(p) = h.get_property(0x482c_b44a) {
                let var = p.get_property_value();
                let data = var.uint8_values();
                let m = (var.get_count() & 0xff).min(b.count_5c.wrapping_mul(b.models_per_span)) & 0xff;
                for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                    b.models_60[i].flags = x;
                }
            }
            if let Some(p) = h.get_property(0x482c_b44c) {
                let var = p.get_property_value();
                let data = var.float32_values();
                let m = var.get_count().min(b.count_5c);
                for (i, &x) in variant_slice(&data, m).iter().enumerate() {
                    b.floats_78[i] = x;
                }
            }
        }
    }
    prop_f32s(h, 0x482c_b44e, &mut b.floats_d0);
    b.total_length = 0.0;
    if b.span_count != 0
        && let Some(p) = h.get_property(0x482c_b44b)
    {
        let var = p.get_property_value();
        let data = var.float32_values();
        let src = variant_slice(&data, var.get_count());
        // The count is read but ignored; indices past the end of `src` yield 0.0 instead of reading beyond the data.
        let at = |i: usize| src.get(i).copied().unwrap_or(0.0);
        let f10 = b.span_count as usize;
        b.floats_98[f10] = 0.0;
        for i in (0..f10).rev() {
            let next = b.floats_98[i + 1];
            b.floats_98[i] = (at(2 * i + 1) - at(2 * i)) + next;
            b.floats_b0[i] = at(2 * i + 1) + b.floats_98[i + 1];
        }
        b.total_length = b.floats_98[0];
    }
    if !prop_f32s(h, 0x482c_b45e, &mut b.floats_e8) {
        b.floats_e8 = b.floats_d0.clone();
    }
    push_rotations(&mut b.floats_d0);
    push_rotations(&mut b.floats_e8);
    if !prop_u32(h, 0x482c_b458, &mut b.min_length) {
        b.min_length = (b.span_count << 1).wrapping_add(2);
    }
    if !prop_u32(h, 0x482c_b467, &mut b.max_length) {
        b.max_length = 100_000;
    }
    prop_bool(h, 0x482c_b44f, &mut b.flag_100);
    prop_bool(h, 0x482c_b450, &mut b.flag_101);
    for (i, id) in [0x482c_b455u32, 0x482c_b456, 0x482c_b457].into_iter().enumerate() {
        if !prop_f32(h, id, &mut b.floats_104[i]) {
            b.floats_104[i] = 0.0;
        }
    }
    for (i, (id, def)) in
        [(0x482c_b45au32, 0u32), (0x482c_b45b, 100), (0x482c_b45c, 0), (0x482c_b45d, 0)].into_iter().enumerate()
    {
        if !prop_u32(h, id, &mut b.values_110[i]) {
            b.values_110[i] = def;
        }
    }
    let f120: [(u32, f32); 8] = [
        (0x482c_b471, 0.0),
        (0x482c_d460, 0.0),
        (0x482c_d461, 0.0),
        (0x482c_d462, 0.0),
        (0x482c_d463, 0.0),
        // 1176256512 = 0x461c4000.
        (0x482c_d464, 10000.0),
        (0x482c_b468, 0.0),
        (0x482c_b472, 0.0),
    ];
    for (i, (id, def)) in f120.into_iter().enumerate() {
        if !prop_f32(h, id, &mut b.floats_120[i]) {
            b.floats_120[i] = def;
        }
    }
    if let Some(p) = h.get_property(0x482c_d466) {
        // Uses only the text of the value. Past the value's count, reads give 0 rather than going out of bounds.
        let var = p.get_property_value();
        let ids = var.uint32_values();
        let at = |i: usize| ids.get(i).copied().unwrap_or(0);
        let s = ::av_lib::sl_string::SLString::from_ids(at(0), at(1), true);
        b.name = EngineString::from(s.string.as_str());
    }
    for (id, dst) in [(0x482c_b46fu32, 0usize), (0x482c_b470, 1)] {
        let pair = match h.get_property(id) {
            None => [0, 0],
            Some(p) => {
                let var = p.get_property_value();
                // Elements 0 and 1 (0 past the count, as above).
                let values = var.uint32_values();
                let a = values.first().copied().unwrap_or(0);
                let c = values.get(1).copied().unwrap_or(0);
                [a, c]
            }
        };
        if dst == 0 {
            b.pair_1b0 = pair;
        } else {
            b.pair_1b8 = pair;
        }
    }
    let mut tmp: Vec<f32> = Vec::new();
    b.block_read = 0;
    // Six floats as two points; past the vector's end the original reads the heap, the port 0.0.
    let six = |t: &Vec<f32>| -> [[f32; 3]; 2] {
        let at = |i: usize| t.get(i).copied().unwrap_or(0.0);
        [[at(0), at(1), at(2)], [at(3), at(4), at(5)]]
    };
    if prop_u32(h, 0x482c_b46b, &mut b.value_144)
        && prop_f32(h, 0x482c_b46c, &mut b.float_148)
        && prop_f32s(h, 0x482c_b469, &mut tmp)
    {
        b.vector_pairs_14c[0] = six(&tmp);
        if prop_f32s(h, 0x482c_b46a, &mut tmp) {
            b.vector_pairs_14c[1] = six(&tmp);
            if prop_f32s(h, 0x482c_b46d, &mut tmp) {
                let [p, q] = six(&tmp);
                b.vector_pairs_14c[2] = [p, q];
                // Negates the x coordinate of both points by flipping its sign bit.
                let neg = |x: f32| f32::from_bits(x.to_bits() ^ 0x8000_0000);
                b.vector_pairs_14c[3] = [[neg(p[0]), p[1], p[2]], [neg(q[0]), q[1], q[2]]];
                if prop_u32(h, 0x482c_b46e, &mut b.value_1ac) {
                    b.block_read = 1;
                }
            }
        }
    }
    // Releasing the exemplar drops `_ex`.
}

/// Key-list callback for supports loading. The exemplar's property 0xe974eaa1 is the map key, 0xe974eaa2 gives the ids, and 0xe974eaa3 gives four 2D points to which their three rotations are appended. The entry receives both vectors. The result is the `GetResource` result when the id list is empty, and 0 otherwise. If property 0xe974eaa1 is missing, the key defaults to 0.
pub fn read_support_structure_info(
    key: &PersistResourceKey,
    map: &mut framework::libcxx::UnorderedMap<u32, NetworkSupportStructInfo>,
) -> i32 {
    let mut ids: Vec<u32> = Vec::new();
    let Some((_ex, h)) = exemplar_holder(key) else { return 0 };
    let h = &*h;
    let mut k = 0u32;
    prop_u32(h, 0xe974_eaa1, &mut k);
    prop_u32s(h, 0xe974_eaa2, &mut ids);
    let mut points: Vec<f32> = Vec::new();
    prop_f32s(h, 0xe974_eaa3, &mut points);
    push_rotations(&mut points);
    let e = map.get_or_insert_with(k, Default::default);
    e.ids = ids.clone();
    e.points = points;
    i32::from(ids.is_empty())
}

/// sscanf(" %i , %i , %d , %i , %i , %d") as the macOS libc reads it: blanks skipped before
/// every number and around the commas, `%i` takes a sign and the 0x/0 prefixes, `%d` decimal;
/// the value is the 64-bit conversion (saturated) cut to an int. The answer is the count of
/// numbers read before the first mismatch (-1 for empty input).
fn scan_six(s: &[u8]) -> (i32, [i32; 6]) {
    let mut out = [0i32; 6];
    let mut p = 0usize;
    let skip = |p: &mut usize| {
        while *p < s.len() && (s[*p] == b' ' || (b'\t'..=b'\r').contains(&s[*p])) {
            *p += 1;
        }
    };
    for (n, slot) in out.iter_mut().enumerate() {
        if n > 0 {
            skip(&mut p);
            if p >= s.len() || s[p] != b',' {
                return (n.trunc::<i32>(), out);
            }
            p += 1;
        }
        skip(&mut p);
        if p >= s.len() {
            return (if n == 0 { -1 } else { n.trunc::<i32>() }, out);
        }
        let auto = n != 2 && n != 5;
        let mut q = p;
        let neg = s[q] == b'-';
        if s[q] == b'-' || s[q] == b'+' {
            q += 1;
        }
        let mut base = 10u32;
        if auto && q < s.len() && s[q] == b'0' {
            if q + 2 < s.len() && (s[q + 1] | 0x20) == b'x' && s[q + 2].is_ascii_hexdigit() {
                base = 16;
                q += 2;
            } else {
                base = 8;
            }
        }
        let start = q;
        let mut v: i128 = 0;
        while q < s.len() && (s[q] as char).is_digit(base) {
            v = (v * i128::from(base) + i128::from((s[q] as char).to_digit(base).unwrap()))
                .min(i128::from(i64::MAX) + 1);
            q += 1;
        }
        if q == start {
            return (n.trunc::<i32>(), out);
        }
        let v = if neg { (-v).max(i128::from(i64::MIN)) } else { v.min(i128::from(i64::MAX)) };
        *slot = (v.trunc::<i64>()).trunc::<i32>();
        p = q;
    }
    (6, out)
}

/// Packs one line's six numbers into a rule side.
fn rule_side(v: [i32; 6]) -> TileConflictRuleSide {
    TileConflictRuleSide {
        id: v[0].cast_unsigned(),
        a: v[1].trunc::<u8>() | if v[2] != 0 { 0x80 } else { 0 },
        value: v[3],
        b: v[4].trunc::<u8>() | if v[5] != 0 { 0x80 } else { 0 },
    }
}

/// Callback for the rule-override enumeration. Key and value are each parsed with the format " %i , %i , %d , %i , %i , %d". When both yield 6 numbers, the rule is inserted into the multimap under the key's first number, after any existing equal keys. The return value is the failed parse count, or 6 for an insert; callers do not read it. Rules are appended after equal keys with no deduplication, keeping the multimap's order. B0415's fix is on the lookup side, where `AdjustTileSubsets` indexes each long `equal_range` (`network_tool::TilePairIndex`) instead of scanning it on every patch.
/// Every parsed rule is told to the RUL2 observer ([`crate::extension_hooks::register_rul2_observer`]); with the `claim_rul2_overrides` rule published the multimap stays as it is too.
pub fn add_rule_overrides(key: &[u8], value: &[u8], rules: &mut TileConflictRules) -> i32 {
    let (n, k) = scan_six(key);
    if n != 6 {
        return n;
    }
    let (n, v) = scan_six(value);
    if n != 6 {
        return n;
    }
    let rule = NetworkTileConflictRule { first: rule_side(k), second: rule_side(v) };
    crate::extension_hooks::notify_rul2(crate::extension_hooks::Rul2Event::Rule(&rule));
    // A host claimed the override rules (`claim_rul2_overrides`): its observer keeps them, the multimap stays.
    if framework::extension::rules::with_current(|r| r.claim_rul2_overrides) {
        return 6;
    }
    rules.entry(k[0].cast_unsigned()).or_default().push(rule);
    6
}

#[cfg(test)]
mod tests_parsers;
