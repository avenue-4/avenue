//! An expat-style content handler for documents like `<PropertyUint32Uint32 Name="Volume" Value="12"/>`, storing into a property set of `u32` under the key `CRC24(Name, false) | 0xFF000000`.
//! In this port it is never driven: `read_xml` returns false, nothing supplies the target set (it stays unset), and nothing calls the callbacks, because no XML parser is linked (see [`super::xml`]). [`PropertySetUint32XmlReader::set_target_for_tests`] gives it a set so the callbacks can be exercised.
//! Callbacks:
//! - `StartElement`: clears the character data, then records each attribute into a map of name to value. The map is not cleared here, so attributes accumulate until an `EndElement` clears it. The attribute count (two per pair) drives the loop.
//! - `CharData`: appends `strlen(data)` bytes; the length argument is ignored. Expat data is not NUL-terminated, so reading past the slice is undefined; here the slice is used up to its first NUL.
//! - `EndElement`: the value is the character data, overridden by a "Value" attribute; the name is the "Name" attribute (case-sensitive). Then it dispatches on the element name (exact, case-sensitive):
//!   - `PropertyStringString`: nothing.
//!   - `PropertyUint32String`: if the name or value is non-empty, `AnyString`.
//!   - `PropertyUint32Uint32`: the value must start with an ASCII digit, otherwise the callback returns false without clearing the attribute map; then `AnyUint32` with the value parsed as a `uintptr`.
//!   - `PropertyUint32Float32`: same digit check, then `AnyFloat32` with the value converted as described in [`variant_string_to_f32`].
//!   - anything else: nothing.
//!     Every path except the two digit-check failures clears the map and returns true.
//! - The other callbacks return true.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::com::Object;
use crate::property_set::PropertySet;
use framework::cast::*;

use super::any::{self, AnyValue};
use super::text::{atoi64, atouint64_hex, c_str, convert_to_u32, is_digit, is_xdigit, strtod_english};
use super::xml::{ExpatContentHandler, IID_EXPAT_CONTENT_HANDLER};

/// cHitManCOMDirector AddCls(-1415549196, `cPropertySetUint32XmlReader::Create`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_PROPERTY_SET_UINT32_XML_READER: u32 = -1415549196i32 as u32;
/// PropertySetUint32XmlReader (the interface lookup case 0xCBA0711A).
pub const IID_PROPERTY_SET_UINT32_XML_READER: u32 = 0xCBA0_711A;

/// The key of a named property: `CRC24(name, false) | 0xFF000000`.
pub fn name_key(name: &[u8]) -> u32 {
    framework::crc24(name, false) | 0xFF00_0000
}

pub struct PropertySetUint32XmlReader {
    /// The property set that values are stored into.
    /// Never set by the original game.
    target: RefCell<Option<Rc<PropertySet>>>,
    /// Attribute map (ordered by a string comparison, irrelevant
    /// here: only "Name" and "Value" are looked up).
    attributes: RefCell<BTreeMap<Vec<u8>, Vec<u8>>>,
    /// Character data.
    text: RefCell<Vec<u8>>,
}

impl PropertySetUint32XmlReader {
    pub fn new() -> Rc<Self> {
        Rc::new(PropertySetUint32XmlReader {
            target: RefCell::new(None),
            attributes: RefCell::new(BTreeMap::new()),
            text: RefCell::new(Vec::new()),
        })
    }

    /// Returns false and does nothing; no XML is parsed here.
    pub fn read_xml(&self, _set: &Rc<PropertySet>, _stream: &[u8]) -> bool {
        false
    }

    /// Not in the original: gives the callbacks a set to store into.
    pub fn set_target_for_tests(&self, set: Rc<PropertySet>) {
        *self.target.borrow_mut() = Some(set);
    }

    /// Stores the value into `target`; the original dereferences NULL when no set was
    /// given (undefined): here nothing is stored.
    fn store(&self, key: u32, v: &AnyValue) {
        let t = self.target.borrow().clone();
        if let Some(set) = t {
            any::set_value(&set, key, v);
        }
    }
}

crate::concrete_face!(PropertySetUint32XmlReader = IID_PROPERTY_SET_UINT32_XML_READER);

impl Object for PropertySetUint32XmlReader {
    // The reader and the content handler are the same object: the base and reader interfaces and the handler interface all answer it.
    framework::interfaces! { PropertySetUint32XmlReader {
        dyn Object,
        id IID_PROPERTY_SET_UINT32_XML_READER => |s| s.clone() as framework::DynObj,
        id IID_EXPAT_CONTENT_HANDLER => |s| s.clone() as framework::DynObj,
    } }
}

impl ExpatContentHandler for PropertySetUint32XmlReader {
    fn handle_start_element(&self, _name: &[u8], atts: &[(Vec<u8>, Vec<u8>)]) -> bool {
        self.text.borrow_mut().clear();
        let mut m = self.attributes.borrow_mut();
        for (n, v) in atts {
            // The original copies both strings through strlen().
            m.insert(c_str(n).to_vec(), c_str(v).to_vec());
        }
        true
    }

    fn handle_end_element(&self, name: &[u8]) -> bool {
        let mut value = self.text.borrow().clone();
        let mut pname: Vec<u8> = Vec::new();
        for (k, v) in self.attributes.borrow().iter() {
            if k.as_slice() == b"Name" {
                pname = v.clone();
            } else if k.as_slice() == b"Value" {
                value = v.clone();
            }
        }
        let name = c_str(name);
        let digit_first = |v: &[u8]| !v.is_empty() && is_digit(v[0]);
        // `PropertyStringString` is listed on its own to record that the original ignores it, like any unknown tag.
        #[allow(clippy::match_same_arms)]
        match name {
            b"PropertyStringString" => {}
            b"PropertyUint32String" => {
                if !pname.is_empty() || !value.is_empty() {
                    self.store(name_key(&pname), &AnyValue::String(value));
                }
            }
            b"PropertyUint32Uint32" => {
                if !digit_first(&value) {
                    return false;
                }
                self.store(name_key(&pname), &AnyValue::Uint32(convert_to_u32(&value)));
            }
            b"PropertyUint32Float32" => {
                if !digit_first(&value) {
                    return false;
                }
                self.store(name_key(&pname), &AnyValue::Float32(variant_string_to_f32(&value)));
            }
            _ => {}
        }
        self.attributes.borrow_mut().clear();
        true
    }

    fn handle_char_data(&self, char_bytes: &[u8]) -> bool {
        self.text.borrow_mut().extend_from_slice(c_str(char_bytes));
        true
    }

    fn handle_start_cdata_section(&self) -> bool {
        true
    }
    fn handle_end_cdata_section(&self) -> bool {
        true
    }
    fn handle_start_namespace_decl(&self, _: &[u8], _: &[u8]) -> bool {
        true
    }
    fn handle_end_namespace_decl(&self, _: &[u8]) -> bool {
        true
    }
    fn handle_internal_entity_reference(&self, _: &[u8], _: &[u8]) -> bool {
        true
    }
    fn handle_notation_decl(&self, _: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> bool {
        true
    }
}

/// Converts a string to a float32 value:
/// - "t" / "true" give 1, "f" / "false" give 0 (whole string, case-sensitive).
/// - Length >= 3, the third character is a hex digit, and the string starts with "0x": parsed as a hex u64.
/// - Otherwise scan for digits, '.', '-' and 'e'/'E', stopping at a second '.', '-' or exponent, or an exponent before any digit. Without a '.' before the exponent and without an exponent it is an integer (signed if a '-' was seen); otherwise it is parsed as an f64 in English decimal format.
/// - The result is then converted to f32 from u64, i64 or f64.
pub fn variant_string_to_f32(s: &[u8]) -> f32 {
    enum Num {
        U(u64),
        I(i64),
        F(f64),
    }
    let n = if s == b"t" || s == b"true" {
        Num::U(1)
    } else if s == b"f" || s == b"false" {
        Num::U(0)
    } else if s.len() >= 3 && is_xdigit(s[2]) && s.starts_with(b"0x") {
        Num::U(atouint64_hex(s))
    } else {
        let (mut minus, mut exp, mut dot, mut exp_dot, mut exp_minus, mut digit) =
            (false, false, false, false, false, false);
        for &c in s {
            if is_digit(c) {
                digit = true;
            }
            if c == b'.' {
                if exp {
                    if exp_dot {
                        break;
                    }
                    exp_dot = true;
                } else {
                    if dot {
                        break;
                    }
                    dot = true;
                }
            }
            if c == b'-' {
                if exp {
                    if exp_minus {
                        break;
                    }
                    exp_minus = true;
                } else {
                    if minus {
                        break;
                    }
                    minus = true;
                }
            }
            if c == b'e' || c == b'E' {
                if exp || !digit {
                    break;
                }
                exp = true;
            }
        }
        if !exp && !dot {
            let v = atoi64(s);
            if minus { Num::I(v) } else { Num::U(v.cast_unsigned()) }
        } else {
            Num::F(strtod_english(s))
        }
    };
    match n {
        Num::U(v) => v.to_f32_lossy(),
        Num::I(v) => v.to_f32_lossy(),
        Num::F(v) => v.to_f32_lossy(),
    }
}

#[cfg(test)]
mod tests;
