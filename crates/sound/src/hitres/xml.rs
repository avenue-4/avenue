//! XML serializer for `u32` property sets, plus the expat parser interfaces it relies on.
//!
//! # Writing (always available)
//!
//! Writing emits one piece at a time, in this layout:
//!
//! ```text
//! <?xml version="1.0"?>\n
//! <cGZPropertySetUint32>\n
//!    <AnyUint32 key="0x%08x" type="0x%08x">%d</AnyUint32>\n     (3-space indent)
//!    <AnySint32 …>%d</AnySint32>\n
//!    <AnyFloat32 …>%f</AnyFloat32>\n
//!    <AnyBoolean …>true|false</AnyBoolean>\n
//!    <AnyString …>raw bytes, not escaped</AnyString>\n
//! </cGZPropertySetUint32>\n
//! ```
//!
//! An empty set writes nothing and fails (the first key/value lookup fails); a value of an unknown type stops the output and fails. `AnyUint32` is printed with "%d" (signed). The root name comes from [`PROPERTY_SET_TYPE_STRING`].
//!
//! # Reading (not available in the shipped game)
//!
//! Reading looks up an expat parser class by [`CLSID_EXPAT_PARSER`] and interface [`IID_EXPAT_PARSER`], hands it the content handler, reads the whole record and calls the parser's `Parse(data, size, true)`. No parser class is registered in the shipped game, and no expat code is linked, so XML property sets can be written but never read: reading returns false. The same happens here unless a parser class is registered under [`CLSID_EXPAT_PARSER`]. [`register_mini_expat`] registers [`MiniExpat`], a small expat-like tokenizer (not a port of the real parser) that the tests use to drive the handlers.
//!
//! Handlers:
//! - `StartElement`: until the root is seen, the element name must equal "cGZPropertySetUint32" exactly (else false); afterwards the element name is ignored, attributes "key" and "type" (case-sensitive) are copied, the value text is cleared, true.
//! - `EndElement`: decrements a counter that nothing increments (it starts at 0, so it never reaches 0 again in practice: the root's end element is processed like a value with the last key/type/text); then key = AtoUint32HexA(key), switch on AtoUint32HexA(type): `AnyUint32` / `AnySint32` = `ConvertToUintPtrA`, `AnyFloat32` = (float)strtod, `AnyBoolean` = (text == "true"), `AnyString` = text; unknown type -> false.
//! - `CharData`: data made only of '\t' '\n' '\r' ' ' is ignored; anything else REPLACES the value text (not appended).
//! - CDATA and namespace callbacks return false.
//!
//! Locale: the shipped game runs with `setlocale(LC_ALL, "")`, so its float formatting and parsing follow the user's decimal separator. This port always uses the "C" locale (see [`super::text`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com;
use crate::property_set::PropertySet;
use framework::cast::*;

use super::any::{self, AnyValue};
use super::stream::{RecordReader, RecordWriter};
use super::text::{atouint32_hex, convert_to_u32, fmt_f, strtod};

/// Expat parser class id looked up when reading.
pub const CLSID_EXPAT_PARSER: u32 = 0x6B6B_01D1;
/// Interface id requested from the expat parser class.
pub const IID_EXPAT_PARSER: u32 = 0x6B6B_01CD;
/// ExpatContentHandler (`XmlT` and cPropertySetUint32XmlReader QI).
pub const IID_EXPAT_CONTENT_HANDLER: u32 = 0x4B6B_9C9B;
/// PropertySetSerializerXmlT the interface lookup (with 1): the serializer.
pub const IID_PROPERTY_SET_SERIALIZER_XML: u32 = 0xEBE7_01F3;

/// Root element name written for property sets.
pub const PROPERTY_SET_TYPE_STRING: &str = "cGZPropertySetUint32";

/// ExpatContentHandler, in vtable order. Attributes come as
/// (name, value) pairs (the original passes a NULL-terminated array and
/// the number of strings, 2 per pair).
pub trait ExpatContentHandler {
    fn handle_start_element(&self, name: &[u8], atts: &[(Vec<u8>, Vec<u8>)]) -> bool;
    fn handle_end_element(&self, name: &[u8]) -> bool;
    fn handle_char_data(&self, char_data: &[u8]) -> bool;
    fn handle_start_cdata_section(&self) -> bool;
    fn handle_end_cdata_section(&self) -> bool;
    fn handle_start_namespace_decl(&self, prefix: &[u8], uri: &[u8]) -> bool;
    fn handle_end_namespace_decl(&self, prefix: &[u8]) -> bool;
    fn handle_internal_entity_reference(&self, name: &[u8], value: &[u8]) -> bool;
    fn handle_notation_decl(&self, name: &[u8], base: &[u8], system_id: &[u8], public_id: &[u8]) -> bool;
}

/// The parser interface 0x6B6B01CD (only the two slots `XmlT` uses).
pub trait ExpatParser {
    /// Slot 0x40: `SetContentHandler`.
    fn set_content_handler(&self, handler: Rc<dyn ExpatContentHandler>) -> bool;
    /// Slot 0x18: Parse(data, len, isFinal).
    fn parse(&self, xml_bytes: &[u8], is_final: bool) -> bool;
}

// ---------------------------------------------------------------------------
// The serializer
// ---------------------------------------------------------------------------

/// The state of the XML property set serializer.
///
/// Unlike the original game, which keeps a pointer to the target set and stores into it from the
/// callbacks, the callbacks here store into the serializer's own set, which [`read`] copies into
/// the target after parsing (whether it succeeded or not), so the final content of the target is
/// the same.
#[derive(Default)]
pub struct XmlSerializer {
    /// Counter of end elements still to be matched. Decremented by the end-element handler, never
    /// incremented.
    end_count: Cell<i32>,
    /// Set once the root element has been seen.
    root_seen: Cell<bool>,
    /// The value of the "key" attribute of the current element.
    key: RefCell<Vec<u8>>,
    /// The value of the "type" attribute.
    type_: RefCell<Vec<u8>>,
    /// Character data.
    value: RefCell<Vec<u8>>,
    /// The target property set that [`read`] copies the parsed content into.
    target: PropertySet,
}

impl XmlSerializer {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// The values stored by the callbacks so far.
    pub fn target(&self) -> &PropertySet {
        &self.target
    }
}

impl ExpatContentHandler for XmlSerializer {
    fn handle_start_element(&self, name: &[u8], atts: &[(Vec<u8>, Vec<u8>)]) -> bool {
        if !self.root_seen.get() {
            if name == PROPERTY_SET_TYPE_STRING.as_bytes() {
                self.root_seen.set(true);
                return true;
            }
            return false;
        }
        for (n, v) in atts {
            if n.as_slice() == b"key" {
                *self.key.borrow_mut() = v.clone();
            } else if n.as_slice() == b"type" {
                *self.type_.borrow_mut() = v.clone();
            }
        }
        self.value.borrow_mut().clear();
        true
    }

    fn handle_end_element(&self, _name: &[u8]) -> bool {
        let c = self.end_count.get().wrapping_sub(1);
        self.end_count.set(c);
        if c == 0 {
            return true;
        }
        let key = atouint32_hex(&self.key.borrow());
        let ty = atouint32_hex(&self.type_.borrow());
        let text = self.value.borrow().clone();
        let v = match ty {
            any::TYPE_ID_UINT32 => AnyValue::Uint32(convert_to_u32(&text)),
            any::TYPE_ID_BOOLEAN => AnyValue::Boolean(any::compare_to(&text, b"true") == 0),
            any::TYPE_ID_SINT32 => AnyValue::Sint32(convert_to_u32(&text).cast_signed()),
            any::TYPE_ID_STRING => AnyValue::String(text),
            any::TYPE_ID_FLOAT32 => AnyValue::Float32(strtod(&text).to_f32_lossy()),
            _ => return false,
        };
        any::set_value(&self.target, key, &v);
        true
    }

    fn handle_char_data(&self, char_data: &[u8]) -> bool {
        // Whitespace bytes: tab, newline, carriage return and space.
        if char_data.iter().any(|&c| !matches!(c, b'\t' | b'\n' | b'\r' | b' ')) {
            *self.value.borrow_mut() = char_data.to_vec();
        }
        true
    }

    fn handle_start_cdata_section(&self) -> bool {
        false
    }
    fn handle_end_cdata_section(&self) -> bool {
        false
    }
    fn handle_start_namespace_decl(&self, _: &[u8], _: &[u8]) -> bool {
        false
    }
    fn handle_end_namespace_decl(&self, _: &[u8]) -> bool {
        false
    }
    fn handle_internal_entity_reference(&self, _: &[u8], _: &[u8]) -> bool {
        false
    }
    fn handle_notation_decl(&self, _: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> bool {
        false
    }
}

/// `data` is the whole record, already positioned at offset 0 by the generic property-set reader.
pub fn read(record: &[u8], set: &PropertySet) -> bool {
    let Some(parser) = com::create::<dyn ExpatParser>(CLSID_EXPAT_PARSER) else {
        return false;
    };
    let ser = XmlSerializer::new();
    if !parser.set_content_handler(ser.clone()) {
        return false;
    }
    let mut rec = RecordReader::new(record);
    let mut buf = vec![0u8; rec.size() as usize];
    if !rec.get_void(&mut buf) {
        return false;
    }
    let ok = parser.parse(&buf, true);
    for (k, v) in ser.target.entries() {
        set.set_raw(k, &v);
    }
    ok
}

/// Returns the success flag and the bytes written; the bytes are returned even on failure.
pub fn write(set: &PropertySet) -> (bool, Vec<u8>) {
    let mut out = RecordWriter::new();
    let Some((mut key, mut img)) = set.first_key_and_value() else {
        return (false, out.data);
    };
    out.set_void(b"<?xml version=\"1.0\"?>\n");
    let root = PROPERTY_SET_TYPE_STRING;
    out.set_void(format!("<{root}>\n").as_bytes());
    loop {
        let v = AnyValue::from_image(&img);
        let keys = format!("0x{key:08x}");
        let ty = v.type_id();
        let (open, value, close): (String, Vec<u8>, &str) = match &v {
            AnyValue::Sint32(x) => (
                format!("<AnySint32 key=\"{keys}\" type=\"0x{ty:08x}\">"),
                x.to_string().into_bytes(),
                "</AnySint32>\n",
            ),
            AnyValue::Boolean(b) => (
                format!("<AnyBoolean key=\"{keys}\" type=\"0x{ty:08x}\">"),
                (if *b { "true" } else { "false" }).as_bytes().to_vec(),
                "</AnyBoolean>\n",
            ),
            AnyValue::Uint32(x) => (
                format!("<AnyUint32 key=\"{keys}\" type=\"0x{ty:08x}\">"),
                ((*x).cast_signed()).to_string().into_bytes(),
                "</AnyUint32>\n",
            ),
            AnyValue::String(s) => {
                (format!("<AnyString key=\"{keys}\" type=\"0x{ty:08x}\">"), s.clone(), "</AnyString>\n")
            }
            AnyValue::Float32(f) => (
                format!("<AnyFloat32 key=\"{keys}\" type=\"0x{ty:08x}\">"),
                fmt_f(f64::from(*f)).into_bytes(),
                "</AnyFloat32>\n",
            ),
        };
        out.set_void(b"   ");
        out.set_void(open.as_bytes());
        out.set_void(&value);
        out.set_void(close.as_bytes());
        match set.next_key_and_value() {
            Some((k, i)) => {
                key = k;
                img = i;
            }
            None => break,
        }
    }
    out.set_void(format!("</{root}>\n").as_bytes());
    (true, out.data)
}

// ---------------------------------------------------------------------------
// MiniExpat: a stand-in parser for the tests
// ---------------------------------------------------------------------------

/// A small expat-like parser (one buffer, `is_final` assumed): XML
/// declaration / PIs / comments / DOCTYPE skipped, CDATA sections reported
/// through the CDATA callbacks, start/end/empty elements with entity-
/// decoded and whitespace-normalized attributes, character data cut the
/// way expat cuts it (each line feed and each entity or character
/// reference is its own call; CR and CRLF become LF). Handler results are
/// ignored, like expat's void callbacks; `parse` returns whether the
/// document is well formed. Not a port: the original parser is absent.
#[derive(Default)]
pub struct MiniExpat {
    handler: RefCell<Option<Rc<dyn ExpatContentHandler>>>,
}

impl ExpatParser for MiniExpat {
    fn set_content_handler(&self, handler: Rc<dyn ExpatContentHandler>) -> bool {
        *self.handler.borrow_mut() = Some(handler);
        true
    }

    fn parse(&self, xml_bytes: &[u8], _is_final: bool) -> bool {
        let Some(h) = self.handler.borrow().clone() else { return false };
        mini_expat_parse(xml_bytes, &*h)
    }
}

/// Registers [`MiniExpat`] as the parser class [`CLSID_EXPAT_PARSER`] (tests and tools only: the game has no such class). Every creation makes a new parser.
pub fn register_mini_expat() {
    com::register::<dyn ExpatParser>(CLSID_EXPAT_PARSER, || Rc::new(MiniExpat::default()) as Rc<dyn ExpatParser>);
}

fn decode_ref(r: &[u8]) -> Option<Vec<u8>> {
    match r {
        b"amp" => Some(b"&".to_vec()),
        b"lt" => Some(b"<".to_vec()),
        b"gt" => Some(b">".to_vec()),
        b"quot" => Some(b"\"".to_vec()),
        b"apos" => Some(b"'".to_vec()),
        _ if r.first() == Some(&b'#') => {
            let n = if r.get(1).map(|c| c | 0x20) == Some(b'x') {
                u32::from_str_radix(std::str::from_utf8(&r[2..]).ok()?, 16).ok()?
            } else {
                std::str::from_utf8(&r[1..]).ok()?.parse::<u32>().ok()?
            };
            let c = char::from_u32(n)?;
            let mut b = [0u8; 4];
            Some(c.encode_utf8(&mut b).as_bytes().to_vec())
        }
        _ => None,
    }
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'-' | b'.') || c >= 0x80
}

fn mini_expat_parse(d: &[u8], h: &dyn ExpatContentHandler) -> bool {
    let mut i = 0;
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut seen_root = false;
    let starts = |i: usize, p: &[u8]| d.len() >= i + p.len() && &d[i..i + p.len()] == p;
    while i < d.len() {
        if d[i] == b'<' {
            if starts(i, b"<?") {
                let Some(e) = find_from(d, i + 2, b"?>") else { return false };
                i = e + 2;
            } else if starts(i, b"<!--") {
                let Some(e) = find_from(d, i + 4, b"-->") else { return false };
                i = e + 3;
            } else if starts(i, b"<![CDATA[") {
                if stack.is_empty() {
                    return false;
                }
                let Some(e) = find_from(d, i + 9, b"]]>") else { return false };
                h.handle_start_cdata_section();
                if e > i + 9 {
                    h.handle_char_data(&d[i + 9..e]);
                }
                h.handle_end_cdata_section();
                i = e + 3;
            } else if starts(i, b"<!") {
                let Some(e) = find_from(d, i + 2, b">") else { return false };
                i = e + 1;
            } else if starts(i, b"</") {
                let mut j = i + 2;
                while j < d.len() && is_name_char(d[j]) {
                    j += 1;
                }
                let name = d[i + 2..j].to_vec();
                while j < d.len() && d[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= d.len() || d[j] != b'>' || stack.pop().as_deref() != Some(&name[..]) {
                    return false;
                }
                h.handle_end_element(&name);
                i = j + 1;
            } else {
                let mut j = i + 1;
                while j < d.len() && is_name_char(d[j]) {
                    j += 1;
                }
                if j == i + 1 || (stack.is_empty() && seen_root) {
                    return false;
                }
                let name = d[i + 1..j].to_vec();
                let mut atts = Vec::new();
                loop {
                    while j < d.len() && d[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j >= d.len() {
                        return false;
                    }
                    if d[j] == b'>' || starts(j, b"/>") {
                        break;
                    }
                    let a0 = j;
                    while j < d.len() && is_name_char(d[j]) {
                        j += 1;
                    }
                    let an = d[a0..j].to_vec();
                    while j < d.len() && d[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if an.is_empty() || j >= d.len() || d[j] != b'=' {
                        return false;
                    }
                    j += 1;
                    while j < d.len() && d[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let Some(&q) = d.get(j) else { return false };
                    if q != b'"' && q != b'\'' {
                        return false;
                    }
                    let Some(e) = d[j + 1..].iter().position(|&c| c == q).map(|p| p + j + 1) else { return false };
                    let Some(av) = attr_value(&d[j + 1..e]) else { return false };
                    atts.push((an, av));
                    j = e + 1;
                }
                seen_root = true;
                h.handle_start_element(&name, &atts);
                if d[j] == b'>' {
                    stack.push(name);
                    i = j + 1;
                } else {
                    h.handle_end_element(&name);
                    i = j + 2;
                }
            }
        } else {
            // character data: outside the root only white space is allowed
            let e = d[i..].iter().position(|&c| c == b'<').map_or(d.len(), |p| p + i);
            if stack.is_empty() {
                if d[i..e].iter().any(|c| !c.is_ascii_whitespace()) {
                    return false;
                }
            } else if !char_data(&d[i..e], h) {
                return false;
            }
            i = e;
        }
    }
    stack.is_empty() && seen_root
}

fn find_from(d: &[u8], from: usize, p: &[u8]) -> Option<usize> {
    if from > d.len() || p.len() > d.len() {
        return None;
    }
    (from..=d.len().saturating_sub(p.len())).find(|&k| &d[k..k + p.len()] == p)
}

fn attr_value(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < raw.len() {
        match raw[k] {
            b'&' => {
                let e = raw[k..].iter().position(|&c| c == b';')? + k;
                out.extend(decode_ref(&raw[k + 1..e])?);
                k = e + 1;
            }
            b'<' => return None,
            b'\r' => {
                out.push(b' ');
                k += if raw.get(k + 1) == Some(&b'\n') { 2 } else { 1 };
            }
            b'\t' | b'\n' => {
                out.push(b' ');
                k += 1;
            }
            c => {
                out.push(c);
                k += 1;
            }
        }
    }
    Some(out)
}

fn char_data(t: &[u8], h: &dyn ExpatContentHandler) -> bool {
    let mut run_start = 0;
    let mut k = 0;
    let flush = |a: usize, b: usize| {
        if b > a {
            h.handle_char_data(&t[a..b]);
        }
    };
    while k < t.len() {
        match t[k] {
            b'\n' | b'\r' => {
                flush(run_start, k);
                h.handle_char_data(b"\n");
                k += if t[k] == b'\r' && t.get(k + 1) == Some(&b'\n') { 2 } else { 1 };
                run_start = k;
            }
            b'&' => {
                flush(run_start, k);
                let Some(e) = t[k..].iter().position(|&c| c == b';').map(|p| p + k) else { return false };
                let Some(rep) = decode_ref(&t[k + 1..e]) else { return false };
                h.handle_char_data(&rep);
                k = e + 1;
                run_start = k;
            }
            _ => k += 1,
        }
    }
    flush(run_start, t.len());
    true
}

#[cfg(test)]
mod tests;
