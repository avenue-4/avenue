//! The parameter list the UI script interpreter passes to the per-control property interpreters: a list of (`u32` key, variant) pairs.
//! The static helpers that read it are the uint32, sint32, string, coords, color and rect property getters.
//! The shape is the script crate's `terp::Param`, so the script host passes its parameters straight through.

use framework::VariantValue;
use framework::cast::*;
use framework::math::Rect;

/// One `(property id, value)` pair; `None` for a property written without a
/// value.
pub type ScriptParam = (u32, Option<VariantValue>);

/// `GetPropertyUint32`: the first entry with the id whose variant is a uint32
/// (type 6).
pub fn get_property_u32(params: &[ScriptParam], id: u32) -> Option<u32> {
    params.iter().find_map(|(p, v)| match v {
        Some(VariantValue::Uint32(x)) if *p == id => Some(*x),
        _ => None,
    })
}

/// `GetPropertySint32`: same lookup (type 6), read through `AsSint32`.
pub fn get_property_i32(params: &[ScriptParam], id: u32) -> Option<i32> {
    get_property_u32(params, id).map(u32::cast_signed)
}

/// `GetPropertyString`: the first entry with the id holding a string.
pub fn get_property_string(params: &[ScriptParam], id: u32) -> Option<&str> {
    params.iter().find_map(|(p, v)| match v {
        Some(VariantValue::String(s)) if *p == id => Some(s.as_str()),
        _ => None,
    })
}

/// Whether any entry has the id (some properties are flags without a value).
pub fn has_property(params: &[ScriptParam], id: u32) -> bool {
    params.iter().any(|(p, _)| *p == id)
}

/// All uint32 values with the id, in order (style words repeat).
pub fn get_property_u32_all(params: &[ScriptParam], id: u32) -> Vec<u32> {
    params
        .iter()
        .filter_map(|(p, v)| match v {
            Some(VariantValue::Uint32(x)) if *p == id => Some(*x),
            _ => None,
        })
        .collect()
}

/// `GetPropertyCoords`: `sscanf(s, "(%d,%d)") == 2`.
pub fn get_property_coords(params: &[ScriptParam], id: u32) -> Option<(i32, i32)> {
    let v = scan_ints(get_property_string(params, id)?);
    (v.len() >= 2).then(|| (v[0], v[1]))
}

/// `GetPropertyColor`: `sscanf(s, "(%d,%d,%d)") == 3`, low byte of each.
pub fn get_property_color(params: &[ScriptParam], id: u32) -> Option<(u8, u8, u8)> {
    let v = scan_ints(get_property_string(params, id)?);
    (v.len() >= 3).then(|| (v[0].trunc::<u8>(), v[1].trunc::<u8>(), v[2].trunc::<u8>()))
}

/// `GetPropertyRect`: `sscanf(s, "(%d,%d,%d,%d)") == 4`.
pub fn get_property_rect(params: &[ScriptParam], id: u32) -> Option<Rect> {
    let v = scan_ints(get_property_string(params, id)?);
    (v.len() >= 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
}

/// `sscanf` with a format of `(` `%d` `,` … `)`: the ints read before the
/// first mismatch. Whitespace before a number is skipped like `%d` does;
/// literal characters must match exactly.
pub fn scan_ints(s: &str) -> Vec<i32> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    if i >= b.len() || b[i] != b'(' {
        return out;
    }
    i += 1;
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let neg = i < b.len() && b[i] == b'-';
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        let start = i;
        let mut v: i64 = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            v = v.wrapping_mul(10).wrapping_add(i64::from(b[i] - b'0'));
            i += 1;
        }
        if i == start {
            return out;
        }
        out.push(if neg { v.wrapping_neg().trunc::<i32>() } else { v.trunc::<i32>() });
        if i < b.len() && b[i] == b',' {
            i += 1;
            continue;
        }
        return out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_like_sscanf() {
        assert_eq!(scan_ints("(1,2,3,4)"), vec![1, 2, 3, 4]);
        assert_eq!(scan_ints("( 10, -20,30, 40)"), vec![10, -20, 30, 40]);
        assert_eq!(scan_ints("(1,2"), vec![1, 2]);
        assert_eq!(scan_ints("1,2"), Vec::<i32>::new());
    }
}

/// The per-control property interpreters, keyed by the control's interface IID.
pub type Interpreter = fn(win: &crate::win::WinRef, params: &[ScriptParam], pre: bool);

thread_local! {
    static INTERPRETERS: std::cell::RefCell<std::collections::BTreeMap<u32, Interpreter>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Registers the interpreter of a control interface (called by the control
/// modules' `register`).
pub fn register_interpreter(iid: u32, f: Interpreter) {
    let _ = INTERPRETERS.try_with(|m| m.borrow_mut().insert(iid, f));
}

/// Runs the interpreter registered for `iid`; false when there is none.
pub fn interpret(iid: u32, win: &crate::win::WinRef, params: &[ScriptParam], pre: bool) -> bool {
    let f = INTERPRETERS.try_with(|m| m.borrow().get(&iid).copied()).ok().flatten();
    match f {
        Some(f) => {
            f(win, params, pre);
            true
        }
        None => false,
    }
}

/// The IIDs that have an interpreter registered.
pub fn interpreters() -> Vec<u32> {
    INTERPRETERS.try_with(|m| m.borrow().keys().copied().collect()).unwrap_or_default()
}

/// Decodes an `LText` resource (type 0x2026960B): `u16 count`, `u16 0x1000`
/// (UTF-16 marker), then `count` UTF-16LE units.
pub fn ltext_from_bytes(b: &[u8]) -> Option<String> {
    if b.len() < 4 {
        return None;
    }
    let count = u16::from_le_bytes([b[0], b[1]]) as usize;
    let marker = u16::from_le_bytes([b[2], b[3]]);
    if marker != 0x1000 {
        return None;
    }
    let units: Vec<u16> =
        b[4..].as_chunks::<2>().0.iter().take(count).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&units))
}

/// `TypeID` of UI images (PNG) and texts (`LText`).
pub const TYPE_PNG: u32 = 0x856D_DBAC;
pub const TYPE_LTEXT: u32 = 0x2026_960B;

/// Loads a resource by (type, group, instance): the UI script service's
/// resource factory, else the persist resource manager.
pub type BufferLoader = std::rc::Rc<dyn Fn(u32, u32, u32) -> Option<std::rc::Rc<dyn crate::draw::BufferInterface>>>;
pub type StringLoader = std::rc::Rc<dyn Fn(u32, u32) -> Option<String>>;

thread_local! {
    static BUFFER_LOADER: std::cell::RefCell<Option<BufferLoader>> = const { std::cell::RefCell::new(None) };
    static STRING_LOADER: std::cell::RefCell<Option<StringLoader>> = const { std::cell::RefCell::new(None) };
}

pub fn set_buffer_loader(f: Option<BufferLoader>) {
    let old = BUFFER_LOADER.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), f)).ok();
    drop(old);
}

pub fn set_string_loader(f: Option<StringLoader>) {
    let old = STRING_LOADER.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), f)).ok();
    drop(old);
}

/// Loads the PNG resource for the given group and instance as a buffer.
/// Script resources ([`set_script_resources`]) are checked first, then the plain loader ([`set_buffer_loader`]).
pub fn load_buffer(group: u32, instance: u32) -> Option<std::rc::Rc<dyn crate::draw::BufferInterface>> {
    if let Some(r) = resources() {
        return r.load_buffer(&ResKey::new(RES_TYPE_IMAGE, group, instance));
    }
    let f = BUFFER_LOADER.try_with(|l| l.borrow().clone()).ok().flatten()?;
    f(TYPE_PNG, group, instance)
}

/// Loads the `LText` string resource for the given group and instance.
/// Script resources ([`set_script_resources`]) are checked first, then the plain loader ([`set_string_loader`]).
pub fn load_string(group: u32, instance: u32) -> Option<String> {
    if let Some(r) = resources() {
        return r.load_string(&ResKey::new(RES_TYPE_TEXT, group, instance));
    }
    let f = STRING_LOADER.try_with(|l| l.borrow().clone()).ok().flatten()?;
    f(group, instance)
}

/// LoadStringA(group, instance, str) under its original name.
pub fn load_string_a(group: u32, instance: u32) -> Option<String> {
    load_string(group, instance)
}

// The other static helpers the property interpreters call: resource keys, buffer and string loading, font and image setters, the resource key parameter setter, and the `{%x,%x}` key format.

/// PersistResourceKey `{type, group, instance}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResKey {
    pub type_id: u32,
    pub group: u32,
    pub instance: u32,
}

impl ResKey {
    pub const fn new(type_id: u32, group: u32, instance: u32) -> ResKey {
        ResKey { type_id, group, instance }
    }

    /// The 12 bytes the key occupies (little-endian type, group, instance).
    pub fn to_bytes(&self) -> [u8; 12] {
        let mut b = [0u8; 12];
        b[0..4].copy_from_slice(&self.type_id.to_le_bytes());
        b[4..8].copy_from_slice(&self.group.to_le_bytes());
        b[8..12].copy_from_slice(&self.instance.to_le_bytes());
        b
    }
}

/// `LoadBuffer`: image resources are type 0x856DDBAC.
pub const RES_TYPE_IMAGE: u32 = 0x856D_DBAC;
/// `LoadStringA`: text resources are type 0x2026960B.
pub const RES_TYPE_TEXT: u32 = 0x2026_960B;
/// `SetWinFont`: param ID `-89932155 + which` (0xFAA3BE85).
pub const PARAM_GZWIN_FONT: u32 = 0xFAA3_BE85;
/// `SetWinImage`: param ID `-626804640 + which` (0xDAA3B860).
pub const PARAM_GZWIN_IMAGE: u32 = 0xDAA3_B860;

/// The lookups `load_buffer` and `load_string` make (first the UI script
/// service, found by service ids 1513451029 and -97164550, then calls its
/// `load_buffer(key)` or `load_string(key, str)` method; else the persist resource
/// manager, found by service ids 90935406 and 1701547772, then gets the resource
/// by key (116479630 / 144408008, …)), plus the Mac bundle string lookup of
/// `InterpretPropertiesWinBtn` (the localized string lookup on the main
/// bundle, read as UTF-8). The script host installs it with
/// [`set_script_resources`]; without one nothing loads.
pub trait ScriptResources {
    /// The image resource `key` (type `RES_TYPE_IMAGE`).
    fn load_buffer(&self, key: &ResKey) -> Option<std::rc::Rc<dyn crate::draw::BufferInterface>>;
    /// The text resource `key` (type `RES_TYPE_TEXT`).
    fn load_string(&self, key: &ResKey) -> Option<String>;
    /// The main bundle's localized string for `key`.
    fn bundle_localized_string(&self, _key: &str) -> Option<String> {
        None
    }
}

thread_local! {
    static RESOURCES: std::cell::RefCell<Option<std::rc::Rc<dyn ScriptResources>>> = const { std::cell::RefCell::new(None) };
}

/// Installs (or removes) the resource lookups of [`load_buffer`] /
/// [`load_string_a`] / [`bundle_localized_string`].
pub fn set_script_resources(r: Option<std::rc::Rc<dyn ScriptResources>>) {
    let old = RESOURCES.try_with(|x| std::mem::replace(&mut *x.borrow_mut(), r)).ok();
    drop(old);
}

fn resources() -> Option<std::rc::Rc<dyn ScriptResources>> {
    RESOURCES.try_with(|x| x.borrow().clone()).ok().flatten()
}

/// The Mac main bundle's localized string for `key`.
pub fn bundle_localized_string(key: &str) -> Option<String> {
    resources()?.bundle_localized_string(key)
}

/// `new VariantValue(void*, n, 0x8000)`: an `n`-byte untyped array (type
/// 0x8000). The framework variant has no untyped array; the bytes travel as
/// a uint8 array (type 0x8002).
pub fn void_bytes_raw(bytes: &[u8]) -> VariantValue {
    VariantValue::ArrayUint8(bytes.to_vec())
}

/// [`void_bytes_raw`] of 32-bit words laid out little-endian (what the
/// original copies from its stack).
pub fn void_bytes(words: &[u32]) -> VariantValue {
    let mut b = Vec::with_capacity(words.len() * 4);
    for w in words {
        b.extend_from_slice(&w.to_le_bytes());
    }
    void_bytes_raw(&b)
}

/// SetWinFont(WinInterface*, unsigned id, unsigned which):
/// `SetParam(-89932155 + which, VariantValue(uint32 id))`.
pub fn set_gzwin_font_id(win: &crate::win::WinRef, id: u32, which: u32) {
    win.set_param(PARAM_GZWIN_FONT.wrapping_add(which), Some(crate::rz::variant(VariantValue::Uint32(id))));
}

/// SetWinFont(WinInterface*, const StringInterface& name, unsigned which):
/// `SetParam(-89932155 + which, VariantValue(name))`.
pub fn set_gzwin_font_name(win: &crate::win::WinRef, name: &str, which: u32) {
    win.set_param(
        PARAM_GZWIN_FONT.wrapping_add(which),
        Some(crate::rz::variant(VariantValue::String(name.to_string()))),
    );
}

/// SetWinImage(WinInterface*, group, instance, which):
/// `SetParam(-626804640 + which, VariantValue(&{group, instance}, 8, 0x8000))`.
pub fn set_gzwin_image(win: &crate::win::WinRef, group: u32, instance: u32, which: u32) {
    win.set_param(PARAM_GZWIN_IMAGE.wrapping_add(which), Some(crate::rz::variant(void_bytes(&[group, instance]))));
}

/// SetResourceKeyParam(WinInterface*, param, key):
/// `SetParam(param, VariantValue(&key, 12, 0x8000))`.
pub fn set_resource_key_param(win: &crate::win::WinRef, param_id: u32, key: &ResKey) {
    win.set_param(param_id, Some(crate::rz::variant(void_bytes_raw(&key.to_bytes()))));
}

/// `sscanf(s, "{%x,%x}", &a, &b)`: the two hex values; one sscanf leaves
/// unparsed (an uninitialised stack word in the original) is 0 here.
pub fn scan_hex_pair(s: &str) -> (u32, u32) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = [0u32; 2];
    if b.first() != Some(&b'{') {
        return (0, 0);
    }
    i += 1;
    for (n, slot) in out.iter_mut().enumerate() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let neg = i < b.len() && b[i] == b'-';
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        if i + 1 < b.len()
            && b[i] == b'0'
            && (b[i + 1] == b'x' || b[i + 1] == b'X')
            && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            i += 2;
        }
        let start = i;
        let mut v: u32 = 0;
        while i < b.len() && b[i].is_ascii_hexdigit() {
            v = v.wrapping_mul(16).wrapping_add((b[i] as char).to_digit(16).unwrap_or(0));
            i += 1;
        }
        if i == start {
            break;
        }
        *slot = if neg { v.wrapping_neg() } else { v };
        if n == 0 {
            if i < b.len() && b[i] == b',' {
                i += 1;
            } else {
                break;
            }
        }
    }
    (out[0], out[1])
}

#[cfg(test)]
mod tests_legacy_helpers {
    use super::*;

    #[test]
    fn scan_hex_like_sscanf() {
        assert_eq!(scan_hex_pair("{6a231eaa,0a6cf0d3}"), (0x6A23_1EAA, 0x0A6C_F0D3));
        assert_eq!(scan_hex_pair("{ 0x10, 20}"), (0x10, 0x20));
        assert_eq!(scan_hex_pair("{abc}"), (0xABC, 0));
        assert_eq!(scan_hex_pair("abc"), (0, 0));
    }
}
