//! Property view window for the game property panel.
//! Memory is managed by Rust: the window is an `Rc` whose count replaces AddRef/Release. The current edit view is a `Weak` reference, and the property passed to the constructor is held as an `Rc`.
//! String arguments are `EngineString` (UTF-8 `String`). The helpers below work on its bytes.
//! The scratch array in `get_default_value` is a `Vec`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{CString, c_char, c_int};
use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::*;
use av_win::com;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::combo::{WinComboInterface, as_combo};
use av_win::controls::flat_rect::as_flat_rect;
use av_win::controls::text::query_text;
use av_win::controls::text_edit::query_text_edit;
use av_win::draw::FontInterface;
use av_win::flags::INITIALIZED;
use av_win::ids;
use av_win::message::Message;
use av_win::services;
use av_win::win::{WinInterface, WinRef, Window, base, finish_new};
use framework::string::EngineString;

use ::av_lib::property::Property;
use ::av_lib::sl_buffer::SLBuffer;
use framework::cast::*;

// libc and string helpers used by the functions below.

/// The bytes `ToChar()` would give: the `std::string` up to the first NUL (strtoul/atoi/the
/// first-char tests stop there).
fn c_bytes(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    &s[..n]
}

/// First byte of `ToChar()` (0 for an empty string, the terminator).
fn first(s: &[u8]) -> u8 {
    s.first().copied().unwrap_or(0)
}

/// Parses text as an unsigned integer. Base 16 applies if the text starts with '0x' or '0X', or if an A-F or a-f letter appears before the first byte that is neither a digit nor a hex letter. Otherwise base 10 applies. Parsing then uses `strtoul`.
/// Matches the private copy in `sc_res_exemplar_factory.rs`; there is no shared version yet.
fn convert_to_uint_ptr_a(s: &[u8]) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s)
}

/// libc atoi, the one the original imports.
fn c_atoi(s: &[u8]) -> i32 {
    av_core::cstr::atoi(s)
}

/// AtofEnglishA(char const*) (`framework::xglobal`).
fn atof_english(s: &[u8]) -> f64 {
    framework::xglobal::parse_float_english(c_bytes(s))
}

/// Strips leading spaces and tabs.
fn ltrim(s: &mut Vec<u8>) {
    let n = s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len());
    s.drain(..n);
}

/// Strips trailing spaces and tabs.
fn rtrim(s: &mut Vec<u8>) {
    while matches!(s.last(), Some(b' ' | b'\t')) {
        s.pop();
    }
}

/// If the delimiter occurs, returns the text before its first occurrence and removes that text and the delimiter from `s`. If it does not occur, returns an empty string and leaves `s` unchanged.
/// Matches `av_win::controls::tooltip::split_token`.
fn split_token(s: &mut Vec<u8>, delim: &[u8]) -> Vec<u8> {
    if delim.is_empty() {
        return s.clone();
    }
    match s.windows(delim.len()).position(|w| w == delim) {
        None => Vec::new(),
        Some(p) => {
            let token = s[..p].to_vec();
            s.drain(..p + delim.len());
            token
        }
    }
}

/// Uppercases each byte, ASCII letters only (C locale).
fn make_upper(s: &mut [u8]) {
    s.make_ascii_uppercase();
}

fn to_bytes(s: &EngineString) -> Vec<u8> {
    s.as_str().as_bytes().to_vec()
}

fn to_rz(s: &[u8]) -> EngineString {
    EngineString::from_str(&String::from_utf8_lossy(s))
}

/// The single-space delimiter used by the splitters below.
const SPACE: &[u8] = b" ";

// ---------------------------------------------------------------------------------------------
// Statics of cSCPropertyView
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// Map from exemplar filter key to filter value. Starts empty.
    static EXEMPLAR_FILTERS: RefCell<BTreeMap<u32, u32>> = const { RefCell::new(BTreeMap::new()) };
    /// Alias map from name to filter value. Keys are ordered by bytes, then length, matching the `Vec<u8>` ordering.
    static ALIASES: RefCell<BTreeMap<Vec<u8>, u32>> = const { RefCell::new(BTreeMap::new()) };
}

/// Runs `f` with mutable access to the exemplar filter map.
pub fn with_exemplar_filters<R>(f: impl FnOnce(&mut BTreeMap<u32, u32>) -> R) -> R {
    EXEMPLAR_FILTERS.with(|m| f(&mut m.borrow_mut()))
}

/// Runs `f` with mutable access to the alias map.
pub fn with_aliases<R>(f: impl FnOnce(&mut BTreeMap<Vec<u8>, u32>) -> R) -> R {
    ALIASES.with(|m| f(&mut m.borrow_mut()))
}

// Helpers for reading property type names and parsing default values.

/// Type code of a string property in the game property tables (getVariantType "STRING",
/// getDefaultValue's `a2 == 32782`).
pub const VARIANT_TYPE_STRING: u32 = 0x800E;

/// Returns the type code for a property type name. The name is copied, trimmed of leading and trailing spaces and tabs, and uppercased. An empty name gives 0.
/// Names starting with 'U': UINT8 2, UINT16 4, UINT32 6. Names starting with 'S': SINT8 3, SINT16 5, SINT32 7, SINT64 9, STRING 0x800E. Other names: FLOAT32 10 and BOOL 1. No match gives 0. Names must match exactly.
pub fn get_variant_type(name: &EngineString) -> u32 {
    let mut s = to_bytes(name);
    ltrim(&mut s);
    rtrim(&mut s);
    make_upper(&mut s);
    if s.is_empty() {
        return 0;
    }
    let s = s.as_slice();
    match first(s) {
        b'U' => match s {
            b"UINT8" => 2,
            b"UINT16" => 4,
            b"UINT32" => 6,
            _ => 0,
        },
        b'S' => match s {
            b"SINT8" => 3,
            b"SINT16" => 5,
            b"SINT32" => 7,
            b"SINT64" => 9,
            b"STRING" => VARIANT_TYPE_STRING,
            _ => 0,
        },
        _ => match s {
            b"FLOAT32" => 10,
            b"BOOL" => 1,
            _ => 0,
        },
    }
}

/// The loop every convertStringTo*Value shares: `count - 1` times `LTrim` + `SplitToken`(" ") and
/// `parse` of the token, then `LTrim` + `RTrim` of the rest and `parse` of it, written at index
/// `count - 1` (or 0 when `count - 1` is 0). `count == 0` underflows to 0xffffffff in the
/// original (writes far past the array); here it panics on the index.
fn convert_string_to_values<T>(mut s: Vec<u8>, out: &mut [T], count: u32, parse: impl Fn(&[u8]) -> T) {
    let n = count.wrapping_sub(1);
    let mut i: u32 = 0;
    while i < n {
        ltrim(&mut s);
        let tok = split_token(&mut s, SPACE);
        out[i as usize] = parse(&tok);
        i += 1;
    }
    ltrim(&mut s);
    rtrim(&mut s);
    out[i as usize] = parse(&s);
}

/// The bool parse of convertStringToBoolValue and getDefaultValue: first byte 'T' is true, else
/// `ConvertToUintPtrA` != 0 (so "FALSE" is 0xFA, true: the original's behaviour).
fn parse_bool(s: &[u8]) -> bool {
    if first(s) == b'T' { true } else { convert_to_uint_ptr_a(s) != 0 }
}

/// Parses `count` boolean values from the string.
pub fn convert_string_to_bool_value(s: &EngineString, out: &mut [bool], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, parse_bool);
}

/// Parses the string as an unsigned integer and keeps its low byte.
pub fn convert_string_to_unsigned_value_u8(s: &EngineString, out: &mut [u8], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| convert_to_uint_ptr_a(t).trunc::<u8>());
}

/// Parses the string as an unsigned integer and keeps its low 16 bits.
pub fn convert_string_to_unsigned_value_u16(s: &EngineString, out: &mut [u16], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| convert_to_uint_ptr_a(t).trunc::<u16>());
}

/// Parses the string as an unsigned integer and keeps its low 32 bits.
pub fn convert_string_to_unsigned_value_u32(s: &EngineString, out: &mut [u32], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| convert_to_uint_ptr_a(t).trunc::<u32>());
}

/// Parses the string with `atoi` and keeps its low byte.
pub fn convert_string_to_signed_value_i8(s: &EngineString, out: &mut [i8], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| c_atoi(t).trunc::<i8>());
}

/// Parses the string with `atoi` and keeps its low 16 bits.
pub fn convert_string_to_signed_value_i16(s: &EngineString, out: &mut [i16], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| c_atoi(t).trunc::<i16>());
}

/// Parses the string with `atoi`.
pub fn convert_string_to_signed_value_i32(s: &EngineString, out: &mut [i32], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, c_atoi);
}

/// Parses the string with `atoi` as an int, then sign-extends it to 64 bits.
pub fn convert_string_to_signed_value_i64(s: &EngineString, out: &mut [i64], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| i64::from(c_atoi(t)));
}

/// Parses the string as a float with `AtofEnglishA`, then rounds the double to f32.
pub fn convert_string_to_float_value_f32(s: &EngineString, out: &mut [f32], count: u32) {
    convert_string_to_values(to_bytes(s), out, count, |t| atof_english(t).to_f32_lossy());
}

/// Writes the default `text` of a property with type code `ty` and `count` values into `v`.
/// STRING stores the untrimmed text. Other types use the text with leading spaces and tabs removed (trailing ones are kept); empty text returns false. A count of 1 uses the scalar setter. Otherwise |count| values are parsed and passed to the array setter. BOOL uppercases the text before parsing. Unknown types return false.
/// Returns true on success. Callers test only this bool.
pub fn get_default_value(v: &dyn VariantInterface, ty: u32, count: i32, text: &EngineString) -> bool {
    let n = count.unsigned_abs();
    if ty == VARIANT_TYPE_STRING {
        v.set_val_string(text);
        return true;
    }
    let mut s = to_bytes(text);
    ltrim(&mut s);
    if s.is_empty() {
        return false;
    }
    let scalar = count == 1;
    match ty {
        1 => {
            make_upper(&mut s);
            if scalar {
                v.set_val_bool(parse_bool(&s));
            } else {
                let mut a = vec![false; n as usize];
                convert_string_to_bool_value(&to_rz(&s), &mut a, n);
                v.set_bool_values(&a);
            }
        }
        3 => {
            if scalar {
                v.set_val_sint8(c_atoi(&s).trunc::<i8>());
            } else {
                let mut a = vec![0i8; n as usize];
                convert_string_to_signed_value_i8(&to_rz(&s), &mut a, n);
                v.set_sint8_values(&a);
            }
        }
        6 => {
            if scalar {
                v.set_val_uint32(convert_to_uint_ptr_a(&s).trunc::<u32>());
            } else {
                let mut a = vec![0u32; n as usize];
                convert_string_to_unsigned_value_u32(&to_rz(&s), &mut a, n);
                v.set_uint32_values(&a);
            }
        }
        2 => {
            if scalar {
                v.set_val_uint8(convert_to_uint_ptr_a(&s).trunc::<u8>());
            } else {
                let mut a = vec![0u8; n as usize];
                convert_string_to_unsigned_value_u8(&to_rz(&s), &mut a, n);
                v.set_uint8_values(&a);
            }
        }
        7 => {
            if scalar {
                v.set_val_sint32(c_atoi(&s));
            } else {
                let mut a = vec![0i32; n as usize];
                convert_string_to_signed_value_i32(&to_rz(&s), &mut a, n);
                v.set_sint32_values(&a);
            }
        }
        9 => {
            if scalar {
                v.set_val_sint64(i64::from(c_atoi(&s)));
            } else {
                let mut a = vec![0i64; n as usize];
                convert_string_to_signed_value_i64(&to_rz(&s), &mut a, n);
                v.set_sint64_values(&a);
            }
        }
        4 => {
            if scalar {
                v.set_val_uint16(convert_to_uint_ptr_a(&s).trunc::<u16>());
            } else {
                let mut a = vec![0u16; n as usize];
                convert_string_to_unsigned_value_u16(&to_rz(&s), &mut a, n);
                v.set_uint16_values(&a);
            }
        }
        5 => {
            if scalar {
                v.set_val_sint16(c_atoi(&s).trunc::<i16>());
            } else {
                let mut a = vec![0i16; n as usize];
                convert_string_to_signed_value_i16(&to_rz(&s), &mut a, n);
                v.set_sint16_values(&a);
            }
        }
        10 => {
            if scalar {
                v.set_val_float32(atof_english(&s).to_f32_lossy());
            } else {
                let mut a = vec![0f32; n as usize];
                convert_string_to_float_value_f32(&to_rz(&s), &mut a, n);
                v.set_float32_values(&a);
            }
        }
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------------------------
// cSCPropertyView
// ---------------------------------------------------------------------------------------------

/// The plain-data state of [`PropertyView`].
#[derive(Clone, Copy)]
struct ViewState {
    /// The exemplar filter of the property (mExemplarFilters[id], or -1)
    filter: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ViewState>();
};

/// The property view window, a `Window` with its own state.
pub struct PropertyView {
    /// The base window (a `Window`).
    pub win: Window,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<ViewState>,
    /// A list of unsigned ints.
    pub vector_158: RefCell<Vec<u32>>,
    /// A map from unsigned int keys to the value edit views (`ISCValueEditView`).
    pub edit_views: RefCell<BTreeMap<u32, Rc<dyn ValueEditView>>>,
    /// The current edit view (a raw pointer into the edit views map in the original).
    pub current_edit_view: RefCell<Option<Weak<dyn ValueEditView>>>,
    /// A property (`SCProperty`) built with id 0.
    pub property_copy: Property,
    /// The `ISCProperty` passed to the constructor.
    pub property: Rc<dyn PropertyInterface>,
}

impl PropertyView {
    /// Creates the window for `property` and `a3`. It starts with no current edit view, empty collections, and a default property placeholder. Its exemplar filter is the value stored for `a3` in the filter map, or -1 if `a3` is not a key.
    pub fn new(property: Rc<dyn PropertyInterface>, filter_key: u32) -> Rc<Self> {
        Self::with_property_copy(property, filter_key, Property::new(0))
    }

    /// The same constructor with the property copy already built (the seam of
    /// `SCProperty::with_variant` until framework's variant type implements `VariantInterface`).
    pub fn with_property_copy(
        property: Rc<dyn PropertyInterface>,
        filter_key: u32,
        property_copy: Property,
    ) -> Rc<Self> {
        let filter = Self::exemplar_filter_of(filter_key);
        finish_new(PropertyView {
            win: Window::new(),
            st: RefCell::new(ViewState { filter }),
            vector_158: RefCell::new(Vec::new()),
            edit_views: RefCell::new(BTreeMap::new()),
            current_edit_view: RefCell::new(None),
            property_copy,
            property,
        })
    }

    /// The exemplar filter of the property (the filter-map value for its key, or -1).
    pub fn filter(&self) -> i32 {
        self.st.borrow().filter
    }

    /// Returns the filter value stored for exactly `a3`, or -1 if there is none.
    pub fn exemplar_filter_of(exemplar_key: u32) -> i32 {
        with_exemplar_filters(|m| m.get(&exemplar_key).map_or(-1, |&v| v.cast_signed()))
    }

    /// Hides the window, clears the notification target, empties the edit-view map and the list, then shuts down the base window.
    fn shutdown_impl(&self) -> bool {
        self.hide_window();
        self.set_notification_target(None);
        let views = std::mem::take(&mut *self.edit_views.borrow_mut());
        drop(views);
        self.vector_158.borrow_mut().clear();
        base::shutdown(self)
    }

    /// Stores an alias: the trimmed key maps to the value parsed as an unsigned integer. The value is kept untrimmed. The entry is only written when it is new or changed; the outcome is the same either way.
    pub fn aliases_section_callback(key: &EngineString, value: &EngineString, _ctx: *mut std::ffi::c_void) {
        let mut k = to_bytes(key);
        let v = convert_to_uint_ptr_a(value.as_str().as_bytes()).trunc::<u32>();
        ltrim(&mut k);
        rtrim(&mut k);
        with_aliases(|m| {
            m.insert(k, v);
        });
    }

    /// If the first byte is a digit, parses the string as an unsigned integer. Otherwise looks up the untrimmed string in the alias map. Returns 0 if neither applies.
    pub fn convert_string_to_filter(s: &EngineString) -> u32 {
        let b = s.as_str().as_bytes();
        let c = first(b);
        if (c.cast_signed()) >= 0 && c.is_ascii_digit() {
            return convert_to_uint_ptr_a(b).trunc::<u32>();
        }
        with_aliases(|m| m.get(b).copied().unwrap_or(0))
    }

    /// Left-trims `s`, then repeatedly splits off a space-delimited token and ORs in its filter value until a token is empty. The remainder of `s` is `ORed` the same way. The call consumes `s`.
    pub fn get_filter(s: &mut EngineString) -> u32 {
        let mut b = to_bytes(s);
        ltrim(&mut b);
        let mut tok = split_token(&mut b, SPACE);
        let mut acc: u32 = 0;
        while !tok.is_empty() {
            let f = Self::convert_string_to_filter(&to_rz(&tok));
            ltrim(&mut b);
            tok = split_token(&mut b, SPACE);
            acc |= f;
        }
        *s = to_rz(&b);
        Self::convert_string_to_filter(s) | acc
    }
}

/// Reference counting is handled by the window's `Rc` count.
impl WinInterface for PropertyView {
    av_win::impl_win_plumbing!(win);

    /// Answers interface queries for the base window interfaces: `WinInterface`, `MessageTarget` and Object.
    fn query_interface(&self, iid: u32) -> bool {
        base::query_interface(iid)
    }

    /// Shuts the window down.
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Passes the message on to the base window's handler.
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self.as_win(), m)
    }

    /// Initializes the window.
    fn init(&self) -> bool {
        self.init_impl()
    }

    /// Forwards a key-down event to the notification target as message 5, with the key, the flags and a zero third argument.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let t = self.win.notification_target().expect("null notificationTarget (the original passes it on)");
        self.send_msg5(&t, 5, u64::from(key), u64::from(flags), 0)
    }

    /// Forwards a key-up event to the notification target as message 6, with the key, the flags and a zero third argument.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        let t = self.win.notification_target().expect("null notificationTarget (the original passes it on)");
        self.send_msg5(&t, 6, u64::from(key), u64::from(flags), 0)
    }

    /// Consumes left mouse-down events; always returns true.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        true
    }

    /// Paints the window.
    fn on_paint(&self) -> bool {
        self.paint_impl()
    }

    fn on_command(&self, code: u32, param_value: u64) -> bool {
        self.on_command_impl(code, param_value)
    }
}

impl Drop for PropertyView {
    /// Shuts the view down, then drops the fields in declaration order: property info, value maps, the vector, and finally the window base.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

// -----------------------------------------------------------------------------------------------
// Ficha R2-O0-17b: the INI tables (processINI and its section callbacks), the editors and Init
// -----------------------------------------------------------------------------------------------
//
// Differences from the original (documented):
// - Unlike the original game, the new variant made by the callbacks and by GetValueEditor is
// av_lib's VariantCom (a variant as a VariantInterface); the CreateInstance of GetValueEditor is
// COM's, through the game context (`ctx().fw().com()`).
// - Unlike the original game, the editor_kind and value_map_id of PropertyInfo are not initialised
// on the path that sets neither (stack garbage of the properties section callback's l440); here
// they are 0.

/// The `,` separator used by the INI splitters.
const COMMA: &[u8] = b",";
/// The EngineString "\"" of getUnquotedString (short form 8706 = 0x2202).
const QUOTE: &[u8] = b"\"";
/// The EngineString "_" of propertiesSectionCallback (short form 24322 = 0x5F02).
const UNDERSCORE: &[u8] = b"_";

/// Editor kind for properties whose view parameters are a quoted string.
pub const EDITOR_KIND_QUOTED: u32 = 0x073B_6FD3;
/// Editor kind for properties whose values come from a `[Uint8ValueMap_0x...]` section.
pub const EDITOR_KIND_UINT8_VALUE_MAP: u32 = 0x67C3_501E;
/// Editor kind for properties whose values come from a `[Uint32ValueMap_0x...]` section.
pub const EDITOR_KIND_UINT32_VALUE_MAP: u32 = 0xA73A_2F21;
/// The two editor CLSIDs that receive the `ResKeyTableEditorDefaults`.
pub const RES_KEY_TABLE_EDITOR_CLSIDS: [u32; 2] = [0xA784_7D6A, 0x281F_7625];
/// IID cISCValueEditView (113639291).
pub const IID_ISC_VALUE_EDIT_VIEW: u32 = 0x06C5_FF7B;
/// The interface `GetValueEditor` asks a res-key-table editor for (126348484); it has no trait in
/// av_iface yet (one method takes the three uint32 values of the defaults node, another takes the
/// first).
pub const IID_RES_KEY_TABLE_DEFAULTS: u32 = 0x0787_ECC4;
/// The variant type `GetValueEditor` tests: 16, an Object value.
pub const VARIANT_TYPE_IGZ_UNKNOWN: u32 = 16;

/// The mapped value of the property-info map, keyed by property id.
/// Dropping it releases the default variant and the three strings.
#[derive(Clone, Default)]
pub struct PropertyInfo {
    /// The property id again, as an unsigned long.
    pub id: u64,
    /// The variant type of the type column.
    pub ty: u32,
    /// The count column, an int.
    pub count: i32,
    /// The filter column.
    pub filter: u32,
    /// A string.
    pub name: Vec<u8>,
    /// A string.
    pub description: Vec<u8>,
    /// The CLSID of the `ISCValueEditView`.
    pub editor_clsid: u32,
    /// The editor kind (`EDITOR_KIND`_*, an alias or a number).
    pub editor_kind: u32,
    /// A string of the quoted view parameters.
    pub view_params: Vec<u8>,
    /// The value-map id (an unsigned long).
    pub value_map_id: u64,
    /// The last column (a number or an alias).
    pub last: u32,
    /// An `VariantInterface`.
    pub default_value: Option<Rc<dyn VariantInterface>>,
}

/// `cSCPropertyView::sResKeyTableInfo`, the mapped value of mResKeyTableEditorsDefaultMap.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct ResKeyTableInfo {
    pub default_first: u32,
    pub default_rest_0: u32,
    pub default_rest_1: u32,
    pub default_rest_2: u32,
}

// `COM()->CreateInstance(clsid, iid, &out)`.

thread_local! {
    /// Property id to property info: the view's main property table.
    static PROPERTY_INFO_LIST: RefCell<BTreeMap<u64, PropertyInfo>> = const { RefCell::new(BTreeMap::new()) };
    /// Per-property tables mapping a u8 key to its text, for uint8 value-map properties.
    static UINT8_VALUE_MAPS: RefCell<BTreeMap<u64, BTreeMap<u8, Vec<u8>>>> = const { RefCell::new(BTreeMap::new()) };
    /// Per-property tables mapping a u32 key to its text, for uint32 value-map properties.
    static UINT32_VALUE_MAPS: RefCell<BTreeMap<u64, BTreeMap<u32, Vec<u8>>>> = const { RefCell::new(BTreeMap::new()) };
    /// Default values for the res-key-table editors, keyed by editor CLSID.
    static RES_KEY_TABLE_DEFAULTS: RefCell<BTreeMap<u32, ResKeyTableInfo>> = const { RefCell::new(BTreeMap::new()) };
    /// Whether the settings INI file has been processed.
    static INI_PROCESSED: Cell<bool> = const { Cell::new(false) };
    /// Path of the settings INI file.
    static MS_SETTINGS_INI_FILE_PATH: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs `f` with mutable access to the property info map.
pub fn with_property_info_list<R>(f: impl FnOnce(&mut BTreeMap<u64, PropertyInfo>) -> R) -> R {
    PROPERTY_INFO_LIST.with(|m| f(&mut m.borrow_mut()))
}
/// Runs `f` with mutable access to the uint8 value maps.
pub fn with_uint8_value_maps<R>(f: impl FnOnce(&mut BTreeMap<u64, BTreeMap<u8, Vec<u8>>>) -> R) -> R {
    UINT8_VALUE_MAPS.with(|m| f(&mut m.borrow_mut()))
}
/// Runs `f` with mutable access to the uint32 value maps.
pub fn with_uint32_value_maps<R>(f: impl FnOnce(&mut BTreeMap<u64, BTreeMap<u32, Vec<u8>>>) -> R) -> R {
    UINT32_VALUE_MAPS.with(|m| f(&mut m.borrow_mut()))
}
/// Runs `f` with mutable access to the res-key-table editor defaults.
pub fn with_res_key_table_defaults<R>(f: impl FnOnce(&mut BTreeMap<u32, ResKeyTableInfo>) -> R) -> R {
    RES_KEY_TABLE_DEFAULTS.with(|m| f(&mut m.borrow_mut()))
}
/// Returns whether the settings INI file has already been processed.
pub fn ini_processed() -> bool {
    INI_PROCESSED.with(std::cell::Cell::get)
}
/// Sets the settings INI file path.
pub fn set_settings_ini_file_path_static(path: &str) {
    MS_SETTINGS_INI_FILE_PATH.with(|p| *p.borrow_mut() = path.to_string());
}
/// Zero percentage constant (0.0), set up at startup.
pub const K_PERCENTAGE_ZERO: av_iface::types::Percentage = av_iface::types::Percentage(0.0);
/// One hundred percent constant (1.0), set up at startup.
pub const K_PERCENTAGE_ONE_HUNDRED: av_iface::types::Percentage = av_iface::types::Percentage(1.0);

/// Sets up the module's global state: the two percentage constants, empty value maps, property info map, aliases, exemplar filters and res-key-table defaults, and an empty settings path.
/// Each container is reset to empty, dropping any old contents. The INI-processed flag is left unchanged.
/// The thread-local statics already start in this state, so this resets them to it; calling it again drops old contents rather than leaking them.
pub fn global_init() {
    // kPercentageZero / kPercentageOneHundred are the consts above.
    UINT8_VALUE_MAPS.with(|m| *m.borrow_mut() = BTreeMap::new());
    UINT32_VALUE_MAPS.with(|m| *m.borrow_mut() = BTreeMap::new());
    PROPERTY_INFO_LIST.with(|m| *m.borrow_mut() = BTreeMap::new());
    ALIASES.with(|m| *m.borrow_mut() = BTreeMap::new());
    EXEMPLAR_FILTERS.with(|m| *m.borrow_mut() = BTreeMap::new());
    RES_KEY_TABLE_DEFAULTS.with(|m| *m.borrow_mut() = BTreeMap::new());
    MS_SETTINGS_INI_FILE_PATH.with(|p| *p.borrow_mut() = String::new());
}

/// Creates a new variant, wrapped as an `VariantInterface`.
pub fn new_variant() -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::new().into_rc()
}

/// `COM()->CreateInstance(clsid, 0, iid, &p)` (COM over the root director's GetClassObject):
/// the object of `clsid` through `iid`. `COM()` is not tested for null by the original
/// (`ctx().fw()` panics).
fn gzcom_create(clsid: u32, iid: u32) -> Option<Rc<dyn Object>> {
    ctx().fw().com_ref().get_class_object_rc(clsid, iid)
}

/// `*s >= 0 && (runetype[*s] & _CTYPE_D)`: the digit test of the callbacks.
fn is_digit(c: u8) -> bool {
    (c.cast_signed()) >= 0 && c.is_ascii_digit()
}

/// `mAliases[s]` (`std::map::operator`[]: inserts 0 when missing).
fn alias_index(s: &[u8]) -> u32 {
    with_aliases(|m| *m.entry(s.to_vec()).or_insert(0))
}

/// Strips the quoting from a field, after left-trimming it. Empty input gives an empty string.
/// A field starting with a double quote takes the text between the first two quotes, then drops everything up to the next comma.
/// Otherwise the field is split at the first comma. If that piece is empty, the whole input is returned, so the last field is not consumed.
pub fn get_unquoted_string(s: &mut Vec<u8>) -> Vec<u8> {
    let mut r = Vec::new();
    ltrim(s);
    if !s.is_empty() {
        if first(s) == b'"' {
            let _ = split_token(s, QUOTE);
            r = split_token(s, QUOTE);
            let _ = split_token(s, COMMA);
        } else {
            r = split_token(s, COMMA);
            if r.is_empty() {
                r = s.clone();
            }
        }
    }
    r
}

impl PropertyView {
    /// Parses one `[Properties]` line: `id = type, count, default, filter, name, description, editor, kind|"params", last`.
    pub fn properties_section_callback(key: &EngineString, value: &EngineString, _ctx: *mut std::ffi::c_void) {
        let mut v = to_bytes(value);
        let mut info = PropertyInfo { id: convert_to_uint_ptr_a(key.as_str().as_bytes()), ..Default::default() };
        let mut tok = split_token(&mut v, COMMA);
        info.ty = get_variant_type(&to_rz(&tok));
        if info.ty == 0 {
            return;
        }
        tok = split_token(&mut v, COMMA);
        info.count = convert_to_uint_ptr_a(&tok).trunc::<i32>();
        if !(info.count == 1 || info.ty != VARIANT_TYPE_STRING) {
            return;
        }
        let var = new_variant();
        tok = get_unquoted_string(&mut v);
        if info.count == 0 {
            var.set_uint32_values(&[0u32]);
        } else if !get_default_value(&*var, info.ty, info.count, &to_rz(&tok)) {
            return;
        }
        tok = split_token(&mut v, COMMA);
        let mut t = to_rz(&tok);
        info.filter = Self::get_filter(&mut t);
        info.name = get_unquoted_string(&mut v);
        info.description = get_unquoted_string(&mut v);
        ltrim(&mut v);
        tok = split_token(&mut v, COMMA);
        info.editor_clsid =
            if is_digit(first(&tok)) { convert_to_uint_ptr_a(&tok).trunc::<u32>() } else { alias_index(&tok) };
        ltrim(&mut v);
        if first(&v) == b'"' {
            info.view_params = get_unquoted_string(&mut v);
            info.editor_kind = EDITOR_KIND_QUOTED;
        } else {
            tok = split_token(&mut v, COMMA);
            if is_digit(first(&tok)) {
                info.editor_kind = convert_to_uint_ptr_a(&tok).trunc::<u32>();
            } else if let Some(k) = with_aliases(|m| m.get(&tok).copied()) {
                info.editor_kind = k;
                info.value_map_id = info.id;
            } else {
                let prefix = split_token(&mut tok, UNDERSCORE);
                if let Some(k) = with_aliases(|m| m.get(&prefix).copied()) {
                    info.editor_kind = k;
                    info.value_map_id = convert_to_uint_ptr_a(&tok);
                }
            }
        }
        ltrim(&mut v);
        rtrim(&mut v);
        // The fallback indexes mAliases with the last token, not with the rest (original).
        info.last = if is_digit(first(&v)) { convert_to_uint_ptr_a(&v).trunc::<u32>() } else { alias_index(&tok) };
        info.default_value = Some(var);
        with_property_info_list(|m| {
            m.insert(info.id, info);
        });
    }

    /// Stores the exemplar filter for each key, parsed from its value.
    pub fn exemplar_filters_section_callback(key: &EngineString, value: &EngineString, _ctx: *mut std::ffi::c_void) {
        let k = convert_to_uint_ptr_a(key.as_str().as_bytes()).trunc::<u32>();
        let mut s = to_rz(&to_bytes(value));
        let f = Self::get_filter(&mut s);
        with_exemplar_filters(|m| {
            m.insert(k, f);
        });
    }

    /// Stores the unquoted value under the key in the current uint8 map. A key of 256 or more (as a 32-bit number) becomes 0.
    pub fn uint8_value_map_section_callback(key: &EngineString, value: &EngineString, ctx: u64) {
        let k = convert_to_uint_ptr_a(key.as_str().as_bytes());
        let k8 = if (k.trunc::<u32>()) >= 256 { 0 } else { k.trunc::<u8>() };
        let mut s = to_bytes(value);
        let text = get_unquoted_string(&mut s);
        with_uint8_value_maps(|m| {
            m.entry(ctx).or_default().insert(k8, text);
        });
    }

    /// Stores the unquoted value under the key in the current uint32 map.
    pub fn uint32_value_map_section_callback(key: &EngineString, value: &EngineString, ctx: u64) {
        let k = convert_to_uint_ptr_a(key.as_str().as_bytes()).trunc::<u32>();
        let mut s = to_bytes(value);
        let text = get_unquoted_string(&mut s);
        with_uint32_value_maps(|m| {
            m.entry(ctx).or_default().insert(k, text);
        });
    }

    /// Reads the four-value default from the value. On success, stores it under the key with the middle two entries swapped.
    pub fn res_key_table_editor_default_section_callback(
        key: &EngineString,
        value: &EngineString,
        _ctx: *mut std::ffi::c_void,
    ) {
        let k = convert_to_uint_ptr_a(key.as_str().as_bytes()).trunc::<u32>();
        let var = new_variant();
        if get_default_value(&*var, 6, 4, value) {
            // getDefaultValue stored a 4-element uint32 array; a shorter one reads as 0.
            let mut d = var.uint32_values();
            d.resize(4, 0);
            let e = ResKeyTableInfo {
                default_first: d[0],
                default_rest_0: d[2],
                default_rest_1: d[1],
                default_rest_2: d[3],
            };
            with_res_key_table_defaults(|m| {
                m.insert(k, e);
            });
        }
    }

    /// Loads the settings INI, from the configured path or from `Sys/Ingred.ini` under the data directory (`DDir`).
    /// Clears the property info map and aliases, reads the Aliases, `ExemplarFilters`, Properties and `ResKeyTableEditorDefaults` sections, and clears the value maps.
    /// For each property of a value-map kind, reads its `Uint8ValueMap_0x%016X` or `Uint32ValueMap_0x%016X` section, unless that map is already present. The hex id uses the low 32 bits of the property id.
    pub fn process_ini() {
        let mut path = MS_SETTINGS_INI_FILE_PATH.with(|p| p.borrow().clone());
        if path.is_empty() {
            let dir = framework::accessor::data_dir().map_or_default(|d| d.to_string_lossy().into_owned());
            path = format!("{dir}Sys/Ingred.ini");
        }
        let ini = framework::ini::IniFile::from_file(&path).unwrap_or_else(|_| framework::ini::IniFile::new());
        with_property_info_list(std::collections::BTreeMap::clear);
        with_aliases(std::collections::BTreeMap::clear);
        let enum_entries = |section: &str, f: &dyn Fn(&EngineString, &EngineString)| {
            if ini.has_section(section) {
                let entries: Vec<(String, String)> = ini
                    .section_entries(&section.to_lowercase())
                    .map_or_default(|e| e.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                for (k, v) in entries {
                    f(&EngineString::from_str(&k), &EngineString::from_str(&v));
                }
            }
        };
        let null = std::ptr::null_mut();
        enum_entries("Aliases", &|k, v| Self::aliases_section_callback(k, v, null));
        enum_entries("ExemplarFilters", &|k, v| Self::exemplar_filters_section_callback(k, v, null));
        enum_entries("Properties", &|k, v| Self::properties_section_callback(k, v, null));
        enum_entries("ResKeyTableEditorDefaults", &|k, v| {
            Self::res_key_table_editor_default_section_callback(k, v, null);
        });
        with_uint8_value_maps(std::collections::BTreeMap::clear);
        with_uint32_value_maps(std::collections::BTreeMap::clear);
        let props: Vec<(u32, u64)> =
            with_property_info_list(|m| m.values().map(|i| (i.editor_kind, i.value_map_id)).collect());
        for (kind, map_id) in props {
            if kind == EDITOR_KIND_UINT8_VALUE_MAP {
                let sec = format!("Uint8ValueMap_0x{:016X}", map_id.trunc::<u32>());
                if ini.has_section(&sec) && !with_uint8_value_maps(|m| m.contains_key(&map_id)) {
                    enum_entries(&sec, &|k, v| Self::uint8_value_map_section_callback(k, v, map_id));
                }
            }
            if kind == EDITOR_KIND_UINT32_VALUE_MAP {
                let sec = format!("Uint32ValueMap_0x{:016X}", map_id.trunc::<u32>());
                if ini.has_section(&sec) && !with_uint32_value_maps(|m| m.contains_key(&map_id)) {
                    enum_entries(&sec, &|k, v| Self::uint32_value_map_section_callback(k, v, map_id));
                }
            }
        }
        INI_PROCESSED.with(|c| c.set(true));
    }

    /// Creates a button. When both group and instance are non-zero, the image is loaded from that resource.
    /// Fits the size to content, sets flag 0x100, clears 0x200 and 0x400, and sets the tip text.
    pub fn create_button(instance: u32, group: u32, id: u32, caption: &EngineString) -> Option<WinRef> {
        let mut image = SLBuffer::new(false);
        if instance != 0 && group != 0 {
            image.set_res_key(&PersistResourceKey { type_id: 0, group_id: group, instance_id: instance });
            image.load();
        }
        let wcm = services::wcm().expect("RZ::WCM()");
        let b = match image.buffer.clone() {
            None => wcm.create_button_style(2, id, caption.as_str(), None, None, 0),
            Some(buf) => {
                // With an image, the caption is left empty and still becomes the tip text.
                // The image buffer is shared with the window manager through `av_win`'s graphic binding, so both refer to the same object.
                // Creates the button with the id, caption and the buffer's area.
                let area = buf.get_buffer_area();
                let image: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(buf));
                wcm.create_button_style(2, id, "", Some(image), Some(&area), 0)
            }
        }
        .expect("CreateButton (the original dereferences it)");
        {
            let btn = as_btn(&*b).expect("cIGZWinBtn");
            btn.fit_size_to_content();
            btn.set_btn_flag(0x100, true);
            btn.set_btn_flag(0x200, false);
            btn.set_btn_flag(0x400, false);
            btn.set_tip_text(caption.as_str());
        }
        Some(b)
    }

    /// Creates a text label with a grey (224, 224, 224) fill and no text flags 2 or 4.
    /// Uses the given font, or the system font if none is given, and sets the text colour and caption.
    /// Fits the window to its text and clears window flag `0x1_0000`.
    pub fn create_label(caption: &EngineString, color: u32, font: Option<Rc<dyn FontInterface>>) -> Option<WinRef> {
        let w = com::get_class_object(ids::CLSID_GZWIN_TEXT, ids::IID_IGZWINTEXT)?.as_win()?;
        {
            let t = query_text(&*w)?;
            let fill = w.make_fill_color(224, 224, 224);
            t.set_win_text_flag(2, false);
            t.set_win_text_flag(4, false);
            let font = font.or_else(|| services::wcm().expect("RZ::WCM()").system_font(0xC896_3C5Cu32.cast_signed()));
            t.set_font(font);
            t.set_text_color_native(color);
            w.set_fill_color_native(fill);
            w.set_caption(caption.as_str());
            t.fit_window_to_text(false, false);
            w.set_flag(0x1_0000, false);
        }
        Some(w)
    }

    /// Returns the editor for a property, or None if the id has no property info, the editor cannot be created, or it does not support `iid`.
    /// Uses `value` if given, otherwise the property's default. A default of unknown-object type is replaced by a new instance of the serializable's class.
    /// Res-key-table editors get their defaults first. The editor is then given the property id and the value.
    pub fn get_value_editor(id: u32, value: Option<&dyn VariantInterface>, _iid: u32) -> Option<Rc<dyn ValueEditView>> {
        let info = with_property_info_list(|m| m.get(&u64::from(id)).cloned())?;
        let var = new_variant();
        if let Some(v) = value {
            var.copy_from(v);
        } else {
            let def = info.default_value.clone().expect("tPropertyInfo +0xa8");
            if def.get_type() == VARIANT_TYPE_IGZ_UNKNOWN {
                let mut unk = None;
                if def.ref_igz_unknown_2(IID_IGZ_SERIALIZABLE, &mut unk) {
                    let unk = unk.expect("RefIGZUnknown gave true");
                    let ser = framework::object::role::<dyn Serializable, _>(&unk).expect("cIGZSerializable");
                    if let Some(obj) = gzcom_create(ser.get_gzclsid(), 1) {
                        var.ref_igz_unknown_3(Some(&obj));
                    }
                }
            } else {
                var.copy_from(&*def);
            }
        }
        let ev = gzcom_create(info.editor_clsid, IID_ISC_VALUE_EDIT_VIEW)?;
        if RES_KEY_TABLE_EDITOR_CLSIDS.contains(&info.editor_clsid)
            && let Some(t) = framework::object::role::<dyn ResKeyTableDefaults, _>(&ev)
            && let Some(d) = with_res_key_table_defaults(|m| m.get(&id).copied())
        {
            t.set_default_first(d.default_first);
            t.set_default_rest(&[d.default_rest_0, d.default_rest_1, d.default_rest_2]);
        }
        let view = framework::object::role::<dyn ValueEditView, _>(&ev)?;
        view.set_property_id(id);
        view.set_value(&*var);
        Some(view)
    }

    /// Clears the view list. For each property whose filter matches, creates its editor, keeps it in the list, sets its area to the given bounds and hides it.
    pub fn map_properties_to_views(&self, l: i32, t: i32, r: i32, b: i32) {
        self.edit_views.borrow_mut().clear();
        let props: Vec<(u64, u32)> = with_property_info_list(|m| m.iter().map(|(&k, i)| (k, i.filter)).collect());
        for (id, filter) in props {
            if (self.filter().cast_unsigned() & filter) != 0
                && let Some(ev) = Self::get_value_editor(id.trunc::<u32>(), None, IID_ISC_VALUE_EDIT_VIEW)
            {
                let w = ev.as_igz_win().expect("AsIGZWin");
                self.edit_views.borrow_mut().insert(id.trunc::<u32>(), ev);
                w.set_area(l, t, r, b);
                w.hide_window();
            }
        }
    }

    /// Writes the property's name into `out`. If it has no name, writes the id as `0x%08X`.
    pub fn get_property_name_str(id: u32, out: &mut EngineString) {
        match with_property_info_list(|m| m.get(&u64::from(id)).map(|i| i.name.clone())) {
            Some(n) => *out = to_rz(&n),
            None => *out = EngineString::from_str(&format!("0x{id:08X}")),
        }
    }

    /// Builds the resource key from the variant's uint32 array: first group, then type, then instance.
    /// Fetches the resource as the requested interface.
    pub fn get_resource<I: framework::object::InterfaceId + ?Sized>(v: &dyn VariantInterface) -> Option<Rc<I>> {
        let rm = crate::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        // The first three values are read without checking the count; a short array reads as 0.
        let mut d = v.uint32_values();
        d.resize(3, 0);
        let key = PersistResourceKey { type_id: d[1], group_id: d[0], instance_id: d[2] };
        crate::exemplar_cache::rm_get::<I, _>(&*rm, &key)
    }

    /// Initializes the view.
    fn init_impl(&self) -> bool {
        let black = self.make_fill_color(0, 0, 0);
        let outline = self.make_fill_color(0, 0, 0);
        let gray = self.make_fill_color(224, 224, 224);
        let navy = self.make_fill_color(0, 0, 128);
        let white = self.make_fill_color(255, 255, 255);
        if self.get_flag(INITIALIZED) {
            return true;
        }
        if !ini_processed() {
            Self::process_ini();
        }
        if self.get_w() == 0 || self.get_h() == 0 {
            self.set_area(0, 0, 400, 450);
            let parent = self.win.parent().expect("cGZWin +0x58 (the original dereferences it)");
            let x = (parent.get_w() - self.get_w()) / 2;
            let y = (parent.get_h() - self.get_h()) / 2;
            self.win_move_to(x, y);
        }
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        if let Some(fr) =
            com::get_class_object(ids::CLSID_GZWIN_FLAT_RECT, ids::IID_IGZWINFLATRECT).and_then(|o| o.as_win())
        {
            fr.set_area(0, 0, self.get_w(), self.get_h());
            fr.set_fill_color_native(gray);
            fr.set_flag(0x800, false);
            if let Some(f) = as_flat_rect(&*fr) {
                f.set_outline_color_native(outline);
                f.set_size_mode(0);
                f.set_outline_flags(15);
            }
            self.child_add(&fr);
        }
        let w = self.get_w();
        let h = self.get_h();
        let done =
            Self::create_button(8193, 0x22DE_C92D, 0x24C9_3018, &EngineString::from_str("Done")).expect("createButton");
        let (bw, bh) = (done.get_w(), done.get_h());
        self.child_add(&done);
        let x = w - 5 - bw;
        let y = h - 5 - bh;
        done.win_move_to(x, y);
        let cancel = Self::create_button(8199, 0x22DE_C92D, 0x24C9_3019, &EngineString::from_str("Cancel"))
            .expect("createButton");
        let cw = cancel.get_w();
        self.child_add(&cancel);
        let x2 = x - 5 - cw;
        cancel.win_move_to(x2, y);
        let help = Self::create_label(&EngineString::from_str("<help>"), black, None).expect("createLabel");
        help.set_area(5, y, x2, self.get_h() - 5);
        help.set_id(0x87C3_0D17);
        self.child_add(&help);
        let w40 = self.get_w();
        let pid = Self::create_label(&EngineString::from_str("Property ID"), black, None).expect("createLabel");
        self.child_add(&pid);
        pid.win_move_to((w40 << 1) / 5 - pid.get_w(), 10);
        self.map_properties_to_views(5, 33, self.get_w() - 5, self.get_h() - 45);
        if let Some(cw) = com::get_class_object(ids::CLSID_GZWIN_COMBO, 0x412C_E496).and_then(|o| o.as_win()) {
            let combo = as_combo(&*cw).expect("cIGZWinCombo");
            cw.set_id(0xFA12_B77F);
            cw.set_area(5, 10, self.get_w() - 5, 28);
            combo.set_editable(false);
            let views: Vec<(u32, Rc<dyn ValueEditView>)> =
                self.edit_views.borrow().iter().map(|(&k, v)| (k, v.clone())).collect();
            let mut inserted: i32 = 0;
            for (id, view) in views {
                let name = with_property_info_list(|m| m.entry(u64::from(id)).or_default().name.clone());
                let name = String::from_utf8_lossy(&name).into_owned();
                let mut pos: i32 = -2;
                for i in 0..inserted {
                    let Some(s) = combo.get_string_from_index(i) else { break };
                    // std::string compare: below `name` goes on, else this is the place.
                    if s.as_bytes() < name.as_bytes() {
                        continue;
                    }
                    pos = i;
                    break;
                }
                combo.insert_string(&name, pos);
                if let Some(vw) = view.as_igz_win() {
                    self.child_add(&vw);
                }
                let mut v = self.vector_158.borrow_mut();
                if pos == -2 {
                    v.push(id);
                } else {
                    let target = v[pos.wrap::<usize>()];
                    let at = v.iter().position(|&e| e == target).unwrap_or(v.len());
                    v.insert(at, id);
                }
                inserted += 1;
            }
            cw.set_fill_color_native(gray);
            combo.set_highlight_color(navy);
            self.child_add(&cw);
            combo.set_font_color(0, black);
            combo.set_font_color(2, white);
            combo.set_selection(0, true);
        }
        base::init(self.as_win())
    }
}

/// The interface the res-key-table editors expose, as asked for by `get_value_editor`. No equivalent trait exists in av_iface yet.
/// Slot 4 takes the first uint32 of the defaults; slot 3 takes a pointer to the other three.
pub trait ResKeyTableDefaults {
    fn set_default_first(&self, v: u32);
    fn set_default_rest(&self, v: &[u32; 3]);
}
framework::interface_id!(dyn ResKeyTableDefaults = IID_RES_KEY_TABLE_DEFAULTS);

// Known differences from the reference behaviour:
// - The string formatter is libc snprintf applied to its one argument, so -0.0 prints as "-0.000000".
// - There is no separate string-interface trait: the string resource from `getResource` is a `Box<EngineString>`.
// - The DB segment lookup for filenames is provided by the SL resource manager.
// - The default editor kind is created through the class factory using its CLSID, and is called through the local trait `PropertyValueFormatter`.
// - The help-value lookup is inlined and not separately implemented. Its result is the variant's value-string result, typed as void (the `GetType() == 0x800E` case).
// - `assign_values_to_property`'s map lookup does not insert a null entry, because the map holds no null views.

unsafe extern "C" {
    fn snprintf(buf: *mut c_char, n: usize, fmt: *const c_char, ...) -> c_int;
}

/// The editor kind of the properties shown by their exemplar's debug name (-948161240).
pub const EDITOR_KIND_DEBUG_NAME: u32 = 0xC77C_3528;
/// The editor kind of the properties shown as a string resource (-952405441).
pub const EDITOR_KIND_STRING_RESOURCE: u32 = 0xC73B_723F;
/// The editor kind of the properties shown as a file name (1752332086).
pub const EDITOR_KIND_FILENAME: u32 = 0x6872_7736;
/// The interface `GetPropertyValueStr` asks the editor-kind object for (658208844).
pub const IID_PROPERTY_VALUE_FORMATTER: u32 = 0x273B_784C;
/// IID StringInterface (144408008), getStringResource's resource.
pub const IID_IGZ_STRING: u32 = 0x089B_7DC8;
/// The debug-name property of an exemplar (-85835490), getDebugNameResource.
pub const PROPERTY_ID_EXEMPLAR_NAME: u32 = 0xFAE2_411E;
/// The editor CLSID `IsVariableLengthArray` excludes (3906838547).
pub const EDITOR_CLSID_NOT_VARIABLE_LENGTH: u32 = 0xE8DD_A013;

/// The editor-kind object of `GetPropertyValueStr`'s default case (IID 0x273B784C); no trait in
/// av_iface. One method formats `v` into `out`.
pub trait PropertyValueFormatter {
    fn format(&self, id: u32, v: &dyn VariantInterface, out: &mut EngineString) -> bool;
}
framework::interface_id!(dyn PropertyValueFormatter = IID_PROPERTY_VALUE_FORMATTER);

/// What the filename-from-key lookup gets from the resource manager.
pub enum ResKeyName {
    /// spRM->FindDBSegment(group) failed
    NoSegment,
    /// the segment does not answer 0x856C8CF7
    NoInterface,
    /// slot 17 of that interface gave false
    Missing,
    /// slot 17 gave true and this name
    Found(Vec<u8>),
}

/// The interface ID the segment is queried for before its `GetFileNameFromKey` method is called (key, string out).
pub const IID_SEGMENT_RESOURCE_NAMES: u32 = 0x856c_8cf7;

/// Looks up the DB segment for `segment` with `find_db_segment_2`, and [`segment_key_name`].
fn res_key_name(segment: u32, key: &PersistResourceKey) -> ResKeyName {
    match ctx().rm().find_db_segment_2(segment) {
        Some(seg) => segment_key_name(&(seg as Rc<dyn Object>), key),
        None => ResKeyName::NoSegment,
    }
}

/// Queries the segment for the resource-names interface, then calls `GetFileNameFromKey(key, string)` into a new `EngineString`.
fn segment_key_name(seg: &Rc<dyn Object>, key: &PersistResourceKey) -> ResKeyName {
    let Some(dir) = framework::object::role::<dyn persist::iface::PersistDBSegmentDirectoryFiles, _>(seg) else {
        return ResKeyName::NoInterface;
    };
    let mut name = EngineString::new();
    if dir.get_file_name_from_key(key, &mut name) {
        ResKeyName::Found(name.as_str().as_bytes().to_vec())
    } else {
        ResKeyName::Missing
    }
}

/// The single argument passed to a formatting call in this file.
#[derive(Clone, Copy)]
enum CArg<'a> {
    Int(i32),
    Long(i64),
    Double(f64),
    Str(&'a [u8]),
}

/// `sprintf(fmt, arg)` as libc snprintf (see the divergences).
fn c_sprintf(fmt: &[u8], format_arg: CArg) -> Vec<u8> {
    let f = CString::new(c_bytes(fmt)).expect("no NUL");
    let mut buf = vec![0u8; 4096];
    let p = buf.as_mut_ptr().cast::<c_char>();
    let len = buf.len();
    // SAFETY (each arm): `p`/`len` describe a valid writable buffer, `f` is a NUL-terminated C format, and the
    // argument type is the one the original passes for that format.
    let n = match format_arg {
        // SAFETY: see above (int argument).
        CArg::Int(i) => unsafe { snprintf(p, len, f.as_ptr(), i as c_int) },
        // SAFETY: see above (long argument).
        CArg::Long(l) => unsafe { snprintf(p, len, f.as_ptr(), l) },
        // SAFETY: see above (double argument); the "C" locale keeps the decimal point '.' on every host.
        CArg::Double(d) => unsafe { framework::string::c_locale::snprintf_f64(p, len, f.as_ptr(), d) },
        CArg::Str(s) => {
            let c = CString::new(c_bytes(s)).expect("no NUL");
            // SAFETY: see above; `c` is a NUL-terminated string that lives through the call.
            unsafe { snprintf(p, len, f.as_ptr(), c.as_ptr()) }
        }
    };
    buf.truncate((n.max(0).wrap::<usize>()).min(len - 1));
    buf
}

fn set_bytes(out: &mut EngineString, b: &[u8]) {
    *out = to_rz(b);
}

/// Appends the bytes.
fn cat_bytes(out: &mut EngineString, b: &[u8]) {
    let mut v = to_bytes(out);
    v.extend_from_slice(b);
    *out = to_rz(&v);
}

/// The `std::string` "???" (short form 6, 0x3F3F3F) of the value maps.
const UNKNOWN_VALUE: &[u8] = b"???";

/// The value-map branch of the property text, for the two value-map types (1740853278 and -1489359071): uses `scalar` when the variant has the map's scalar type, otherwise the array, with `count` elements (the first always), each looked up in `m` ("???" when missing).
/// A hit reads the value again through the same virtual call.
fn value_map_text<K: Ord + Copy + Default>(
    m: &BTreeMap<K, Vec<u8>>,
    scalar: Option<&dyn Fn() -> K>,
    arr: &dyn Fn() -> Vec<K>,
    count: i32,
    out: &mut EngineString,
) {
    if let Some(get) = scalar {
        let k = get();
        if m.contains_key(&k) {
            let k = get();
            set_bytes(out, &m.get(&k).cloned().unwrap_or_default());
        } else {
            set_bytes(out, UNKNOWN_VALUE);
        }
        return;
    }
    // A short array reads as 0.
    let at = |i: i32| arr().get(i.wrap::<usize>()).copied().unwrap_or_default();
    let k = at(0);
    if m.contains_key(&k) {
        set_bytes(out, &m.get(&at(0)).cloned().unwrap_or_default());
    } else {
        set_bytes(out, UNKNOWN_VALUE);
    }
    for i in 1..count {
        let k = at(i);
        let s = if m.contains_key(&k) { m.get(&at(i)).cloned().unwrap_or_default() } else { UNKNOWN_VALUE.to_vec() };
        cat_bytes(out, b", ");
        cat_bytes(out, &s);
    }
}

impl PropertyView {
    /// Writes the string resource for the key in the variant to `out`, or else the text "Invalid String Res key: G:%08X T:%08X I:%08X" filled with d[0], d[1], d[2].
    pub fn get_string_resource(out: &mut EngineString, v: &dyn VariantInterface) -> u32 {
        match Self::get_resource::<dyn framework::string::StringInterface>(v) {
            None => {
                let d = Self::ref_u32x3(v);
                set_bytes(
                    out,
                    format!("Invalid String Res key: G:{:08X} T:{:08X} I:{:08X}", d[0], d[1], d[2]).as_bytes(),
                );
            }
            Some(r) => {
                let s = r.to_char();
                out.copy_from(&EngineString::from_str(&s));
            }
        }
        0
    }

    /// The first three uint32 of the variant's array; a short array reads as 0.
    fn ref_u32x3(v: &dyn VariantInterface) -> [u32; 3] {
        let d = v.uint32_values();
        [0, 1, 2].map(|k| d.get(k).copied().unwrap_or_default())
    }

    /// Writes the debug name for the key in the variant. It looks up the key's exemplar and reads its string property 0xFAE2411E; otherwise one of two failure texts is written.
    pub fn get_debug_name_resource(out: &mut EngineString, v: &dyn VariantInterface) -> u32 {
        let Some(ex) = Self::get_resource::<dyn ResExemplarInterface>(v) else {
            let d = Self::ref_u32x3(v);
            set_bytes(
                out,
                format!("Invalid Exemplar Res Key: G:{:08X} T:{:08X} I:{:08X}", d[0], d[1], d[2]).as_bytes(),
            );
            return 0;
        };
        let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder");
        // cSCPropertyHelp::GetPropertyValue(holder, id, StringInterface&), inlined.
        let ok = match holder.get_property(PROPERTY_ID_EXEMPLAR_NAME) {
            None => false,
            Some(p) => {
                let var = p.get_property_value_mut();
                var.get_val_string(out);
                var.get_type() == VARIANT_TYPE_STRING
            }
        };
        if !ok {
            let d = Self::ref_u32x3(v);
            set_bytes(
                out,
                format!("Missing Debug Name Exemplar Res Key: G:{:08X} T:{:08X} I:{:08X}", d[0], d[1], d[2]).as_bytes(),
            );
        }
        0
    }

    /// Writes the filename for the key {type d[1], group d[0], instance d[2]}, as the DB segment `d[0]` names it.
    /// A name of 10 or more bytes that starts with a digit loses its first 9 bytes.
    /// If there is no such interface, writes "G:%08X T:%08X I:%08X". If there is no name, writes "Missing Res Key: ...".
    /// If there is no segment, `out` is left unchanged.
    pub fn get_filename_from_key(out: &mut EngineString, v: &dyn VariantInterface) -> u32 {
        let d = Self::ref_u32x3(v);
        let key = PersistResourceKey { type_id: d[1], group_id: d[0], instance_id: d[2] };
        match res_key_name(d[0], &key) {
            ResKeyName::NoSegment => {}
            ResKeyName::NoInterface => {
                set_bytes(out, format!("G:{:08X} T:{:08X} I:{:08X}", d[0], d[1], d[2]).as_bytes());
            }
            ResKeyName::Missing => {
                set_bytes(out, format!("Missing Res Key: G:{:08X} T:{:08X} I:{:08X}", d[0], d[1], d[2]).as_bytes());
            }
            ResKeyName::Found(name) => {
                let len = name.len().trunc::<i32>();
                if len > 0 && is_digit(first(&name)) && len >= 10 {
                    // Keeps the last `len - 9` bytes.
                    let n = (len - 9).wrap::<usize>();
                    set_bytes(out, &name[name.len() - n..]);
                } else {
                    set_bytes(out, &name);
                }
            }
        }
        0
    }

    /// Writes the display text of the variant for property `id`. An empty array (not a string) shows "<empty list>".
    /// The property's editor kind picks the text: a quoted kind gives the format string; the debug-name, value-map, string-resource and filename kinds use their helpers; any other kind asks an object of that class ID, if it can format the value.
    /// Otherwise the type's default format is used.
    pub fn get_property_value_str(id: u32, v: &dyn VariantInterface, out: &mut EngineString) {
        let ty = v.get_type();
        let mut count: i32 = 0;
        if ty != VARIANT_TYPE_STRING && (ty.trunc::<u16>().cast_signed()) < 0 {
            count = v.get_count().cast_signed();
            if count == 0 {
                set_bytes(out, b"<empty list>");
                return;
            }
        }
        let info = with_property_info_list(|m| {
            m.get(&u64::from(id)).map(|i| (i.editor_kind, i.view_params.clone(), i.value_map_id))
        });
        let mut fmt: Option<Vec<u8>> = None;
        if let Some((kind, params, map_id)) = info {
            match kind {
                0 => {}
                EDITOR_KIND_QUOTED => fmt = Some(params),
                EDITOR_KIND_DEBUG_NAME => {
                    Self::get_debug_name_resource(out, v);
                    return;
                }
                EDITOR_KIND_UINT8_VALUE_MAP => {
                    let m = with_uint8_value_maps(|maps| maps.entry(map_id).or_default().clone());
                    let scalar = || v.as_uint8_2();
                    let s: Option<&dyn Fn() -> u8> = if v.get_type() == 2 { Some(&scalar) } else { None };
                    value_map_text(&m, s, &|| v.uint8_values(), count, out);
                    return;
                }
                EDITOR_KIND_UINT32_VALUE_MAP => {
                    let m = with_uint32_value_maps(|maps| maps.entry(map_id).or_default().clone());
                    let scalar = || v.as_uint32_2();
                    let s: Option<&dyn Fn() -> u32> = if v.get_type() == 6 { Some(&scalar) } else { None };
                    value_map_text(&m, s, &|| v.uint32_values(), count, out);
                    return;
                }
                EDITOR_KIND_STRING_RESOURCE => {
                    Self::get_string_resource(out, v);
                    return;
                }
                EDITOR_KIND_FILENAME => {
                    Self::get_filename_from_key(out, v);
                    return;
                }
                k => {
                    if let Some(o) = gzcom_create(k, IID_PROPERTY_VALUE_FORMATTER) {
                        let f = framework::object::role::<dyn PropertyValueFormatter, _>(&o)
                            .expect("CreateInstance gave the interface");
                        let ok = f.format(id, v, out);
                        drop(f);
                        drop(o);
                        if ok {
                            return;
                        }
                    }
                }
            }
        }
        Self::format_value(ty, count, fmt.as_deref(), v, out);
    }

    /// Chooses the format: the property's quoted format if it has one, otherwise by type: "0x%02X", "%d", "0x%04X", "0x%08X", "%f", "%c".
    fn format_value(ty: u32, count: i32, fmt: Option<&[u8]>, v: &dyn VariantInterface, out: &mut EngineString) {
        let f = |d: &'static [u8]| -> Vec<u8> { fmt.map_or_else(|| d.to_vec(), <[u8]>::to_vec) };
        // A short array reads as 0.
        macro_rules! array {
            ($fmt:expr, $refn:ident, $conv:expr) => {{
                let f = f($fmt);
                let a = v.$refn();
                let first = a.first().copied().unwrap_or_default();
                set_bytes(out, &c_sprintf(&f, $conv(first)));
                for i in 1..count {
                    cat_bytes(out, b", ");
                    let e = a.get(::framework::cast::IntCast::wrap::<usize>(i)).copied().unwrap_or_default();
                    let s = c_sprintf(&f, $conv(e));
                    cat_bytes(out, &s);
                }
            }};
        }
        match ty {
            1 => set_bytes(out, if v.as_bool_2() { b"True" } else { b"False" }),
            0x8001 => {
                let a = v.bool_values();
                let first = a.first().copied().unwrap_or_default();
                set_bytes(out, if first { b"True" } else { b"False" });
                for i in 1..count {
                    let e = a.get(i.wrap::<usize>()).copied().unwrap_or_default();
                    cat_bytes(out, if e { b", True" } else { b", False" });
                }
            }
            2 => set_bytes(out, &c_sprintf(&f(b"0x%02X"), CArg::Int(i32::from(v.as_uint8_2())))),
            3 => set_bytes(out, &c_sprintf(&f(b"%d"), CArg::Int(i32::from(v.as_sint8_2())))),
            4 => set_bytes(out, &c_sprintf(&f(b"0x%04X"), CArg::Int(i32::from(v.as_uint16_2())))),
            5 => set_bytes(out, &c_sprintf(&f(b"%d"), CArg::Int(i32::from(v.as_sint16_2())))),
            6 => set_bytes(out, &c_sprintf(&f(b"0x%08X"), CArg::Int(v.as_uint32_2().cast_signed()))),
            7 => set_bytes(out, &c_sprintf(&f(b"%d"), CArg::Int(v.as_sint32_2()))),
            9 => set_bytes(out, &c_sprintf(&f(b"%d"), CArg::Long(v.as_sint64_2()))),
            10 => set_bytes(out, &c_sprintf(&f(b"%f"), CArg::Double(f64::from(v.as_float32_2())))),
            12 => set_bytes(out, &c_sprintf(&f(b"%c"), CArg::Int(i32::from(v.as_rz_char_2())))),
            16 => {
                let p = v.ref_igz_unknown() as i64;
                set_bytes(out, &c_sprintf(b"Unk. ptr: %0x08X", CArg::Long(p)));
            }
            0x8002 => array!(b"0x%02X", uint8_values, |e: u8| CArg::Int(i32::from(e))),
            0x8003 => array!(b"%d", sint8_values, |e: i8| CArg::Int(i32::from(e))),
            0x8004 => array!(b"0x%04X", uint16_values, |e: u16| CArg::Int(i32::from(e))),
            0x8005 => array!(b"%d", sint16_values, |e: i16| CArg::Int(i32::from(e))),
            0x8006 => array!(b"0x%08X", uint32_values, |e: u32| CArg::Int(e.cast_signed())),
            0x8007 => array!(b"%d", sint32_values, |e: i32| CArg::Int(e)),
            0x8009 => array!(b"%d", sint64_values, |e: i64| CArg::Long(e)),
            0x800A => array!(b"%f", float32_values, |e: f32| CArg::Double(f64::from(e))),
            VARIANT_TYPE_STRING => match fmt {
                None => v.get_val_string(out),
                Some(f) => {
                    let mut tmp = EngineString::new();
                    v.get_val_string(&mut tmp);
                    let t = to_bytes(&tmp);
                    set_bytes(out, &c_sprintf(f, CArg::Str(&t)));
                }
            },
            _ => set_bytes(out, b"???"),
        }
    }

    /// The lookup both `GetPropertyValueMap` overloads start with: a property with a `PropertyInfo`
    /// uses its value-map id (`value_map_id`), else the id itself.
    fn value_map_key(id: u32) -> u64 {
        with_property_info_list(|m| m.get(&u64::from(id)).map(|i| i.value_map_id)).unwrap_or(u64::from(id))
    }

    /// Returns a copy of the byte-keyed value map for property `id`, or `None` if the property has no such map.
    pub fn property_value_map_u8(id: u32) -> Option<BTreeMap<u8, Vec<u8>>> {
        let k = Self::value_map_key(id);
        with_uint8_value_maps(|m| m.get(&k).cloned())
    }

    /// Same as the byte-keyed version, for the 32-bit-keyed value map.
    pub fn property_value_map_u32(id: u32) -> Option<BTreeMap<u32, Vec<u8>>> {
        let k = Self::value_map_key(id);
        with_uint32_value_maps(|m| m.get(&k).cloned())
    }

    /// Returns the property's description, or `None` when the property is unknown.
    pub fn help_text(id: u32) -> Option<Vec<u8>> {
        with_property_info_list(|m| m.get(&u64::from(id)).map(|i| i.description.clone()))
    }

    /// True for a property whose count is zero or less and whose editor kind is not 0xE8DDA013.
    pub fn is_variable_length_array(id: u32) -> bool {
        with_property_info_list(|m| {
            m.get(&u64::from(id)).is_some_and(|i| i.count <= 0 && i.editor_clsid != EDITOR_CLSID_NOT_VARIABLE_LENGTH)
        })
    }

    /// Reads the view's value into a new variant and stores it in the property holder: sets its ID to `id`, then sets its value.
    pub fn assign_values_to_property(&self, id: u32) {
        let Some(view) = self.edit_views.borrow().get(&id).cloned() else { return };
        let var = new_variant();
        view.get_value(&*var);
        self.property.set_property_id(id);
        self.property.set_property_value(&*var);
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R-O0-02: the controls the entry views build (createLineInput, createSpinner), Paint,
// the commands of the dialog (OnCommand, doButtonPress) and KillSelf
// ---------------------------------------------------------------------------------------------

/// ID of the property combo box (set at init). It is also the parameter that identifies the selection command in the command handler.
pub const ID_PROPERTY_COMBO: u32 = 0xFA12_B77F;
/// The help label (Init: `SetID` 0x87C30D17; `OnCommand` GetChildWindowFromID(-2017260265)).
pub const ID_HELP_LABEL: u32 = 0x87C3_0D17;
/// The "Done" and "Cancel" buttons (Init createButton; doButtonPress 617164824 / 617164825).
pub const ID_DONE: u32 = 0x24C9_3018;
pub const ID_CANCEL: u32 = 0x24C9_3019;
/// Command code the command handler receives for a property selection change.
pub const CMD_SELECTION_CHANGED: u32 = 0xE871_1255;
pub const CMD_BUTTON: u32 = 0x2872_59F6;
/// The font ID (`0xC896_3C5C`) passed to the window manager's system font lookup for line inputs.
const LINE_INPUT_FONT: u32 = 0xC896_3C5C;

impl PropertyView {
    /// Creates a single-line text edit at (x, y) inside `parent`, with `id` and `text`. Nothing is created if the edit window cannot be made.
    /// It spans the parent's width minus 10 by 18 pixels and uses the system font. Text and caret are drawn in `color`; font colour 4 is white, font colour 5 and the highlight fill are navy (0, 0, 128).
    /// Edit flags 1 and 0x200 are set, plus window flag `0x1_0000`. The window is then added to `parent`. Returns nothing.
    pub fn create_line_input(x: i32, y: i32, parent: &dyn WinInterface, id: u32, text: &EngineString, color: u32) {
        let Some(w) =
            com::get_class_object(ids::CLSID_GZWIN_TEXT_EDIT, ids::IID_IGZWINTEXTEDIT).and_then(|o| o.as_win())
        else {
            return;
        };
        let gs =
            || services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c; the original calls through it)");
        let navy = gs().convert_rgb_value_to_native(0, 0, 128);
        let white = gs().convert_rgb_value_to_native(255, 255, 255);
        let te = query_text_edit(&*w).expect("cIGZWinTextEdit");
        te.as_igz_win().set_area(x, y, parent.get_w() - 10, y + 18);
        te.set_font(services::wcm().and_then(|m| m.system_font(LINE_INPUT_FONT.cast_signed())));
        te.set_font_color_idx(0, color);
        te.set_caret_color(color);
        te.set_font_color_idx(4, white);
        te.set_font_color_idx(5, navy);
        te.set_highlight_fill_color(navy);
        te.set_text_string(text.as_str(), false);
        te.set_edit_flag(1);
        te.set_edit_flag(0x200);
        te.as_igz_win().set_id(id);
        te.as_igz_win().set_flag(0x1_0000, true);
        parent.child_add(&w);
    }

    /// Creates a spinner control with `id` and range min..max, starting at `value`. Does nothing if creation fails.
    /// Sets its fill colour to light grey (224, 224, 224), enables spinner flags 1 and 2, sizes it 48 by 20 pixels at (x, y), and adds it to `parent`.
    pub fn create_spinner(x: i32, y: i32, parent: &dyn WinInterface, id: u32, min: i32, max: i32, value: i32) {
        let wcm = services::wcm().expect("RZ::WCM() (the original calls through it)");
        let Some(sp) = wcm.create_spinner(id, 2, min, max, 1, value) else { return };
        let gray = sp.make_fill_color(224, 224, 224);
        if let Some(s) = av_win::controls::spinner::as_spinner(&*sp) {
            use av_win::controls::spinner::WinSpinnerInterface;
            s.set_spinner_flag(1, true);
            s.set_spinner_flag(2, true);
        }
        sp.set_fill_color_native(gray);
        sp.set_area(x, y, x + 48, y + 20);
        parent.child_add(&sp);
    }

    /// If the draw buffer locks, fills its area with colour 0 and unlocks it. Then runs the base window's paint and returns true.
    fn paint_impl(&self) -> bool {
        // The original calls through bufferToDrawTo without a null test.
        let buf = self.win.buffer_to_draw_to_ref().expect("cSCPropertyView::GZPaint: bufferToDrawTo is null");
        if buf.lock(0x8001) {
            let area = self.win.area_to_draw_to();
            buf.fill(0, &area, None);
            buf.unlock(0x8001);
        }
        true
    }

    /// If the modal flag (0x1000) is not set in `code`, posts a message to the parent window. Otherwise ends the modal window with 15, this and `code`. Returns 0.
    pub fn kill_self(&self, code: u32) -> u32 {
        if !self.get_flag(0x1000) {
            let parent = self.get_parent_win();
            self.post_msg5(parent.as_ref(), 1, self.win.handle(), 0, 0);
            return 0;
        }
        if let (Some(wm), Some(me)) = (self.win.wm(), self.win.this()) {
            wm.end_modal(&me, u64::from(code));
        }
        0
    }

    /// The combo selection, as `OnCommand` and doButtonPress read it: `get_child_window_from_id`,
    /// the interface lookup (IID 0x412ce496), `GetSelection`.
    /// Outer `None`: no child; inner `None`: the interface lookup failed.
    #[allow(clippy::option_option)]
    fn combo_selection(&self) -> Option<Option<i32>> {
        let w = self.get_child_window_from_id(ID_PROPERTY_COMBO)?;
        Some(as_combo(&*w).map(av_win::controls::combo::WinComboInterface::get_selection))
    }

    /// The step shared by the command handler and the button handler. A negative `sel` is out of range.
    /// Otherwise the property at index `sel` is chosen, the current view is hidden, and the chosen property's view becomes current and is shown. Returns the property's id, if any.
    /// Only reads the map, so no null view is inserted for a missing key. Every id comes from the keys set at init.
    fn switch_to_selection(&self, sel: i32) -> Option<u32> {
        let id = {
            let v = self.vector_158.borrow();
            let i = i64::from(sel).cast_unsigned();
            if i >= v.len() as u64 {
                return None;
            }
            v[i.wrap::<usize>()]
        };
        let cur = self.current_edit_view.borrow().as_ref().and_then(std::rc::Weak::upgrade);
        if let Some(cur) = cur
            && let Some(w) = cur.as_igz_win()
        {
            w.hide_window();
        }
        let next = self.edit_views.borrow().get(&id).cloned();
        *self.current_edit_view.borrow_mut() = next.as_ref().map(Rc::downgrade);
        if let Some(next) = next
            && let Some(w) = next.as_igz_win()
        {
            w.show_window();
        }
        Some(id)
    }

    /// Handles a button press. The 'Done' button (0x24C93018): if there is a property combo, makes the selected property's view current and assigns its values to that property. Then closes with code 0, with or without the combo.
    /// The 'Cancel' button (0x24C93019) closes with code 1. Other ids do nothing. Returns 0.
    pub fn do_button_press(&self, id: u32) -> i32 {
        let code = if id == ID_DONE {
            if let Some(Some(sel)) = self.combo_selection()
                && let Some(pid) = self.switch_to_selection(sel)
            {
                self.assign_values_to_property(pid);
            }
            0
        } else if id == ID_CANCEL {
            1
        } else {
            return 0;
        };
        self.kill_self(code);
        0
    }

    /// Handles a command. Code 0x287259F6 passes the low 32 bits of the parameter to `do_button_press` and returns false.
    /// Code 0xE8711255 with parameter 0xFA12B77F (compared on all 64 bits): if there is no property combo child, returns true. If the needed interface cannot be queried, returns false.
    /// Otherwise the selected view becomes current, and the help text label is set to the selected property's help text. Every other command returns false.
    fn on_command_impl(&self, code: u32, param_value: u64) -> bool {
        if code == CMD_BUTTON {
            self.do_button_press(param_value.trunc::<u32>());
            return false;
        }
        if code != CMD_SELECTION_CHANGED || param_value != u64::from(ID_PROPERTY_COMBO) {
            return false;
        }
        let Some(sel) = self.combo_selection() else { return true };
        let Some(sel) = sel else { return false };
        if let Some(id) = self.switch_to_selection(sel) {
            // The original dereferences the child without a null test.
            let lw = self.get_child_window_from_id(ID_HELP_LABEL).expect("help label 0x87c30d17");
            if let Some(t) = query_text(&*lw) {
                let mut s = EngineString::new();
                set_bytes(&mut s, &Self::help_text(id).unwrap_or_default());
                t.set_caption(s.as_str());
            }
        }
        false
    }
}

#[cfg(test)]
mod file_name_tests;
