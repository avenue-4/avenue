//! The `SimLib` token records and their resource factory: a token-record resource with typed token fields, plus two serial record IO layers, one binary and one text.
//! A record starts with a cookie (`'TKB1'` binary, `'TKT1'` text; the record's first u32), then tokens. Each token is a definition (id u32, type u16, count u16) followed by `count` values of that type. The list ends with the token `TK_TKR_End` with id 1, written with type 1, count 1 and one u32 0.
//! Token types: 1 u8, 2 u16, 3 u32, 4 i32, 5 f32, 6 i64, 7 string, 8 resource key, 9 i8, 10 i16, 11 u64, 12 f64.
//! Field value arrays are zero-filled.
//! Text tokens returned by `get_token` have a NUL appended at their end, which is dropped after the trim, so trailing blanks are not trimmed.
//! The resource the factory fills is the trait [`PersistTokenResource`], with the three slots the factory calls; the slot names are local.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::{EngineString, Object, PersistDBSerialRecord, PersistResourceKey};
use framework::cast::*;
use framework::string::{SprintfArg, sprintf};

/// Interface ID of the persist token record interface.
pub const IID_IGZ_PERSIST_TOKEN_RECORD: u32 = 0xa2ace662;
/// Interface ID of the persist token resource interface, which the factory queries for when reading.
pub const IID_IGZ_PERSIST_TOKEN_RESOURCE: u32 = 0xa2ace668;
/// Class ID of the token resource factory, which the resource manager's director creates.
pub const CLSID_SL_TOKEN_RESOURCE_FACTORY: u32 = 0x02ae197f;
/// The record's cookie, binary: "TKB1" little endian (826428244).
pub const COOKIE_BINARY: u32 = 0x3142_4b54;
/// The record's cookie, text: "TKT1" (827607892).
pub const COOKIE_TEXT: u32 = 0x3154_4b54;
/// The name of the terminating token, written after the last token when a record is written.
pub const END_TOKEN_NAME: &str = "TK_TKR_End";
/// The terminating token's id (`ReadTokensFromSerialRecord` stops at it).
pub const END_TOKEN_ID: u32 = 1;

/// PersistTokenDef: the token's id, its type (1..=12) and the number of values.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TokenDef {
    pub id: u32,
    pub type_id: u16,
    pub count: u16,
}

// ---------------------------------------------------------------------------------------------
// The IO layers
// ---------------------------------------------------------------------------------------------

/// The binary IO holds the serial record, a position starting at 4 (after the cookie) and the record's size. With `text` set, it reads the same state as text. Text tokens take the form `Name[ id, type, count ]= v, v, ` and are read byte by byte.
pub struct SLTokenIO {
    rec: Rc<dyn PersistDBSerialRecord>,
    pos: u32,
    size: u32,
    text: bool,
    /// `GetToken`'s `l49`: the last byte read (it keeps its value when a read fails).
    last: u8,
}

/// C `isspace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// sscanf("%u") / ("%lld") over the token: leading blanks, a sign, decimal digits; the value
/// (negated modulo 2^64 for '-'), `None` without a digit.
fn scan_int(s: &str) -> Option<u64> {
    let b = s.trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8)).as_bytes();
    let (neg, b) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let mut v: u64 = 0;
    for &c in &b[..digits] {
        v = v.wrapping_mul(10).wrapping_add(u64::from(c - b'0'));
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

/// sscanf("%lf"): the longest prefix (after blanks) that is a number.
fn scan_double(s: &str) -> Option<f64> {
    let t = s.trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8));
    (1..=t.len()).rev().filter(|&n| t.is_char_boundary(n)).find_map(|n| t[..n].parse::<f64>().ok())
}

impl SLTokenIO {
    /// The IO built when reading or writing tokens: the serial record, position 4 (after the cookie), and size equal to the record's size.
    pub fn new(rec: Rc<dyn PersistDBSerialRecord>, text: bool) -> Self {
        let size = rec.get_size();
        SLTokenIO { rec, pos: 4, size, text, last: 0 }
    }

    pub fn position(&self) -> u32 {
        self.pos
    }

    /// `f10 += n; f10 < f14` of the binary Read overloads.
    fn adv(&mut self, n: u32) -> bool {
        self.pos = self.pos.wrapping_add(n);
        self.pos < self.size
    }

    /// Advances the position and reads the next byte while below the size. The token ends, returning true, when that byte (or the previous one, if the read failed) equals `delim`. `;` skips to the end of the line. TAB and CR count as blanks, and LF is dropped. The token is trimmed. A failed read that does not end the token returns false.
    pub fn get_token(&mut self, delim: u8) -> Option<String> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            self.pos = self.pos.wrapping_add(1);
            let mut ok = false;
            if self.pos < self.size {
                let mut b = [0u8; 1];
                if self.rec.get_field_void(&mut b, 1) {
                    self.last = b[0];
                    ok = true;
                }
            }
            let c = self.last;
            if c == delim {
                // push_back(0) then Trim: leading blanks go, the trailing ones stay in front of the NUL.
                let s = String::from_utf8_lossy(&out).into_owned();
                return Some(s.trim_start_matches(|ch: char| ch.is_ascii() && is_space(ch as u8)).to_string());
            }
            match c {
                b';' => {
                    if !ok {
                        return None;
                    }
                    loop {
                        self.pos = self.pos.wrapping_add(1);
                        if self.pos >= self.size {
                            return None;
                        }
                        let mut b = [0u8; 1];
                        if !self.rec.get_field_void(&mut b, 1) {
                            return None;
                        }
                        self.last = b[0];
                        if b[0] == 13 {
                            break;
                        }
                    }
                    continue;
                }
                9 | 13 => {
                    self.last = b' ';
                    out.push(b' ');
                }
                10 => {}
                _ => out.push(c),
            }
            if !ok {
                return None;
            }
        }
    }

    /// Reads a delimited token and parses it as an unsigned integer. A parse failure leaves 0.
    fn read_uint_delim(&mut self, delim: u8) -> Option<u32> {
        let tok = self.get_token(delim)?;
        scan_int(&tok).map(framework::cast::IntCast::trunc::<u32>)
    }

    /// Text form: reads `name [`, then id and type (each up to `,`) and count (up to `]`), then the `=`. The name is discarded.
    /// Binary form: advances the position by 8 when below the size, then reads a u32 id and two u16 values (type, count).
    pub fn read_token_def(&mut self) -> Option<TokenDef> {
        if self.text {
            self.get_token(b'[')?;
            let id = self.read_uint_delim(b',')?;
            let type_id = self.read_uint_delim(b',')?;
            let count = self.read_uint_delim(b']')?;
            self.get_token(b'=')?;
            return Some(TokenDef { id, type_id: type_id.trunc::<u16>(), count: count.trunc::<u16>() });
        }
        if !self.adv(8) {
            return None;
        }
        let mut d = TokenDef::default();
        if !self.rec.get_field_uint32(&mut d.id) || !self.rec.get_field_uint16(&mut d.type_id) {
            return None;
        }
        self.rec.get_field_uint16(&mut d.count).then_some(d)
    }

    /// Text form writes `\r\nname[ id, type, count ]= ` as a void field write.
    /// Binary form writes the id as a u32 and returns that result. The type and count are written as u16 values without checking.
    pub fn write_token_def(&mut self, name: &str, d: &TokenDef) -> bool {
        if self.text {
            let s = sprintf(
                0,
                b"%c%c%s[ %d, %d, %d ]= ",
                &[
                    SprintfArg::Int(13),
                    SprintfArg::Int(10),
                    SprintfArg::Str(name.as_bytes()),
                    SprintfArg::Int(u64::from(d.id)),
                    SprintfArg::Int(u64::from(d.type_id)),
                    SprintfArg::Int(u64::from(d.count)),
                ],
            );
            return self.rec.set_field_void(&s);
        }
        let ok = self.rec.set_field_uint32(d.id);
        self.rec.set_field_uint16(d.type_id);
        self.rec.set_field_uint16(d.count);
        ok
    }

    fn write_text(&self, fmt: &[u8], value: SprintfArg) -> bool {
        self.rec.set_field_void(&sprintf(0, fmt, &[value]))
    }

    // ---- Read ----

    pub fn read_u8(&mut self) -> Option<u8> {
        if self.text {
            return self.read_uint_delim(b',').map(framework::cast::IntCast::trunc::<u8>);
        }
        let mut v = 0u8;
        (self.adv(1) && self.rec.get_field_uint8_ref(&mut v)).then_some(v)
    }
    pub fn read_i8(&mut self) -> Option<i8> {
        if self.text {
            return self.read_uint_delim(b',').map(|v| (v.trunc::<u8>()).cast_signed());
        }
        let mut v = 0i8;
        (self.adv(1) && self.rec.get_field_sint8(&mut v)).then_some(v)
    }
    pub fn read_u16(&mut self) -> Option<u16> {
        if self.text {
            return self.read_uint_delim(b',').map(framework::cast::IntCast::trunc::<u16>);
        }
        let mut v = 0u16;
        (self.adv(2) && self.rec.get_field_uint16(&mut v)).then_some(v)
    }
    pub fn read_i16(&mut self) -> Option<i16> {
        if self.text {
            return self.read_uint_delim(b',').map(|v| (v.trunc::<u16>()).cast_signed());
        }
        let mut v = 0i16;
        (self.adv(2) && self.rec.get_field_sint16(&mut v)).then_some(v)
    }
    pub fn read_u32(&mut self) -> Option<u32> {
        if self.text {
            return self.read_uint_delim(b',');
        }
        let mut v = 0u32;
        (self.adv(4) && self.rec.get_field_uint32(&mut v)).then_some(v)
    }
    pub fn read_i32(&mut self) -> Option<i32> {
        if self.text {
            return self.read_uint_delim(b',').map(u32::cast_signed);
        }
        let mut v = 0i32;
        (self.adv(4) && self.rec.get_field_sint32(&mut v)).then_some(v)
    }
    /// Reads a u64 in binary form in both layers, including the text one.
    pub fn read_u64(&mut self) -> Option<u64> {
        let mut v = 0u64;
        (self.adv(8) && self.rec.get_field_uint64(&mut v)).then_some(v)
    }
    pub fn read_i64(&mut self) -> Option<i64> {
        if self.text {
            let tok = self.get_token(b',')?;
            return scan_int(&tok).map(u64::cast_signed);
        }
        let mut v = 0i64;
        (self.adv(8) && self.rec.get_field_sint64(&mut v)).then_some(v)
    }
    pub fn read_f32(&mut self) -> Option<f32> {
        if self.text {
            let tok = self.get_token(b',')?;
            return scan_double(&tok).map(framework::cast::ToFloat::to_f32_lossy);
        }
        let mut v = 0f32;
        (self.adv(4) && self.rec.get_field_float32(&mut v)).then_some(v)
    }
    pub fn read_f64(&mut self) -> Option<f64> {
        if self.text {
            let tok = self.get_token(b',')?;
            return scan_double(&tok);
        }
        let mut v = 0f64;
        (self.adv(8) && self.rec.get_field_float64(&mut v)).then_some(v)
    }
    /// Text form reads a string up to the `,` delimiter.
    /// Binary form reads a string, then advances the position by its length + 4, which must not pass the size.
    pub fn read_string(&mut self) -> Option<String> {
        if self.text {
            return self.get_token(b',');
        }
        let mut s = EngineString::new();
        if !self.rec.get_field_string(&mut s) {
            return None;
        }
        self.pos = self.pos.wrapping_add(s.as_str().len().trunc::<u32>()).wrapping_add(4);
        (self.pos <= self.size).then(|| s.as_str().to_string())
    }
    /// Text form reads three u32 values. Binary form advances the position by 12 and reads the key as a field.
    pub fn read_key(&mut self) -> Option<PersistResourceKey> {
        if self.text {
            let type_id = self.read_u32()?;
            let group_id = self.read_u32()?;
            let instance_id = self.read_u32()?;
            return Some(PersistResourceKey { type_id, group_id, instance_id });
        }
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        (self.adv(12) && self.rec.get_field_res_key(&mut k)).then_some(k)
    }

    // ---- Write ----

    pub fn write_u8(&mut self, v: u8) -> bool {
        if self.text { self.write_text(b"%u, ", SprintfArg::Int(u64::from(v))) } else { self.rec.set_field_uint8(v) }
    }
    pub fn write_i8(&mut self, v: i8) -> bool {
        if self.text {
            self.write_text(b"%d, ", SprintfArg::Int(i64::from(v).cast_unsigned()))
        } else {
            self.rec.set_field_sint8(v)
        }
    }
    pub fn write_u16(&mut self, v: u16) -> bool {
        if self.text { self.write_text(b"%u, ", SprintfArg::Int(u64::from(v))) } else { self.rec.set_field_uint16(v) }
    }
    pub fn write_i16(&mut self, v: i16) -> bool {
        if self.text {
            self.write_text(b"%d, ", SprintfArg::Int(i64::from(v).cast_unsigned()))
        } else {
            self.rec.set_field_sint16(v)
        }
    }
    pub fn write_u32(&mut self, v: u32) -> bool {
        if self.text { self.write_text(b"%u, ", SprintfArg::Int(u64::from(v))) } else { self.rec.set_field_uint32(v) }
    }
    pub fn write_i32(&mut self, v: i32) -> bool {
        if self.text {
            self.write_text(b"%d, ", SprintfArg::Int(i64::from(v).cast_unsigned()))
        } else {
            self.rec.set_field_sint32(v)
        }
    }
    pub fn write_u64(&mut self, v: u64) -> bool {
        if self.text { self.write_text(b"%I64u, ", SprintfArg::Int(v)) } else { self.rec.set_field_uint64(v) }
    }
    pub fn write_i64(&mut self, v: i64) -> bool {
        if self.text {
            self.write_text(b"%I64d, ", SprintfArg::Int(v.cast_unsigned()))
        } else {
            self.rec.set_field_sint64(v)
        }
    }
    pub fn write_f32(&mut self, v: f32) -> bool {
        if self.text {
            self.write_text(b"%f, ", SprintfArg::Double(f64::from(v)))
        } else {
            self.rec.set_field_float32(v)
        }
    }
    pub fn write_f64(&mut self, v: f64) -> bool {
        if self.text { self.write_text(b"%g, ", SprintfArg::Double(v)) } else { self.rec.set_field_float64(v) }
    }
    pub fn write_string(&mut self, v: &str) -> bool {
        if self.text {
            self.write_text(b"%s, ", SprintfArg::Str(v.as_bytes()))
        } else {
            self.rec.set_field_string(&EngineString::from_str(v))
        }
    }
    /// Text form writes the key as three u32 values. Binary form writes it as a single resource-key field.
    pub fn write_key(&mut self, k: &PersistResourceKey) -> bool {
        if self.text {
            let a = self.write_u32(k.type_id);
            let b = self.write_u32(k.group_id);
            let c = self.write_u32(k.instance_id);
            return a && b && c;
        }
        self.rec.set_field_res_key(k)
    }
}

// ---------------------------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------------------------

/// The values of a `cSLTokenField<T>` (`new T[count]`).
#[derive(Clone, PartialEq, Debug)]
pub enum FieldData {
    U8(Vec<u8>),
    U16(Vec<u16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    I64(Vec<i64>),
    Str(Vec<String>),
    Key(Vec<PersistResourceKey>),
    I8(Vec<i8>),
    I16(Vec<i16>),
    U64(Vec<u64>),
    F64(Vec<f64>),
}

/// The token definition, the name (a string that `SetTokenString` sets) and the values.
#[derive(Clone, Debug)]
pub struct SLTokenField {
    pub def: TokenDef,
    pub name: String,
    pub data: FieldData,
}

macro_rules! read_all {
    ($io:expr, $v:expr, $m:ident) => {{
        for x in $v.iter_mut() {
            match $io.$m() {
                Some(r) => *x = r,
                None => return false,
            }
        }
        true
    }};
}
macro_rules! write_all {
    ($io:expr, $v:expr, $m:ident) => {{
        for x in $v.iter() {
            if !$io.$m(x.clone()) {
                return false;
            }
        }
        true
    }};
}

impl SLTokenField {
    /// Creates a field for the token definition. The type selects the value type, and `count` values are zeroed. Returns `None` for a type outside 1..=12.
    pub fn new(def: TokenDef) -> Option<Self> {
        let n = def.count as usize;
        let data = match def.type_id {
            1 => FieldData::U8(vec![0; n]),
            2 => FieldData::U16(vec![0; n]),
            3 => FieldData::U32(vec![0; n]),
            4 => FieldData::I32(vec![0; n]),
            5 => FieldData::F32(vec![0.0; n]),
            6 => FieldData::I64(vec![0; n]),
            7 => FieldData::Str(vec![String::new(); n]),
            8 => FieldData::Key(vec![PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }; n]),
            9 => FieldData::I8(vec![0; n]),
            10 => FieldData::I16(vec![0; n]),
            11 => FieldData::U64(vec![0; n]),
            12 => FieldData::F64(vec![0.0; n]),
            _ => return None,
        };
        Some(SLTokenField { def, name: String::new(), data })
    }

    /// Reads each value in order through the IO's reader for its type. The first failure stops and returns false.
    pub fn read_data(&mut self, io: &mut SLTokenIO) -> bool {
        match &mut self.data {
            FieldData::U8(v) => read_all!(io, v, read_u8),
            FieldData::U16(v) => read_all!(io, v, read_u16),
            FieldData::U32(v) => read_all!(io, v, read_u32),
            FieldData::I32(v) => read_all!(io, v, read_i32),
            FieldData::F32(v) => read_all!(io, v, read_f32),
            FieldData::I64(v) => read_all!(io, v, read_i64),
            FieldData::Str(v) => read_all!(io, v, read_string),
            FieldData::Key(v) => read_all!(io, v, read_key),
            FieldData::I8(v) => read_all!(io, v, read_i8),
            FieldData::I16(v) => read_all!(io, v, read_i16),
            FieldData::U64(v) => read_all!(io, v, read_u64),
            FieldData::F64(v) => read_all!(io, v, read_f64),
        }
    }

    /// Writes each value through the IO's writer for its type.
    pub fn write_data(&self, io: &mut SLTokenIO) -> bool {
        match &self.data {
            FieldData::U8(v) => write_all!(io, v, write_u8),
            FieldData::U16(v) => write_all!(io, v, write_u16),
            FieldData::U32(v) => write_all!(io, v, write_u32),
            FieldData::I32(v) => write_all!(io, v, write_i32),
            FieldData::F32(v) => write_all!(io, v, write_f32),
            FieldData::I64(v) => write_all!(io, v, write_i64),
            FieldData::Str(v) => {
                for x in v {
                    if !io.write_string(x) {
                        return false;
                    }
                }
                true
            }
            FieldData::Key(v) => {
                for x in v {
                    if !io.write_key(x) {
                        return false;
                    }
                }
                true
            }
            FieldData::I8(v) => write_all!(io, v, write_i8),
            FieldData::I16(v) => write_all!(io, v, write_i16),
            FieldData::U64(v) => write_all!(io, v, write_u64),
            FieldData::F64(v) => write_all!(io, v, write_f64),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// cSLTokenRecord
// ---------------------------------------------------------------------------------------------

/// The record holds the serial record, the cookie, whether it is initialized, whether it uses text format, whether it is written on shutdown, and the fields keyed by token id.
pub struct SLTokenRecord {
    rec: RefCell<Option<Rc<dyn PersistDBSerialRecord>>>,
    cookie: Cell<u32>,
    inited: Cell<bool>,
    is_text: Cell<bool>,
    write_mode: Cell<bool>,
    fields: RefCell<BTreeMap<u32, SLTokenField>>,
}

/// The typed Get/Set of the record, over `cSLTokenField<T>::Get/Set(T&, index)`: the same-type slot only
/// (every other slot of a field is `xor eax, eax`; the u8/u16/u32/i32/i64/f32/f64/string/key fields answer
/// their own slot, the i8/i16/u64 fields none). The index must be below the count.
macro_rules! typed_access {
    ($(($get:ident, $set:ident, $ty:ty, $var:ident, $cast:ty)),* $(,)?) => {
        $(
            #[doc = concat!("cSLTokenRecord::", stringify!($get), ": GetField, then the field's Get of this type at `idx`.")]
            // Generic over every field type: the casts between them are the field's stored conversions.
            #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
            pub fn $get(&self, def: &TokenDef, out: &mut $ty, idx: u32) -> bool {
                let fields = self.fields.borrow();
                let Some(f) = Self::get_field_in(&fields, *def) else { return false };
                match &f.data {
                    FieldData::$var(v) if (idx as usize) < v.len() => {
                        *out = v[idx as usize] as $cast as $ty;
                        true
                    }
                    _ => false,
                }
            }
            #[doc = concat!("cSLTokenRecord::", stringify!($set), ": GetField, else CreateField (false when it fails), then the field's Set at `idx`.")]
            // Generic over every field type: the casts between them are the field's stored conversions.
            #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
            pub fn $set(&self, def: &TokenDef, v: &$ty, idx: u32) -> bool {
                if !self.get_or_create(*def) {
                    return false;
                }
                let mut fields = self.fields.borrow_mut();
                match &mut fields.get_mut(&def.id).expect("field").data {
                    FieldData::$var(d) if (idx as usize) < d.len() => {
                        d[idx as usize] = *v as $cast as _;
                        true
                    }
                    _ => false,
                }
            }
        )*
    };
}

impl SLTokenRecord {
    /// Creates a new empty record with refcount 1, wrapped in `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new(SLTokenRecord {
            rec: RefCell::new(None),
            cookie: Cell::new(0),
            inited: Cell::new(false),
            is_text: Cell::new(false),
            write_mode: Cell::new(false),
            fields: RefCell::new(BTreeMap::new()),
        })
    }

    fn io(&self, rec: &Rc<dyn PersistDBSerialRecord>, text: bool) -> SLTokenIO {
        SLTokenIO::new(rec.clone(), text)
    }

    /// Returns false if already initialized. Otherwise keeps the record (adding a reference), marks it not written on shutdown, and stores the cookie. `'TKT1'` reads tokens as text and `'TKB1'` as binary, both reading the serial record from position 4. Any other cookie leaves it uninitialized. Returns the initialized flag. Shutdown clears the flag.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers hand over a concrete record that coerces to the trait object"
    )]
    pub fn init_read_with_cookie(&self, rec: Rc<dyn PersistDBSerialRecord>, cookie: u32) -> bool {
        if self.inited.get() {
            return false;
        }
        self.write_mode.set(false);
        *self.rec.borrow_mut() = Some(rec.clone());
        self.cookie.set(cookie);
        if cookie == COOKIE_TEXT {
            self.is_text.set(true);
            let mut io = self.io(&rec, true);
            self.inited.set(self.read_tokens(&mut io));
        } else if cookie == COOKIE_BINARY {
            self.is_text.set(false);
            let mut io = self.io(&rec, false);
            self.inited.set(self.read_tokens(&mut io));
        }
        if !self.inited.get() {
            self.shutdown();
        }
        self.inited.get()
    }

    /// As above, with the cookie taken from the record's first u32 (0 when that read fails). The text/binary flag is set before the tokens are read.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers hand over a concrete record that coerces to the trait object"
    )]
    pub fn init_read(&self, rec: Rc<dyn PersistDBSerialRecord>) -> bool {
        if self.inited.get() {
            return false;
        }
        *self.rec.borrow_mut() = Some(rec.clone());
        self.write_mode.set(false);
        let mut cookie = 0u32;
        if !rec.get_field_uint32(&mut cookie) {
            cookie = 0;
        }
        self.cookie.set(cookie);
        if cookie == COOKIE_TEXT || cookie == COOKIE_BINARY {
            self.is_text.set(cookie == COOKIE_TEXT);
            let mut io = self.io(&rec, cookie == COOKIE_TEXT);
            self.inited.set(self.read_tokens(&mut io));
        }
        if !self.inited.get() {
            self.shutdown();
        }
        self.inited.get()
    }

    /// Returns false if already initialized. Otherwise marks it initialized, sets text format, marks it written on shutdown, sets the cookie to `'TKT1'`, and keeps a reference to the record. Returns true.
    pub fn init_write_text(&self, rec: Rc<dyn PersistDBSerialRecord>) -> bool {
        self.init_write(rec, true)
    }

    /// As the text variant, but with cookie `'TKB1'` and text format off.
    pub fn init_write_binary(&self, rec: Rc<dyn PersistDBSerialRecord>) -> bool {
        self.init_write(rec, false)
    }

    fn init_write(&self, rec: Rc<dyn PersistDBSerialRecord>, text: bool) -> bool {
        if self.inited.get() {
            return false;
        }
        self.inited.set(true);
        self.is_text.set(text);
        self.write_mode.set(true);
        self.cookie.set(if text { COOKIE_TEXT } else { COOKIE_BINARY });
        *self.rec.borrow_mut() = Some(rec);
        true
    }

    /// Returns the serial record's own key, or none without a record.
    pub fn get_key(&self) -> Option<PersistResourceKey> {
        let rec = self.rec.borrow();
        let r = rec.as_ref()?;
        Some(r.as_igz_persist_db_record()?.get_key())
    }

    /// Returns 0 until initialized, then the cookie.
    pub fn get_cookie(&self) -> u32 {
        if !self.inited.get() {
            return 0;
        }
        self.cookie.get()
    }

    /// Whether the record uses text format.
    pub fn is_record_format_text(&self) -> bool {
        self.is_text.get()
    }

    /// Whether the record is initialized.
    pub fn is_initialized(&self) -> bool {
        self.inited.get()
    }

    /// If the record is written on shutdown, sets the cookie for its format (`'TKT1'` or `'TKB1'`). If that succeeds, writes the tokens to the record through an IO over it. Then releases the record, deletes every field, and clears the initialized flag.
    pub fn shutdown(&self) {
        let rec = self.rec.borrow_mut().take();
        if let Some(rec) = rec
            && self.write_mode.get()
        {
            let text = self.is_text.get();
            let ok = rec.set_field_uint32(if text { COOKIE_TEXT } else { COOKIE_BINARY });
            let mut io = self.io(&rec, text);
            if ok {
                self.write_tokens(&mut io);
            }
        }
        self.fields.borrow_mut().clear();
        self.inited.set(false);
    }

    /// Reads token definitions until the end token (id 1), which finishes with true. Otherwise creates the field and reads its data, repeating while both succeed. Creation fails, returning false, when it fails or when a token with that id already exists.
    pub fn read_tokens(&self, io: &mut SLTokenIO) -> bool {
        loop {
            let Some(def) = io.read_token_def() else { return false };
            if def.id == END_TOKEN_ID {
                return true;
            }
            if !self.create_field(&def) {
                return false;
            }
            let mut field = self.fields.borrow_mut().remove(&def.id).expect("created");
            let ok = field.read_data(io);
            self.fields.borrow_mut().insert(def.id, field);
            if !ok {
                return false;
            }
        }
    }

    /// Writes each field in id order: its definition with its name, then its data. Stops with false at the first failure. Then writes the end token `TK_TKR_End` with id 1, type 1, count 1, and a single u32 0.
    pub fn write_tokens(&self, io: &mut SLTokenIO) -> bool {
        for f in self.fields.borrow().values() {
            if !io.write_token_def(&f.name, &f.def) || !f.write_data(io) {
                return false;
            }
        }
        let end = TokenDef { id: END_TOKEN_ID, type_id: 1, count: 1 };
        if !io.write_token_def(END_TOKEN_NAME, &end) {
            return false;
        }
        io.write_u32(0)
    }

    /// Returns the field with `def`'s id if its definition matches.
    fn get_field_in(fields: &BTreeMap<u32, SLTokenField>, def: TokenDef) -> Option<&SLTokenField> {
        fields.get(&def.id).filter(|f| f.def == def)
    }

    /// A count of 0 returns false. If a field with that id has the same definition, it is kept and false is returned. If it has a different definition, that field is deleted first. A type outside 1..=12 returns false, after the delete. Otherwise the new field is stored and true is returned.
    pub fn create_field(&self, def: &TokenDef) -> bool {
        if def.count == 0 {
            return false;
        }
        let mut fields = self.fields.borrow_mut();
        if let Some(f) = fields.get(&def.id) {
            if f.def == *def {
                return false;
            }
            fields.remove(&def.id);
        }
        match SLTokenField::new(*def) {
            Some(f) => {
                fields.insert(def.id, f);
                true
            }
            None => false,
        }
    }

    /// `GetField`(...) || CreateField(...): what every Set* does first.
    fn get_or_create(&self, def: TokenDef) -> bool {
        if Self::get_field_in(&self.fields.borrow(), def).is_some() {
            return true;
        }
        self.create_field(&def)
    }

    /// True when a field with the same id, type and count exists.
    pub fn is_token_available(&self, def: &TokenDef) -> bool {
        Self::get_field_in(&self.fields.borrow(), *def).is_some()
    }

    /// Sets the field's name to the string. Returns false when there is no such field.
    pub fn set_token_string(&self, def: &TokenDef, s: &str) -> bool {
        let mut fields = self.fields.borrow_mut();
        match fields.get_mut(&def.id).filter(|f| f.def == *def) {
            Some(f) => {
                f.name = s.to_string();
                true
            }
            None => false,
        }
    }

    /// The token's name, for the tests and the text writer.
    pub fn token_name(&self, def: &TokenDef) -> Option<String> {
        Self::get_field_in(&self.fields.borrow(), *def).map(|f| f.name.clone())
    }

    typed_access! {
        (get_field_uint8, set_field_uint8, u8, U8, u8),
        (get_field_sint8, set_field_sint8, i8, U8, u8),
        (get_field_uint16, set_field_uint16, u16, U16, u16),
        (get_field_sint16, set_field_sint16, i16, U16, u16),
        (get_field_uint32, set_field_uint32, u32, U32, u32),
        (get_field_sint32, set_field_sint32, i32, I32, i32),
        (get_field_uint64, set_field_uint64, u64, I64, i64),
        (get_field_sint64, set_field_sint64, i64, I64, i64),
        (get_field_float32, set_field_float32, f32, F32, f32),
        (get_field_float64, set_field_float64, f64, F64, f64),
    }

    /// Gets the string field's value at `idx`.
    pub fn get_field_string(&self, def: &TokenDef, out: &mut EngineString, idx: u32) -> bool {
        let fields = self.fields.borrow();
        let Some(f) = Self::get_field_in(&fields, *def) else { return false };
        match &f.data {
            FieldData::Str(v) if (idx as usize) < v.len() => {
                *out = EngineString::from_str(&v[idx as usize]);
                true
            }
            _ => false,
        }
    }
    /// Sets the string field's value at `idx`.
    pub fn set_field_string(&self, def: &TokenDef, v: &EngineString, idx: u32) -> bool {
        if !self.get_or_create(*def) {
            return false;
        }
        let mut fields = self.fields.borrow_mut();
        match &mut fields.get_mut(&def.id).expect("field").data {
            FieldData::Str(d) if (idx as usize) < d.len() => {
                d[idx as usize] = v.as_str().to_string();
                true
            }
            _ => false,
        }
    }
    /// Gets the resource-key field's value at `idx`.
    pub fn get_field_res_key(&self, def: &TokenDef, out: &mut PersistResourceKey, idx: u32) -> bool {
        let fields = self.fields.borrow();
        let Some(f) = Self::get_field_in(&fields, *def) else { return false };
        match &f.data {
            FieldData::Key(v) if (idx as usize) < v.len() => {
                *out = v[idx as usize];
                true
            }
            _ => false,
        }
    }
    /// Sets the resource-key field's value at `idx`.
    pub fn set_field_res_key(&self, def: &TokenDef, v: &PersistResourceKey, idx: u32) -> bool {
        if !self.get_or_create(*def) {
            return false;
        }
        let mut fields = self.fields.borrow_mut();
        match &mut fields.get_mut(&def.id).expect("field").data {
            FieldData::Key(d) if (idx as usize) < d.len() => {
                d[idx as usize] = *v;
                true
            }
            _ => false,
        }
    }
}

impl Drop for SLTokenRecord {
    /// Shuts the record down.
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl framework::object::InterfaceId for SLTokenRecord {
    const IID: u32 = IID_IGZ_PERSIST_TOKEN_RECORD;
}
framework::role_slot!(SLTokenRecord);

impl Object for SLTokenRecord {
    // The persist token record has no separate interface type. The class itself is its face (see ARCHITECTURE.md, Type-safe seams), and it answers the persist token record interface ID.
    framework::interfaces! { SLTokenRecord {
        dyn Object,
        struct SLTokenRecord,
    } }
}

// ---------------------------------------------------------------------------------------------
// cSLTokenResourceFactory
// ---------------------------------------------------------------------------------------------

/// Interface a persist resource implements to take part in token serialization. The token factory calls its serial read and serial write methods on the resource.
pub trait PersistTokenResource: Object {
    /// Reads the resource from the token record; the factory's `SerialRead` result.
    fn read_tokens(&self, rec: &Rc<SLTokenRecord>) -> bool;
    /// Writes the resource into the (initialized for writing) token record; the
    /// factory's `SerialWrite` result.
    fn write_tokens(&self, rec: &Rc<SLTokenRecord>) -> bool;
    /// Whether the resource wants the text format (`'TKT1'`) rather than binary.
    fn is_text_format(&self) -> bool;
}
framework::interface_id!(dyn PersistTokenResource = IID_IGZ_PERSIST_TOKEN_RESOURCE);

/// cSLTokenResourceFactory (vtable `0x10_0ab9`..., a PersistResourceFactory): no state.
pub struct SLTokenResourceFactory;

impl SLTokenResourceFactory {
    /// Reads the cookie (a u32) from the serial record, returning 0 if the field cannot be read.
    pub fn read_cookie(rec: &dyn PersistDBSerialRecord) -> u32 {
        let mut v = 0u32;
        if rec.get_field_uint32(&mut v) { v } else { 0 }
    }

    /// Creates an instance of the class registered under the resource's type ID. Returns None when the global class manager is unavailable or creation fails. The class registered under the resource's type is the resource itself.
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let fw = ctx().try_fw()?;
        let obj = fw.com_ref().get_class_object_rc(type_id, iid)?;
        obj.by_id(iid)
    }

    /// Reads token data through the resource. Returns false if the resource does not implement the token-resource interface. Reads the cookie; if it is 0 there is nothing to read and this returns true. Otherwise builds a token record initialized for reading with the cookie (returning false if that fails), hands it to the resource, and returns the resource's result. The record is released afterwards.
    pub fn serial_read<U: Object + ?Sized>(&self, res: &Rc<U>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(tok) = framework::object::role::<dyn PersistTokenResource, _>(res) else {
            return false;
        };
        let cookie = Self::read_cookie(&**rec);
        if cookie == 0 {
            return true;
        }
        let rc = rec.clone();
        let record = SLTokenRecord::new();
        record.init_read_with_cookie(rc, cookie) && tok.read_tokens(&record)
    }

    /// Writes token data through the resource. Returns false if the resource does not implement the token-resource interface. Creates a token record initialized for writing: text format when the resource reports that it wants text output, otherwise binary format, in which case the serial record is kept alive by an added reference. The record is handed to the resource and this returns the resource's result. When the record is released, the tokens are written out (shutdown).
    pub fn serial_write<U: Object + ?Sized>(&self, res: &Rc<U>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(tok) = framework::object::role::<dyn PersistTokenResource, _>(res) else {
            return false;
        };
        let rc = rec.clone();
        let record = SLTokenRecord::new();
        if tok.is_text_format() {
            record.init_write_text(rc);
        } else {
            record.init_write_binary(rc);
        }
        let ok = tok.write_tokens(&record);
        record.shutdown();
        ok
    }
}

#[cfg(test)]
mod tests;
